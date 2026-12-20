"""Regression tests for Phase C & D: OAuth2 PKCE/DPAPI, ID-preserving Drive updates, scoped queries, bidirectional sync."""

from __future__ import annotations

import hashlib
import os
import shutil
import sys
import time
import urllib.parse
from pathlib import Path
from typing import Any

import pytest

ROOT_DIR = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT_DIR / "adapters" / "google-drive"))

from cuprum_api import (  # noqa: E402
    DRIVE_FILE_SCOPE,
    DriveAdapter,
    DriveFolderNotFoundError,
    FileCredentialStore,
    LoopbackOAuthFlow,
    OAuth2ClientConfig,
    OAuthStateMismatchError,
    OAuthTokenBundle,
    PickerSelectionGrant,
    WindowsDpapiCredentialStore,
    authorize_folder_via_picker,
    generate_pkce_challenge,
)
from google_drive_v3 import StatefulMockDriveBackend  # noqa: E402


class MockOAuthHttp:
    def post_form(self, url: str, data: dict[str, str]) -> tuple[int, dict[str, Any]]:
        if data.get("grant_type") == "authorization_code":
            assert "code_verifier" in data
            return 200, {
                "access_token": "pkce-access-123",
                "refresh_token": "pkce-refresh-456",
                "expires_in": 3600,
            }
        if data.get("grant_type") == "refresh_token":
            return 200, {"access_token": "refreshed-access-789", "expires_in": 3600}
        if url.endswith("/revoke"):
            return 200, {}
        return 400, {"error": "invalid_request"}


def test_pkce_oauth_exchange_refresh_revoke_and_dpapi_store(tmp_path: Path) -> None:
    cfg = OAuth2ClientConfig(client_id="12345.apps.googleusercontent.com")
    flow = LoopbackOAuthFlow(cfg, http_transport=MockOAuthHttp())

    pkce = generate_pkce_challenge()
    auth_url = flow.build_authorization_url(redirect_uri="http://127.0.0.1:43210", pkce=pkce)
    assert "code_challenge_method=S256" in auth_url
    assert DRIVE_FILE_SCOPE in urllib.parse.unquote(auth_url)

    bundle = flow.exchange_code(
        code="auth-code-xyz",
        redirect_uri="http://127.0.0.1:43210",
        code_verifier=pkce.code_verifier,
    )
    assert bundle.access_token == "pkce-access-123"
    assert bundle.refresh_token == "pkce-refresh-456"

    refreshed = flow.refresh_access_token(bundle)
    assert refreshed.access_token == "refreshed-access-789"
    flow.revoke_token(refreshed.access_token)

    dpapi_store = WindowsDpapiCredentialStore(
        tmp_path / "dpapi",
        allow_linux_file_fallback=(os.name != "nt" and not shutil.which("powershell.exe")),
    )
    dpapi_store.save_token("default", refreshed)
    loaded = dpapi_store.load_token("default")
    assert loaded is not None and loaded.access_token == "refreshed-access-789"


def test_drive_update_preserves_file_id_and_queries_are_folder_scoped(tmp_path: Path) -> None:
    folder_id = "1ScopedRootFolder1234"
    url = f"https://drive.google.com/drive/folders/{folder_id}"

    backend = StatefulMockDriveBackend()
    backend.add_folder(folder_id, "Cuprum Sync")
    token = authorize_folder_via_picker(
        OAuthTokenBundle(access_token="tok-1"),
        PickerSelectionGrant(folder_id=folder_id, granted_by_picker=True),
    )
    store = FileCredentialStore(tmp_path / "creds")
    store.save_token("default", token)

    adapter = DriveAdapter(
        backend=backend,
        credential_store=store,
        sync_db_path=tmp_path / "sync.sqlite",
        config_path=tmp_path / "drive.yaml",
    )
    conn = adapter.connect_folder(url)

    manifest = tmp_path / "electronics-tools.json"
    manifest.write_text('{"rev": 1}\n', encoding="utf-8")
    first = adapter.upload_registry(manifest, version="1.0.0")
    first_id = first["file_id"]

    # Update the same manifest -> must preserve the exact same Drive file_id (no duplicate!)
    manifest.write_text('{"rev": 2}\n', encoding="utf-8")
    second = adapter.upload_registry(manifest, version="1.0.1")
    assert second["file_id"] == first_id
    assert second["preserved_existing_id"] is True
    assert len(adapter.list_registry_files()) == 1
    assert backend.global_list_called is False

    # Folder-scoped helpers for schemas, configs, backups
    assert adapter.list_schema_files() == []
    assert adapter.list_config_files() == []
    assert adapter.list_backup_files() == []
    with pytest.raises(DriveFolderNotFoundError):
        adapter.list_files("missing_folder_id_999")


