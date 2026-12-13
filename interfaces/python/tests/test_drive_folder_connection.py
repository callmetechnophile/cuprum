"""Comprehensive tests for user-defined Google Drive folder connection and sync."""

from __future__ import annotations

import hashlib
import sys
import time
from pathlib import Path

import pytest
import yaml

ROOT_DIR = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT_DIR / "adapters" / "google-drive"))

from cuprum_api import (  # noqa: E402
    CUPRUM_SUBFOLDERS,
    DRIVE_FILE_SCOPE,
    DRIVE_FULL_SCOPE,
    BackgroundDriveSync,
    DriveAccessDeniedError,
    DriveAdapter,
    DriveFolderUrlError,
    DriveInsufficientPermissionsError,
    DriveSyncConflictError,
    FileCredentialStore,
    OAuthTokenBundle,
    PickerSelectionGrant,
    ScopeAuthorizationError,
    TokenExpiredError,
    authorize_folder_via_picker,
    parse_drive_folder_url,
    validate_requested_scopes,
)
from google_drive_v3 import StatefulMockDriveBackend  # noqa: E402


def _make_adapter(
    tmp_path: Path,
    backend: StatefulMockDriveBackend,
    token: OAuthTokenBundle,
) -> DriveAdapter:
    store = FileCredentialStore(tmp_path / "creds")
    store.save_token("default", token)
    return DriveAdapter(
        backend=backend,
        credential_store=store,
        state_path=tmp_path / "drive_state.json",
        config_path=tmp_path / "cuprum_drive_sync.yaml",
    )


def test_parse_drive_folder_urls_and_reject_invalid() -> None:
    assert (
        parse_drive_folder_url("https://drive.google.com/drive/folders/1AbCdEfGhIjKlMnOpQrSt")
        == "1AbCdEfGhIjKlMnOpQrSt"
    )
    assert (
        parse_drive_folder_url("https://drive.google.com/drive/u/1/folders/1AbCdEfGhIjKlMnOpQrSt?usp=sharing")
        == "1AbCdEfGhIjKlMnOpQrSt"
    )
    assert (
        parse_drive_folder_url("https://drive.google.com/open?id=1AbCdEfGhIjKlMnOpQrSt")
        == "1AbCdEfGhIjKlMnOpQrSt"
    )

    with pytest.raises(DriveFolderUrlError):
        parse_drive_folder_url("https://evil.example.com/drive/folders/1AbCdEfGhIjKlMnOpQrSt")
    with pytest.raises(DriveFolderUrlError):
        parse_drive_folder_url("https://drive.google.com/drive/folders/short")


def test_scope_escalation_requires_explicit_authorization() -> None:
    assert validate_requested_scopes() == (DRIVE_FILE_SCOPE,)
    with pytest.raises(ScopeAuthorizationError):
        validate_requested_scopes((DRIVE_FULL_SCOPE,), explicit_broad_scope_authorized=False)
    assert validate_requested_scopes((DRIVE_FULL_SCOPE,), explicit_broad_scope_authorized=True) == (
        DRIVE_FULL_SCOPE,
    )


