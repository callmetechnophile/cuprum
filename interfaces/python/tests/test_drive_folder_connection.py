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


def test_rust_cli_drive_status_via_ipc(tmp_path: Path) -> None:
    import os
    import subprocess
    import uuid

    repo_root = Path(__file__).resolve().parents[3]
    if os.name == "nt":
        cuprumd_bin = repo_root / "core" / "rust" / "target" / "debug" / "cuprumd.exe"
        cuprum_bin = repo_root / "core" / "rust" / "target" / "debug" / "cuprum.exe"
        endpoint = rf"\\.\pipe\cuprum-cli-drv-{uuid.uuid4().hex}"
        ep_flag = ["--pipe", endpoint]
        ep_env = "CUPRUM_WINDOWS_PIPE"
    else:
        import shutil

        def _find_linux_bin(name: str) -> Path:
            target_dir = os.environ.get("CARGO_TARGET_DIR")
            cands: list[Path] = [
                repo_root / "core" / "rust" / "target" / "debug" / name,
                repo_root / "core" / "rust" / "target" / "release" / name,
                Path("/mnt/d/Electronics/cache/rust-target-linux/release") / name,
                Path("/mnt/d/Packages/cargo-target-linux/debug") / name,
                Path("/usr/local/bin") / name,
            ]
            if target_dir:
                cands.insert(0, Path(target_dir) / "debug" / name)
                cands.insert(1, Path(target_dir) / "release" / name)
            which = shutil.which(name)
            if which:
                cands.append(Path(which))
            return next(p for p in cands if p.exists())

        cuprumd_bin = _find_linux_bin("cuprumd")
        cuprum_bin = _find_linux_bin("cuprum")
        endpoint = str(tmp_path / "cuprum_drv_cli.sock")
        ep_flag = ["--socket", endpoint]
        ep_env = "CUPRUM_SOCKET_PATH"

    env = os.environ.copy()
    env["CUPRUM_REGISTRY_PATH"] = str(repo_root / "registry" / "data" / "electronics-tools.json")
    env["CUPRUM_SQLITE_PATH"] = str(tmp_path / "cuprum_cli.sqlite")
    env[ep_env] = endpoint

    proc = subprocess.Popen(
        [str(cuprumd_bin)], cwd=str(repo_root), env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True
    )
    assert proc.stdout is not None and "listening on" in proc.stdout.readline()
    try:
        res = subprocess.run([str(cuprum_bin), *ep_flag, "drive", "status"], capture_output=True, text=True, check=False)
        assert res.returncode == 0, res.stderr
        assert '"connected": false' in res.stdout
    finally:
        proc.terminate()
        proc.wait(timeout=5)