def test_bidirectional_sync_uploads_downloads_and_preserves_conflicts(tmp_path: Path) -> None:
    folder_id = "1BidirectionalSync123"
    url = f"https://drive.google.com/drive/folders/{folder_id}"
    backend = StatefulMockDriveBackend()
    backend.add_folder(folder_id, "BiDir")

    token = authorize_folder_via_picker(
        OAuthTokenBundle(access_token="tok-bd"),
        PickerSelectionGrant(folder_id=folder_id, granted_by_picker=True),
    )
    store = FileCredentialStore(tmp_path / "creds")
    store.save_token("default", token)
    adapter = DriveAdapter(
        backend=backend,
        credential_store=store,
        sync_db_path=tmp_path / "sync.sqlite",
        config_path=tmp_path / "drive.yaml",
    )
    conn = adapter.connect_folder(url)
    reg_folder_id = conn.config.subfolders["registry"]

    sync_dir = tmp_path / "local_registry"
    sync_dir.mkdir()
    (sync_dir / "local_only.json").write_text('{"local": true}\n', encoding="utf-8")
    (sync_dir / "shared.json").write_text('{"v": 1}\n', encoding="utf-8")

    # Seed remote_only.json remotely
    ro_bytes = b'{"remote": true}\n'
    backend.upsert_file_in_folder(
        token,
        "remote_only.json",
        ro_bytes,
        hashlib.sha256(ro_bytes).hexdigest(),
        "1.0.0",
        folder_id=reg_folder_id,
    )

    first_pass = adapter.sync_bidirectional(sync_dir, version="1.0.0")
    assert len(first_pass["uploaded"]) == 2
    assert len(first_pass["downloaded"]) == 1
    assert (sync_dir / "remote_only.json").exists()

    # Create simultaneous conflict on shared.json
    (sync_dir / "shared.json").write_text('{"v": "local-edit"}\n', encoding="utf-8")
    remote_conflict_bytes = b'{"v": "remote-edit"}\n'
    backend.upsert_file_in_folder(
        token,
        "shared.json",
        remote_conflict_bytes,
        hashlib.sha256(remote_conflict_bytes).hexdigest(),
        "1.1.0",
        folder_id=reg_folder_id,
    )

    second_pass = adapter.sync_bidirectional(sync_dir, version="1.0.1")
    assert len(second_pass["conflicts"]) == 1
    conflict_copy = Path(second_pass["conflicts"][0]["preserved_remote_copy"])
    assert conflict_copy.exists()
    assert conflict_copy.read_bytes() == remote_conflict_bytes
    assert (sync_dir / "shared.json").read_text(encoding="utf-8") == '{"v": "local-edit"}\n'
    assert len(adapter.sync_db.list_unresolved_conflicts()) == 1


def test_expired_token_auto_refreshes_when_oauth_flow_attached(tmp_path: Path) -> None:
    folder_id = "1AutoRefreshFolder123"
    backend = StatefulMockDriveBackend()
    backend.add_folder(folder_id, "Refresh")

    cfg = OAuth2ClientConfig(client_id="cid")
    flow = LoopbackOAuthFlow(cfg, http_transport=MockOAuthHttp())
    store = FileCredentialStore(tmp_path / "creds")
    store.save_token(
        "default",
        OAuthTokenBundle(
            access_token="expired-tok",
            refresh_token="valid-refresh",
            expires_at_epoch=time.time() - 10.0,
            picker_granted_folder_ids=(folder_id,),
        ),
    )

    adapter = DriveAdapter(
        backend=backend,
        credential_store=store,
        oauth_flow=flow,
        sync_db_path=tmp_path / "sync.sqlite",
    )
    res = adapter.connect_folder(f"https://drive.google.com/drive/folders/{folder_id}")
    assert res.connected is True
    assert store.load_token("default").access_token == "refreshed-access-789"