def test_1_private_folder_with_picker_initializes_cuprum_and_saves_clean_yaml(tmp_path: Path) -> None:
    folder_id = "1PrivateFolderId12345"
    url = f"https://drive.google.com/drive/folders/{folder_id}"

    backend = StatefulMockDriveBackend()
    backend.add_folder(folder_id, "My Private Cuprum Folder")

    base_token = OAuthTokenBundle(
        access_token="access-private",
        refresh_token="refresh-private-secret",
        scopes=(DRIVE_FILE_SCOPE,),
    )
    authed_token = authorize_folder_via_picker(
        base_token,
        PickerSelectionGrant(folder_id=folder_id, granted_by_picker=True),
    )

    adapter = _make_adapter(tmp_path, backend, authed_token)
    res = adapter.connect_folder(url, sync_mode="manual")

    assert res.connected is True
    assert res.config.folder_id == folder_id
    assert res.config.capabilities.read_verified is True
    assert res.config.capabilities.write_verified is True
    assert set(res.config.subfolders.keys()) == set(CUPRUM_SUBFOLDERS)
    assert len(backend.probes_deleted) == 1  # probe cleaned up cleanly

    saved_yaml = (tmp_path / "cuprum_drive_sync.yaml").read_text(encoding="utf-8")
    assert "refresh-private-secret" not in saved_yaml
    assert "access-private" not in saved_yaml
    parsed_cfg = yaml.safe_load(saved_yaml)
    assert parsed_cfg["folder_id"] == folder_id
    assert parsed_cfg["oauth_scope"] == DRIVE_FILE_SCOPE


def test_2_inaccessible_folder_and_url_without_picker_rejected(tmp_path: Path) -> None:
    folder_id = "1InaccessibleFolder99"
    url = f"https://drive.google.com/drive/folders/{folder_id}"

    backend = StatefulMockDriveBackend()
    backend.add_folder(folder_id, "Hidden Folder", accessible=False)

    # Possession of URL alone without Picker grant must be rejected
    no_picker_token = OAuthTokenBundle(access_token="tok", scopes=(DRIVE_FILE_SCOPE,))
    adapter_no_picker = _make_adapter(tmp_path, backend, no_picker_token)
    with pytest.raises(DriveAccessDeniedError):
        adapter_no_picker.connect_folder(url)

    # Even with Picker grant recorded, inaccessible backend folder fails clearly
    with_picker = authorize_folder_via_picker(
        no_picker_token, PickerSelectionGrant(folder_id=folder_id, granted_by_picker=True)
    )
    adapter_inaccessible = _make_adapter(tmp_path, backend, with_picker)
    with pytest.raises(DriveAccessDeniedError):
        adapter_inaccessible.connect_folder(url)


def test_3_read_only_folder_permissions(tmp_path: Path) -> None:
    folder_id = "1ReadOnlyFolder123456"
    url = f"https://drive.google.com/drive/folders/{folder_id}"

    backend = StatefulMockDriveBackend()
    backend.add_folder(
        folder_id,
        "Shared Read-Only",
        can_read=True,
        can_create=False,
        can_update=False,
        can_delete=False,
    )

    token = authorize_folder_via_picker(
        OAuthTokenBundle(access_token="tok-ro"),
        PickerSelectionGrant(folder_id=folder_id, granted_by_picker=True),
    )
    adapter = _make_adapter(tmp_path, backend, token)

    with pytest.raises(DriveInsufficientPermissionsError) as exc_info:
        adapter.connect_folder(url, verify_write=True)
    assert "can_read=True" in str(exc_info.value)
    assert "can_create=False" in str(exc_info.value)


def test_4_read_write_without_delete_distinguished_and_preserves_user_files(tmp_path: Path) -> None:
    folder_id = "1ReadWriteNoDelete123"
    url = f"https://drive.google.com/drive/folders/{folder_id}"

    backend = StatefulMockDriveBackend()
    backend.add_folder(
        folder_id,
        "RW No Delete",
        can_read=True,
        can_create=True,
        can_update=True,
        can_delete=False,
    )
    # Existing user file inside Drive must never be deleted during sync
    backend.upsert_file_in_folder(
        OAuthTokenBundle(access_token="setup"),
        "user_notes.json",
        b'{"keep": true}',
        hashlib.sha256(b'{"keep": true}').hexdigest(),
        "1.0.0",
        folder_id=folder_id,
    )

    token = authorize_folder_via_picker(
        OAuthTokenBundle(access_token="tok-rw"),
        PickerSelectionGrant(folder_id=folder_id, granted_by_picker=True),
    )
    adapter = _make_adapter(tmp_path, backend, token)
    res = adapter.connect_folder(url, verify_write=True)

    assert res.connected is True
    assert res.config.capabilities.can_read is True
    assert res.config.capabilities.can_create is True
    assert res.config.capabilities.can_update is True
    assert res.config.capabilities.can_delete is False
    assert res.config.capabilities.write_verified is True
    assert backend.probes_deleted == []  # delete was not invoked
    assert any(rf.name == "user_notes.json" for rf in backend.files_by_id.values())


