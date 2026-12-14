"""Comprehensive test suite for per-user Google Drive OAuth, Picker, sync, Rust 12-RPC control, and WSL2 bridge."""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import threading
import urllib.request
import uuid
from pathlib import Path
from typing import Any

import pytest

ROOT_DIR = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT_DIR))
sys.path.insert(0, str(ROOT_DIR / "interfaces" / "python"))
sys.path.insert(0, str(ROOT_DIR / "adapters" / "google-drive"))

from cuprum_api import (  # noqa: E402
    DRIVE_FILE_SCOPE,
    DriveAccessDeniedError,
    DriveAdapter,
    DriveFolderNotFoundError,
    DriveInsufficientPermissionsError,
    LoopbackOAuthFlow,
    OAuth2ClientConfig,
    OAuthTokenBundle,
    WindowsDpapiCredentialStore,
    authorize_folder_via_picker,
    PickerSelectionGrant,
)
from cuprum_api.authentication import AuthenticationError, TokenExpiredError  # noqa: E402
from cuprum_api.ipc import IpcTransportError, UnixSocketTransport, WindowsNamedPipeTransport  # noqa: E402
from google_drive_v3 import LocalGooglePickerFlow, StatefulMockDriveBackend  # noqa: E402


class _ScenarioOAuthHttp:
    def __init__(self, *, mode: str = "ok") -> None:
        self.mode = mode
        self.revoked: list[str] = []

    def post_form(self, url: str, data: dict[str, str]) -> tuple[int, dict[str, Any]]:
        if url.endswith("/revoke"):
            self.revoked.append(data["token"])
            return 200, {}
        if data.get("grant_type") == "authorization_code":
            if self.mode == "bad_code":
                return 400, {"error": "invalid_grant", "error_description": "Invalid authorization code"}
            return 200, {
                "access_token": "acc-user-token-xyz",
                "refresh_token": "ref-user-token-xyz",
                "expires_in": 3600,
            }
        if data.get("grant_type") == "refresh_token":
            if self.mode == "bad_refresh":
                return 400, {"error": "invalid_grant"}
            return 200, {"access_token": "acc-refreshed-xyz", "expires_in": 3600}
        return 404, {"error": "unknown"}