def test_external_adapter_refresh_and_build_auth_url_regression(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    sys.path.insert(0, str(ROOT_DIR / "adapters"))
    import external_adapter  # noqa: E402

    store = WindowsDpapiCredentialStore(tmp_path / "ext_creds", environment="prod", allow_linux_file_fallback=True)
    store.save_token(
        "builder@example.com",
        OAuthTokenBundle(
            access_token="old-acc",
            refresh_token="valid-ref",
            account_email="builder@example.com",
        ),
    )
    monkeypatch.setattr(external_adapter, "_default_credential_store", lambda environment="prod": store)
    monkeypatch.setenv("CUPRUM_GOOGLE_CLIENT_ID", "12345.apps.googleusercontent.com")
    monkeypatch.setattr(
        external_adapter.LoopbackOAuthFlow,
        "refresh_access_token",
        lambda self, bundle: OAuthTokenBundle(
            access_token="new-acc",
            refresh_token=bundle.refresh_token,
            account_email=bundle.account_email,
        ),
    )
    resp = external_adapter.handle_adapter_request(
        {
            "protocol_version": "1.0",
            "request_id": "r-ref-1",
            "service": "google_oauth",
            "operation": "refresh",
            "payload": {"environment": "prod", "account_email": "builder@example.com"},
        }
    )
    assert resp["status"] == "success"
    assert resp["data"]["account_email"] == "builder@example.com"
    assert store.load_token("builder@example.com").access_token == "new-acc"

    url_resp = external_adapter.handle_adapter_request(
        {
            "protocol_version": "1.0",
            "request_id": "r-url-1",
            "service": "google_oauth",
            "operation": "build_auth_url",
            "payload": {"environment": "prod"},
        }
    )
    assert url_resp["status"] == "success"
    assert url_resp["data"].get("state")


def test_secrets_env_picker_fallback_and_wsl_browser_bridge(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    import subprocess
    import webbrowser
    from cuprum_api import authentication as auth_mod

    monkeypatch.delenv("CUPRUM_GOOGLE_PICKER_API_KEY", raising=False)
    monkeypatch.delenv("CUPRUM_GOOGLE_PICKER_API_KEY_PROD", raising=False)
    monkeypatch.setenv("XDG_CONFIG_HOME", str(tmp_path))
    cfg_dir = tmp_path / "cuprum"
    cfg_dir.mkdir(parents=True)
    (cfg_dir / "secrets.env").write_text(
        "export CUPRUM_GOOGLE_PICKER_API_KEY='AIzaSyDummySecretsEnvPicker123'\n",
        encoding="utf-8",
    )
    monkeypatch.setenv("CUPRUM_GOOGLE_CLIENT_ID", "783686068776-test.apps.googleusercontent.com")
    loaded = OAuth2ClientConfig.from_env(environment="prod")
    assert loaded.picker_api_key == "AIzaSyDummySecretsEnvPicker123"

    def raise_browser_err(_url: str) -> bool:
        raise webbrowser.Error("no browser")

    seen: dict[str, object] = {}

    def fake_run(cmd: list[str], **kwargs: object) -> subprocess.CompletedProcess[str]:
        seen["cmd"] = cmd
        seen["input"] = kwargs.get("input")
        return subprocess.CompletedProcess(cmd, 0, "", "")

    monkeypatch.setattr(webbrowser, "open", raise_browser_err)
    monkeypatch.setattr(auth_mod, "_resolve_wsl_powershell_bin", lambda: "/mnt/c/powershell.exe")
    monkeypatch.setattr(subprocess, "run", fake_run)

    assert auth_mod.open_url_in_system_browser("https://accounts.google.com/o/oauth2/auth?state=s1")
    assert seen["cmd"][0] == "/mnt/c/powershell.exe"
    assert seen["input"] == "https://accounts.google.com/o/oauth2/auth?state=s1\n"