def test_5_expired_oauth_credentials_rejected(tmp_path: Path) -> None:
    folder_id = "1ExpiredTokenFolder12"
    url = f"https://drive.google.com/drive/folders/{folder_id}"

    backend = StatefulMockDriveBackend()
    backend.add_folder(folder_id, "Folder")
    expired = OAuthTokenBundle(
        access_token="expired-tok",
        expires_at_epoch=time.time() - 60.0,
        picker_granted_folder_ids=(folder_id,),
    )
    adapter = _make_adapter(tmp_path, backend, expired)
    with pytest.raises(TokenExpiredError):
        adapter.connect_folder(url)


def test_6_sync_conflicts_never_overwrite_newer_remote(tmp_path: Path) -> None:
    folder_id = "1ConflictFolder123456"
    url = f"https://drive.google.com/drive/folders/{folder_id}"

    backend = StatefulMockDriveBackend()
    backend.add_folder(folder_id, "Sync Folder")
    token = authorize_folder_via_picker(
        OAuthTokenBundle(access_token="tok-sync"),
        PickerSelectionGrant(folder_id=folder_id, granted_by_picker=True),
    )
    adapter = _make_adapter(tmp_path, backend, token)
    conn = adapter.connect_folder(url)

    local_file = tmp_path / "electronics-tools.json"
    local_file.write_text('{"rev": 1}\n', encoding="utf-8")
    adapter.upload_registry(local_file, version="1.0.0")

    # Concurrent remote modification
    newer_bytes = b'{"rev": 2}\n'
    backend.upsert_file_in_folder(
        token,
        "electronics-tools.json",
        newer_bytes,
        hashlib.sha256(newer_bytes).hexdigest(),
        "1.1.0",
        folder_id=conn.config.subfolders["registry"],
    )

    local_file.write_text('{"rev": 3}\n', encoding="utf-8")
    with pytest.raises(DriveSyncConflictError):
        adapter.upload_registry(local_file, version="1.0.1")


def test_7_atomic_upload_download_integrity_and_background_sync(tmp_path: Path) -> None:
    folder_id = "1IntegrityFolder12345"
    url = f"https://drive.google.com/drive/folders/{folder_id}"

    backend = StatefulMockDriveBackend()
    backend.add_folder(folder_id, "Integrity Folder")
    token = authorize_folder_via_picker(
        OAuthTokenBundle(access_token="tok-int"),
        PickerSelectionGrant(folder_id=folder_id, granted_by_picker=True),
    )
    adapter = _make_adapter(tmp_path, backend, token)
    adapter.connect_folder(url, sync_mode="background")

    manifest = tmp_path / "categories.json"
    manifest.write_text('{"categories": ["semiconductor_tcad"]}\n', encoding="utf-8")

    up = adapter.upload_registry(manifest, version="1.0.0")
    assert up["file_id"]
    manifest.write_text('{"categories": ["semiconductor_tcad", "ic_design"]}\n', encoding="utf-8")
    up2 = adapter.upload_registry(manifest, version="1.0.1")
    assert up2["file_id"] == up["file_id"]
    assert up2["preserved_existing_id"] is True

    dl_dir = tmp_path / "dl"
    downloaded = adapter.download_registry(dl_dir, filename_filter={"categories.json"})
    assert len(downloaded) == 1
    assert (dl_dir / "categories.json").read_text(encoding="utf-8") == manifest.read_text(encoding="utf-8")

    bg = BackgroundDriveSync(adapter, lambda: [manifest], interval_seconds=0.05)
    bg.start()
    time.sleep(0.12)
    bg.stop()
    assert bg.sync_runs >= 1
    assert bg.last_error is None
    assert bg.last_result is not None and bg.last_result["uploaded_count"] == 1