def test_env_app_config_and_multi_account_environment_isolation(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setenv("CUPRUM_GOOGLE_CLIENT_ID_DEV", "111111-dev.apps.googleusercontent.com")
    monkeypatch.setenv("CUPRUM_GOOGLE_CLIENT_ID_PROD", "222222-prod.apps.googleusercontent.com")
    monkeypatch.setenv("CUPRUM_GOOGLE_PICKER_API_KEY_PROD", "AIzaFakePickerKeyOnly")

    dev_cfg = OAuth2ClientConfig.from_env(environment="dev")
    prod_cfg = OAuth2ClientConfig.from_env(environment="prod")
    assert dev_cfg.client_id.startswith("111111")
    assert prod_cfg.client_id.startswith("222222")
    assert prod_cfg.project_number == "222222"
    assert prod_cfg.picker_api_key == "AIzaFakePickerKeyOnly"

    # Separate dev and prod token storage without plaintext leak in dev/prod DPAPI bins
    dev_store = WindowsDpapiCredentialStore(tmp_path / "creds", environment="dev", allow_linux_file_fallback=True)
    prod_store = WindowsDpapiCredentialStore(tmp_path / "creds", environment="prod", allow_linux_file_fallback=True)
    dev_store.save_token(
        "alice@example.com",
        OAuthTokenBundle(access_token="tok-dev-secret-999", refresh_token="ref-dev", account_email="alice@example.com", environment="dev"),
    )
    prod_store.save_token(
        "alice@example.com",
        OAuthTokenBundle(access_token="tok-prod-secret-888", refresh_token="ref-prod", account_email="alice@example.com", environment="prod"),
    )
    assert dev_store.load_token("alice@example.com").access_token == "tok-dev-secret-999"  # type: ignore[union-attr]
    assert prod_store.load_token("alice@example.com").access_token == "tok-prod-secret-888"  # type: ignore[union-attr]

    if os.name == "nt":
        raw_cipher = (tmp_path / "creds" / "prod" / "alice_example.com.dpapi.bin").read_bytes()
        assert b"tok-prod-secret-888" not in raw_cipher


def test_oauth_error_cases_and_revocation(tmp_path: Path) -> None:
    cfg = OAuth2ClientConfig(client_id="783686068776-test.apps.googleusercontent.com")
    bad_code_flow = LoopbackOAuthFlow(cfg, _ScenarioOAuthHttp(mode="bad_code"))
    with pytest.raises(AuthenticationError, match="token exchange failed"):
        bad_code_flow.exchange_code(code="bad", redirect_uri="http://127.0.0.1:9999", code_verifier="ver")

    bad_ref_flow = LoopbackOAuthFlow(cfg, _ScenarioOAuthHttp(mode="bad_refresh"))
    with pytest.raises(AuthenticationError, match="revoked"):
        bad_ref_flow.refresh_access_token(
            OAuthTokenBundle(access_token="old", refresh_token="revoked-ref", expires_at_epoch=1.0)
        )

    ok_http = _ScenarioOAuthHttp(mode="ok")
    ok_flow = LoopbackOAuthFlow(cfg, ok_http)
    store = WindowsDpapiCredentialStore(tmp_path / "creds", allow_linux_file_fallback=True)
    store.save_token("default", OAuthTokenBundle(access_token="acc-1", refresh_token="ref-1"))
    assert ok_flow.revoke_and_logout(store, "default") is True
    assert ok_http.revoked == ["ref-1"]
    assert store.load_token("default") is None


def test_google_picker_loopback_html_and_folder_selection() -> None:
    picker = LocalGooglePickerFlow(app_id="783686068776", developer_key="dev-key-123")
    html = picker.build_picker_html(access_token="acc-tok", csrf_state="csrf-state-xyz")
    assert "DocsView(google.picker.ViewId.FOLDERS)" in html
    assert ".setIncludeFolders(true)" in html
    assert ".setSelectFolderEnabled(true)" in html
    assert '.setAppId("783686068776")' in html
    assert '.setDeveloperKey("dev-key-123")' in html

    # Real loopback HTTP round-trip: GET /picker -> extract CSRF_STATE -> POST /selected
    import re

    token = OAuthTokenBundle(access_token="acc-tok")
    selected_out: dict[str, Any] = {}
    err_box: list[BaseException] = []
    url_ready = threading.Event()
    picker_url_box: list[str] = []

    def _on_ready(url: str) -> None:
        picker_url_box.append(url)
        url_ready.set()

    def _run() -> None:
        try:
            selected_out.update(picker.run_picker(token, timeout_seconds=5.0, open_browser=False, on_ready=_on_ready))
        except BaseException as exc:  # pragma: no cover
            err_box.append(exc)

    t = threading.Thread(target=_run, daemon=True)
    t.start()
    assert url_ready.wait(timeout=3.0)
    picker_url = picker_url_box[0]
    page_html = urllib.request.urlopen(picker_url, timeout=3.0).read().decode("utf-8")
    m = re.search(r'const CSRF_STATE = "([^"]+)";', page_html)
    assert m is not None
    base_url = picker_url.rsplit("/", 1)[0]
    post_req = urllib.request.Request(
        f"{base_url}/selected",
        data=json.dumps({"state": m.group(1), "folder_id": "fld_picked_9988", "name": "MyCuprum"}).encode("utf-8"),
        headers={"Content-Type": "application/json"},
        method="POST",
    )
    with urllib.request.urlopen(post_req, timeout=3.0) as resp:
        assert resp.status == 200
    t.join(timeout=3.0)
    assert not err_box
    assert selected_out["folder_id"] == "fld_picked_9988"
    assert selected_out["folder_name"] == "MyCuprum"

    with pytest.raises(TokenExpiredError):
        picker.run_picker(OAuthTokenBundle(access_token="exp", expires_at_epoch=1.0), open_browser=False)


def test_trashed_folder_existing_cuprum_reuse_and_opt_in_project_sync(tmp_path: Path) -> None:
    backend = StatefulMockDriveBackend()
    backend.add_folder("fld_trashed_1234", "OldCuprum", trashed=True, owner_email="alice@example.com")
    backend.add_folder("fld_root_alice_1", "Work", owner_email="alice@example.com")
    backend.add_folder("fld_existing_cup", "Cuprum", parent_id="fld_root_alice_1", owner_email="alice@example.com")
    backend.add_folder("fld_readonly_12", "RO", can_create=False, can_update=False, owner_email="alice@example.com")

    store = WindowsDpapiCredentialStore(tmp_path / "creds", allow_linux_file_fallback=True)
    tok = OAuthTokenBundle(
        access_token="tok-alice",
        refresh_token="ref-alice",
        account_email="alice@example.com",
        picker_granted_folder_ids=("fld_trashed_1234", "fld_root_alice_1", "fld_readonly_12"),
    )
    store.save_token("default", tok)

    from cuprum_api import DriveAdapter

    adapter = DriveAdapter(
        backend=backend,
        credential_store=store,
        sync_db_path=tmp_path / "sync.db",
        config_path=tmp_path / "drive.yaml",
    )

    with pytest.raises(DriveFolderNotFoundError, match="trashed"):
        adapter.connect_folder("https://drive.google.com/drive/folders/fld_trashed_1234")

    with pytest.raises(DriveInsufficientPermissionsError):
        adapter.connect_folder("https://drive.google.com/drive/folders/fld_readonly_12")

    conn = adapter.connect_folder(
        "https://drive.google.com/drive/folders/fld_root_alice_1",
        sync_projects=True,
        sync_results=False,
    )
    # Reused existing `Cuprum` folder without duplicate & created all 6 subfolders
    assert conn.config.cuprum_root_id == "fld_existing_cup"
    assert set(conn.config.subfolders.keys()) == {
        "registry",
        "schemas",
        "configs",
        "backups",
        "projects",
        "simulation_results",
    }
    assert conn.config.sync_projects is True
    assert conn.config.sync_results is False


def _spawn_cuprumd_for_drive_test(db_path: Path) -> tuple[subprocess.Popen[str], str]:
    cuprumd_bin = ROOT_DIR / "core" / "rust" / "target" / "debug" / ("cuprumd.exe" if os.name == "nt" else "cuprumd")
    env = os.environ.copy()
    env["CUPRUM_REGISTRY_PATH"] = str(ROOT_DIR / "registry" / "data" / "electronics-tools.json")
    env["CUPRUM_SQLITE_PATH"] = str(db_path)
    pipe_or_sock = (
        rf"\\.\pipe\cuprum-drive-test-{uuid.uuid4().hex}"
        if os.name == "nt"
        else str(db_path.parent / "cuprum.sock")
    )
    if os.name == "nt":
        env["CUPRUM_WINDOWS_PIPE"] = pipe_or_sock
    else:
        env["CUPRUM_SOCKET_PATH"] = pipe_or_sock
    proc = subprocess.Popen(
        [str(cuprumd_bin)],
        cwd=str(ROOT_DIR),
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )
    assert proc.stdout is not None
    line = proc.stdout.readline()
    if "listening on" not in line:
        proc.kill()
        raise RuntimeError(f"cuprumd failed: {line!r}")
    return proc, pipe_or_sock


def test_real_rust_12_rpc_drive_workflow_conflicts_and_cross_user_isolation(tmp_path: Path) -> None:
    cuprumd_bin = ROOT_DIR / "core" / "rust" / "target" / "debug" / ("cuprumd.exe" if os.name == "nt" else "cuprumd")
    if os.name == "nt" and not cuprumd_bin.exists():
        pytest.fail(f"Missing {cuprumd_bin}")
    if os.name != "nt":
        target_dir = os.environ.get("CARGO_TARGET_DIR")
        cands = [
            cuprumd_bin,
            ROOT_DIR / "core" / "rust" / "target" / "release" / "cuprumd",
            Path("/usr/local/bin/cuprumd"),
        ]
        if target_dir:
            cands.insert(0, Path(target_dir) / "debug" / "cuprumd")
        which = shutil.which("cuprumd")
        if which:
            cands.append(Path(which))
        found = next((p for p in cands if p.exists()), None)
        if found is None:
            pytest.skip("Linux cuprumd binary not present")
        cuprumd_bin = found

    db_path = tmp_path / "cuprum_drive_test.db"
    proc, endpoint = _spawn_cuprumd_for_drive_test(db_path) if os.name == "nt" else (None, "")
    if os.name != "nt":
        env = os.environ.copy()
        env["CUPRUM_REGISTRY_PATH"] = str(ROOT_DIR / "registry" / "data" / "electronics-tools.json")
        env["CUPRUM_SQLITE_PATH"] = str(db_path)
        endpoint = str(tmp_path / "cuprum_drive_test.sock")
        env["CUPRUM_SOCKET_PATH"] = endpoint
        proc = subprocess.Popen(
            [str(cuprumd_bin)], cwd=str(ROOT_DIR), env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True
        )
        assert proc.stdout is not None and "listening on" in proc.stdout.readline()

    try:
        backend = StatefulMockDriveBackend(default_user_email="alice@example.com")
        backend.add_folder("fld_alice_drive_9", "Work", owner_email="alice@example.com")
        cred_store = WindowsDpapiCredentialStore(tmp_path / "creds", allow_linux_file_fallback=True)
        transport: Any = (
            WindowsNamedPipeTransport(endpoint) if os.name == "nt" else UnixSocketTransport(endpoint)
        )
        if os.name == "nt":
            cuprum_bin = ROOT_DIR / "core" / "rust" / "target" / "debug" / "cuprum.exe"
        else:
            cuprum_cands = [
                cuprumd_bin.parent / "cuprum",
                ROOT_DIR / "core" / "rust" / "target" / "debug" / "cuprum",
                Path("/mnt/d/Electronics/cache/rust-target-linux/release/cuprum"),
                Path("/usr/local/bin/cuprum"),
            ]
            which_cli = shutil.which("cuprum")
            if which_cli:
                cuprum_cands.append(Path(which_cli))
            cuprum_bin = next(p for p in cuprum_cands if p.exists())
        adapter = DriveAdapter(
            backend=backend,
            credential_store=cred_store,
            state_path=tmp_path / "py_drive_sync.json",
            config_path=tmp_path / "py_drive_cfg.yaml",
        )

        # 1. Local-only Cuprum continues working even when Drive is disconnected
        assert transport.call("health_check")["status"] == "ok"
        assert transport.call("google_account_status", {"environment": "prod"})["connected"] is False

        # 2. Authenticate Alice via Rust google_auth_start -> google_auth_complete
        started = transport.call(
            "google_auth_start",
            {"environment": "prod", "scopes": [DRIVE_FILE_SCOPE], "client_id_configured": True},
        )
        alice_tok = OAuthTokenBundle(
            access_token="tok-alice-live",
            refresh_token="ref-alice-live",
            account_email="alice@example.com",
            display_name="Alice Engineer",
            picker_granted_folder_ids=("fld_alice_drive_9",),
        )
        cred_store.save_token("default", alice_tok)
        acct = transport.call(
            "google_auth_complete",
            {
                "environment": "prod",
                "session_id": started["session_id"],
                "account_email": alice_tok.account_email,
                "display_name": alice_tok.display_name,
                "scopes": list(alice_tok.scopes),
                "has_refresh_token": True,
                "credential_store_backend": "windows_dpapi",
            },
        )
        assert acct["connected"] is True
        assert acct["account_email"] == "alice@example.com"
        assert "access_token" not in json.dumps(acct)

        # 3. Connect & initialize Cuprum/ via Rust google_select/validate/initialize_folder
        folder_url = "https://drive.google.com/drive/folders/fld_alice_drive_9"
        transport.call(
            "google_select_folder",
            {
                "environment": "prod",
                "account_email": "alice@example.com",
                "folder_id": "fld_alice_drive_9",
                "folder_name": "Work",
                "folder_url": folder_url,
                "selection_method": "picker",
            },
        )
        conn_res = adapter.connect_folder(folder_url, sync_projects=True, sync_results=True)
        caps = conn_res.config.capabilities
        transport.call(
            "google_validate_folder",
            {
                "environment": "prod",
                "account_email": "alice@example.com",
                "folder_id": conn_res.config.folder_id,
                "can_read": caps.can_read,
                "can_create": caps.can_create,
                "can_update": caps.can_update,
                "can_delete": caps.can_delete,
                "trashed": False,
            },
        )
        binding = transport.call(
            "google_initialize_folder",
            {
                "environment": "prod",
                "account_email": "alice@example.com",
                "folder_id": conn_res.config.folder_id,
                "cuprum_root_id": conn_res.config.cuprum_root_id,
                "subfolders": conn_res.config.subfolders,
                "sync_projects": True,
                "sync_results": False,
            },
        )
        assert binding["initialized"] is True

        # 4. Sync registry + projects, create conflict, record in Rust & resolve
        sync_root = tmp_path / "local_cuprum"
        reg_dir = sync_root / "registry"
        proj_dir = sync_root / "projects"
        reg_dir.mkdir(parents=True)
        proj_dir.mkdir(parents=True)
        (reg_dir / "electronics-tools.json").write_text('{"rev": 1}\n', encoding="utf-8")
        (proj_dir / "rf_amp.json").write_text('{"sim": "sparam"}\n', encoding="utf-8")

        sync_reg = adapter.sync_bidirectional(reg_dir, target_subfolder="registry")
        sync_proj = adapter.sync_bidirectional(proj_dir, target_subfolder="projects")
        rust_audit = transport.call(
            "google_sync_now",
            {
                "environment": "prod",
                "account_email": "alice@example.com",
                "direction": "bidirectional",
                "folder_id": "fld_alice_drive_9",
                "uploaded_count": len(sync_reg["uploaded"]) + len(sync_proj["uploaded"]),
                "downloaded_count": 0,
                "sync_status": "completed",
            },
        )
        assert rust_audit["uploaded_count"] == 2

        # Simulate remote + local edit simultaneously -> preserve both + resolve in Rust
        import hashlib

        reg_sub_id = adapter.folder_config.subfolders["registry"]  # type: ignore[union-attr]
        remote_bytes = b'{"rev": "remote"}\n'
        backend.upsert_file_in_folder(
            alice_tok,
            "electronics-tools.json",
            remote_bytes,
            hashlib.sha256(remote_bytes).hexdigest(),
            "1.0.2",
            folder_id=reg_sub_id,
        )
        (reg_dir / "electronics-tools.json").write_text('{"rev": "local"}\n', encoding="utf-8")

        sync2 = adapter.sync_bidirectional(reg_dir, target_subfolder="registry")
        rust_conflicts = [
            {
                "logical_path": f"registry/{c['name']}",
                "drive_file_id": c.get("drive_file_id"),
                "local_sha256": None,
                "remote_sha256": None,
                "preserved_remote_path": str(c.get("preserved_remote_copy", "")),
            }
            for c in sync2["conflicts"]
        ]
        audit2 = transport.call(
            "google_sync_now",
            {
                "environment": "prod",
                "account_email": "alice@example.com",
                "direction": "bidirectional",
                "folder_id": "fld_alice_drive_9",
                "uploaded_count": 0,
                "downloaded_count": 0,
                "sync_status": "completed_with_conflicts",
                "conflicts": rust_conflicts,
            },
        )
        assert audit2["conflict_count"] == 1
        st = transport.call("google_sync_status", {"environment": "prod"})
        assert st["unresolved_conflicts"] == 1
        cid = st["conflicts"][0]["conflict_id"]
        resolved = transport.call(
            "google_resolve_conflict",
            {"environment": "prod", "conflict_id": cid, "resolution": "keep_both"},
        )
        assert resolved["resolved"] is True

        # 5. Cross-user isolation: switch to Bob, Bob cannot claim Alice's folder
        transport.call(
            "google_auth_complete",
            {
                "environment": "prod",
                "account_email": "bob@example.com",
                "scopes": [DRIVE_FILE_SCOPE],
                "has_refresh_token": True,
                "credential_store_backend": "windows_dpapi",
            },
        )
        with pytest.raises(IpcTransportError):
            transport.call(
                "google_select_folder",
                {
                    "environment": "prod",
                    "account_email": "bob@example.com",
                    "folder_id": "fld_alice_drive_9",
                    "folder_name": "Work",
                    "folder_url": folder_url,
                    "selection_method": "manual_url",
                },
            )
        bob_tok = authorize_folder_via_picker(
            OAuthTokenBundle(access_token="tok-bob", account_email="bob@example.com"),
            PickerSelectionGrant(folder_id="fld_alice_drive_9", granted_by_picker=True),
        )
        cred_store.save_token("default", bob_tok)
        with pytest.raises(DriveAccessDeniedError):
            adapter.connect_folder(folder_url)

        # 6. Rust CLI `cuprum drive status` works & never exposes tokens
        ep_flag = ["--pipe", endpoint] if os.name == "nt" else ["--socket", endpoint]
        cli_out = subprocess.run(
            [str(cuprum_bin), *ep_flag, "drive", "status"], capture_output=True, text=True, check=False
        )
        assert cli_out.returncode == 0
        assert "access_token" not in cli_out.stdout
    finally:
        if proc is not None:
            proc.terminate()
            proc.wait(timeout=5)


def test_wsl2_windows_dpapi_credential_bridge_when_in_wsl(tmp_path: Path) -> None:
    if os.name == "nt" or not shutil.which("powershell.exe"):
        pytest.skip("WSL2->Windows DPAPI bridge test runs inside WSL2 with powershell.exe.")

    store = WindowsDpapiCredentialStore(Path("/mnt/d/Electronics/secrets/tokens"), environment="dev")
    profile = f"wsl_test_{uuid.uuid4().hex[:8]}@example.com"
    try:
        bundle = OAuthTokenBundle(
            access_token="wsl-bridge-secret-token",
            refresh_token="wsl-bridge-refresh",
            account_email=profile,
            environment="dev",
        )
        store.save_token(profile, bundle)
        cipher_file = store._dpapi_path(profile)
        assert cipher_file.exists()
        assert b"wsl-bridge-secret-token" not in cipher_file.read_bytes()
        loaded = store.load_token(profile)
        assert loaded is not None
        assert loaded.access_token == "wsl-bridge-secret-token"
    finally:
        store.delete_token(profile)