def test_cli_drive_connect_capabilities_and_sync(tmp_path: Path, capsys: pytest.CaptureFixture[str]) -> None:
    import os
    import subprocess
    import uuid
    from cli.main import main as cli_main
    from cuprum_api import CuprumClient

    repo_root = Path(__file__).resolve().parents[3]
    if os.name == "nt":
        cands = [
            repo_root / "core" / "rust" / "target" / "debug" / "cuprumd.exe",
            repo_root / "core" / "rust" / "target" / "release" / "cuprumd.exe",
        ]
    else:
        cands = [
            Path("/mnt/d/Electronics/cache/rust-target-linux/release/cuprumd"),
            Path("/mnt/d/Electronics/cache/rust-target-linux/debug/cuprumd"),
            Path("/usr/local/bin/cuprumd"),
            repo_root / "core" / "rust" / "target" / "debug" / "cuprumd",
        ]
    cuprumd_bin = next((c for c in cands if c.exists()), None)
    assert cuprumd_bin is not None, f"Missing cuprumd binary: {cands}"

    env = os.environ.copy()
    env["CUPRUM_REGISTRY_PATH"] = str(repo_root / "registry" / "data" / "electronics-tools.json")
    env["CUPRUM_SQLITE_PATH"] = str(tmp_path / "cuprum_cli.sqlite")
    t_kwargs: dict[str, Any] = {}
    if os.name == "nt":
        pipe_name = rf"\\.\pipe\cuprum-cli-{uuid.uuid4().hex}"
        env["CUPRUM_WINDOWS_PIPE"] = pipe_name
        t_kwargs["pipe_name"] = pipe_name
    else:
        sock = tmp_path / f"cuprum_{uuid.uuid4().hex[:8]}.sock"
        env["CUPRUM_SOCKET_PATH"] = str(sock)
        t_kwargs["socket_path"] = sock

    proc = subprocess.Popen(
        [str(cuprumd_bin)],
        cwd=str(repo_root),
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )
    assert proc.stdout is not None and "listening on" in proc.stdout.readline()

    try:
        folder_id = "1CliDriveFolder123456"
        url = f"https://drive.google.com/drive/folders/{folder_id}"

        backend = StatefulMockDriveBackend()
        backend.add_folder(folder_id, "CLI Folder")
        token = OAuthTokenBundle(
            access_token="tok-cli",
            account_email="cli@example.com",
            picker_granted_folder_ids=(folder_id,),
        )
        cred_store = FileCredentialStore(tmp_path / "creds")
        cred_store.save_token("default", token)

        cfg_path = tmp_path / "cuprum_drive_sync.yaml"
        client = CuprumClient(
            **t_kwargs,
            drive_backend=backend,
            credential_store=cred_store,
            drive_state_path=tmp_path / "drive_state.json",
            drive_config_path=cfg_path,
        )
        client.google_auth_complete(token)

        assert cli_main(["drive", "connect", url, "--config-path", str(cfg_path)], client=client) == 0
        out_connect = capsys.readouterr().out
        assert folder_id in out_connect

        assert cli_main(["drive", "capabilities"], client=client) == 0
        out_caps = capsys.readouterr().out
        assert '"can_delete": true' in out_caps

        manifest = tmp_path / "electronics-tools.json"
        manifest.write_text('{"registry_version": "1.0.0"}\n', encoding="utf-8")
        assert cli_main(["drive", "sync", str(manifest)], client=client) == 0
        out_sync = capsys.readouterr().out
        assert '"uploaded_count": 1' in out_sync
    finally:
        proc.terminate()
        proc.wait(timeout=5)
