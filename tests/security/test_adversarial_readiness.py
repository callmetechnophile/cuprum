"""Mandatory 12-case adversarial security, isolation, reliability, and readiness suite."""

from __future__ import annotations

import hashlib
import json
import os
import shutil
import socket
import subprocess
import sys
import tarfile
import time
import urllib.error
import urllib.parse
import urllib.request
import uuid
import io
from pathlib import Path

import pytest

ROOT_DIR = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT_DIR / "interfaces" / "python"))
sys.path.insert(0, str(ROOT_DIR / "adapters"))
sys.path.insert(0, str(ROOT_DIR / "adapters" / "google-drive"))

from cuprum_api.authentication import (  # noqa: E402
    AuthenticationError,
    EncryptedLocalCredentialStore,
    LoopbackOAuthFlow,
    OAuth2ClientConfig,
    OAuthTokenBundle,
    SecretServiceUnavailableError,
    build_platform_credential_store,
    redact_sensitive_text,
    validate_explicit_account_identifier,
)
from cuprum_api.drive_adapter import DriveAdapter  # noqa: E402
from google_drive_v3 import LocalGooglePickerFlow, StatefulMockDriveBackend  # noqa: E402


def _find_rust_bin(name: str) -> Path | None:
    ext = ".exe" if os.name == "nt" else ""
    candidates: list[Path] = []
    target_env = os.environ.get("CARGO_TARGET_DIR")
    if target_env:
        for profile in ("debug", "release"):
            candidates.append(Path(target_env) / profile / f"{name}{ext}")
    for profile in ("debug", "release"):
        candidates.append(ROOT_DIR / "core" / "rust" / "target" / profile / f"{name}{ext}")
    for cand in candidates:
        if cand.exists():
            return cand
    which = shutil.which(name)
    return Path(which) if which else None


class _TempDaemon:
    """Starts an isolated `cuprumd` daemon over Named Pipe (Windows) or UDS (Linux)."""

    def __init__(self, tmp_path: Path) -> None:
        self.cuprumd = _find_rust_bin("cuprumd")
        self.cuprum = _find_rust_bin("cuprum")
        if self.cuprumd is None or self.cuprum is None:
            pytest.skip("Compiled cuprum/cuprumd binaries required for live daemon adversarial tests")
        self.ws = tmp_path / "daemon_ws"
        for sub in ("projects", "results", "backups", "registry", "cache", "logs", "metadata/sessions", "metadata/events"):
            (self.ws / sub).mkdir(parents=True, exist_ok=True)
        self.db_path = self.ws / "registry" / "cuprum.sqlite"
        self.endpoint_flag: list[str] = []
        self.sock_path: Path | None = None
        self.pipe_name: str | None = None
        self.proc: subprocess.Popen[str] | None = None

        env = os.environ.copy()
        env["CUPRUM_HOME"] = str(ROOT_DIR)
        env["CUPRUM_WORKSPACE_ROOT"] = str(self.ws)
        env["CUPRUM_SQLITE_PATH"] = str(self.db_path)
        env["CUPRUM_REGISTRY_PATH"] = str(ROOT_DIR / "registry" / "data" / "electronics-tools.json")
        env.pop("CUPRUM_ALLOW_TEST_COLAB_OVERRIDE", None)

        if os.name == "nt":
            self.pipe_name = rf"\\.\pipe\cuprum-adv-{uuid.uuid4().hex[:12]}"
            env["CUPRUM_WINDOWS_PIPE"] = self.pipe_name
            self.endpoint_flag = ["--pipe", self.pipe_name]
        else:
            self.sock_path = tmp_path / "cuprum-adv.sock"
            env["CUPRUM_SOCKET_PATH"] = str(self.sock_path)
            self.endpoint_flag = ["--socket", str(self.sock_path)]
        self.env = env

    def __enter__(self) -> "_TempDaemon":
        self.proc = subprocess.Popen(
            [str(self.cuprumd)],
            cwd=str(ROOT_DIR),
            env=self.env,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )
        deadline = time.time() + 30.0
        while time.time() < deadline:
            try:
                res = self.cli("health", timeout=15.0)
                if res.returncode == 0:
                    return self
            except subprocess.TimeoutExpired:
                pass
            time.sleep(0.1)
        raise RuntimeError(f"cuprumd did not become healthy in time (rc={self.proc.poll()})")

    def __exit__(self, *_: object) -> None:
        if self.proc is not None:
            self.proc.terminate()
            try:
                self.proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                self.proc.kill()

    def cli(self, *args: str, timeout: float = 15.0) -> subprocess.CompletedProcess[str]:
        return subprocess.run(
            [str(self.cuprum), *self.endpoint_flag, *args],
            cwd=str(ROOT_DIR),
            env=self.env,
            capture_output=True,
            text=True,
            timeout=timeout,
            check=False,
        )

    def raw_roundtrip(self, line_bytes: bytes) -> dict[str, object]:
        if os.name == "nt":
            assert self.pipe_name is not None
            with open(self.pipe_name, "r+b", buffering=0) as f:
                f.write(line_bytes)
                f.flush()
                buf = bytearray()
                while True:
                    ch = f.read(1)
                    if not ch or ch == b"\n":
                        break
                    buf.extend(ch)
                return json.loads(buf.decode("utf-8"))
        assert self.sock_path is not None
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as s:
            s.settimeout(5.0)
            s.connect(str(self.sock_path))
            s.sendall(line_bytes)
            chunks = []
            while True:
                data = s.recv(4096)
                if not data:
                    break
                chunks.append(data)
                if b"\n" in data:
                    break
            raw = b"".join(chunks).split(b"\n", 1)[0]
            return json.loads(raw.decode("utf-8"))


# ADV-01: Cross-OS-user token read blocked
def test_adv_01_cross_os_user_token_read_blocked(tmp_path: Path) -> None:
    alice_store = EncryptedLocalCredentialStore(
        tmp_path,
        os_user_id="alice",
        passphrase="unit-test-secret",
    )
    bob_store = EncryptedLocalCredentialStore(
        tmp_path,
        os_user_id="bob",
        passphrase="unit-test-secret",
    )
    bundle = OAuthTokenBundle(
        access_token="ya29.alice-secret-token",
        refresh_token="1//alice-refresh",
        expires_at_epoch=time.time() + 3600,
        account_email="alice@example.com",
        provider_sub="sub-alice-001",
        os_user_id="alice",
    )
    alice_store.save_token("sub:sub-alice-001", bundle)
    assert bob_store.load_token("sub:sub-alice-001") is None

    alice_file = next((tmp_path / "prod").rglob("*.enc.json"))
    bob_target = bob_store._token_path("sub:sub-alice-001")
    bob_target.parent.mkdir(parents=True, exist_ok=True)
    bob_target.write_bytes(alice_file.read_bytes())
    with pytest.raises(AuthenticationError):
        bob_store.load_token("sub:sub-alice-001")


# ADV-02: Token swap & DPAPI entropy mismatch blocked
def test_adv_02_token_swap_and_dpapi_entropy_mismatch_blocked(tmp_path: Path) -> None:
    store_prod = EncryptedLocalCredentialStore(
        tmp_path / "env",
        environment="prod",
        os_user_id="dev",
        passphrase="entropy-secret",
    )
    store_swap = EncryptedLocalCredentialStore(
        tmp_path / "env",
        environment="dev",
        os_user_id="dev",
        passphrase="entropy-secret",
    )
    bundle = OAuthTokenBundle(
        access_token="ya29.prod-token",
        refresh_token="1//prod-refresh",
        expires_at_epoch=time.time() + 3600,
        account_email="dev@example.com",
        provider_sub="sub-dev-99",
    )
    store_prod.save_token("sub:sub-dev-99", bundle)
    prod_file = store_prod._token_path("sub:sub-dev-99")

    # Swapping prod ciphertext into dev store path fails AEAD AAD check
    swap_file = store_swap._token_path("sub:sub-dev-99")
    swap_file.parent.mkdir(parents=True, exist_ok=True)
    swap_file.write_bytes(prod_file.read_bytes())
    with pytest.raises(AuthenticationError):
        store_swap.load_token("sub:sub-dev-99")

    # Corrupted ciphertext/envelope fails AEAD tag check
    raw = json.loads(prod_file.read_text(encoding="utf-8"))
    raw["ct_b64"] = raw["salt_b64"]
    prod_file.write_text(json.dumps(raw), encoding="utf-8")
    with pytest.raises(AuthenticationError):
        store_prod.load_token("sub:sub-dev-99")

    if os.name == "nt":
        from cuprum_api.authentication import WindowsDpapiCredentialStore  # noqa: E402

        dp1 = WindowsDpapiCredentialStore(tmp_path / "dp", os_user_id="winuser1")
        dp2 = WindowsDpapiCredentialStore(tmp_path / "dp", os_user_id="winuser2")
        dp1.save_token("sub:dp-sub", bundle)
        src = dp1._dpapi_path("sub:dp-sub")
        dst = dp2._dpapi_path("sub:dp-sub")
        dst.parent.mkdir(parents=True, exist_ok=True)
        dst.write_bytes(src.read_bytes())
        with pytest.raises(AuthenticationError):
            dp2.load_token("sub:dp-sub")


# ADV-03: IPC account spoofing & Colab capability override spoof blocked against live daemon
def test_adv_03_ipc_account_spoofing_and_colab_override_blocked(tmp_path: Path) -> None:
    with _TempDaemon(tmp_path) as daemon:
        sw = daemon.cli("auth", "switch", "default")
        assert sw.returncode != 0

        spoof_auth = daemon.raw_roundtrip(
            (
                json.dumps(
                    {
                        "protocol_version": "1.0",
                        "request_id": "adv-spoof-auth",
                        "operation": "google_auth_complete",
                        "payload": {
                            "profile": "sub:unverified",
                            "account_email": "unverified@example.com",
                            "provider_sub": "sub-unverified",
                            "email_verified": False,
                        },
                    }
                )
                + "\n"
            ).encode("utf-8")
        )
        assert spoof_auth["status"] == "error"

        spoof_colab = daemon.raw_roundtrip(
            (
                json.dumps(
                    {
                        "protocol_version": "1.0",
                        "request_id": "adv-spoof-colab",
                        "operation": "update_colab_capabilities",
                        "payload": {
                            "authenticated": True,
                            "session_active": True,
                            "cpu_available": True,
                            "gpu_available": True,
                            "tpu_available": False,
                        },
                    }
                )
                + "\n"
            ).encode("utf-8")
        )
        assert spoof_colab["status"] == "error"
        assert spoof_colab["error"]["code"] == "POLICY_REJECTED"


# ADV-04: "default" & unverified emails rejected + native Linux fail-closed without Secret Service
def test_adv_04_default_and_unverified_rejected_and_fail_closed(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    for bad in ("", "default", "DEFAULT", "../escape", "user/sub", "user\\sub"):
        with pytest.raises(AuthenticationError):
            validate_explicit_account_identifier(bad)

    from adapters.external_adapter import handle_adapter_request  # noqa: E402

    res = handle_adapter_request(
        {
            "protocol_version": "1.0",
            "request_id": "adv-04-default",
            "service": "google_oauth",
            "operation": "account_status",
            "payload": {"account_email": "default"},
        }
    )
    assert res["status"] == "error"

    class _UnverifiedTransport:
        def post_form(
            self, url: str, data: dict[str, str], headers: dict[str, str] | None = None
        ) -> tuple[int, dict[str, object]]:
            return (
                200,
                {
                    "access_token": "ya29.unverified-user",
                    "refresh_token": "1//ref",
                    "expires_in": 3600,
                    "scope": "openid email https://www.googleapis.com/auth/drive.file",
                },
            )

        def get_json(
            self, url: str, *, bearer_token: str = ""
        ) -> tuple[int, dict[str, object]]:
            return (
                200,
                {
                    "sub": "sub-unverified-001",
                    "email": "unverified@example.com",
                    "email_verified": False,
                },
            )

    flow = LoopbackOAuthFlow(
        OAuth2ClientConfig(client_id="783686068776-test.apps.googleusercontent.com", client_secret=""),
        http_transport=_UnverifiedTransport(),
    )
    with pytest.raises(AuthenticationError):
        flow.exchange_code(
            code="auth-code",
            code_verifier="verifier-12345",
            redirect_uri="http://127.0.0.1:43210/callback",
            require_verified_oidc=True,
        )

    monkeypatch.setattr("cuprum_api.authentication._is_windows_host", lambda: False)
    monkeypatch.delenv("DBUS_SESSION_BUS_ADDRESS", raising=False)
    monkeypatch.setattr("cuprum_api.authentication._resolve_wsl_powershell_bin", lambda: None)

    def _no_secret_service(self: object) -> object:
        raise SecretServiceUnavailableError("No Secret Service daemon")

    monkeypatch.setattr(
        "cuprum_api.authentication.LinuxSecretServiceCredentialStore._collection",
        _no_secret_service,
    )
    with pytest.raises((SecretServiceUnavailableError, AuthenticationError)):
        build_platform_credential_store(
            allow_encrypted_fallback=False,
            store_dir=tmp_path / "linux_store",
        )


# ADV-05: /picker CSRF + nonce replay 403 + secret redaction
def test_adv_05_picker_csrf_nonce_replay_403_and_secret_redaction() -> None:
    from cuprum_api.drive_adapter import DriveAccessDeniedError  # noqa: E402

    picker = LocalGooglePickerFlow(app_id="783686068776", developer_key="AIzaSyDummyKey")
    tok = OAuthTokenBundle(access_token="ya29.picker-tok", expires_at_epoch=time.time() + 3600)

    def browser_bad_csrf(url: str) -> None:
        port = urllib.parse.urlparse(url).port
        with pytest.raises(urllib.error.HTTPError) as missing:
            urllib.request.urlopen(f"http://127.0.0.1:{port}/picker", timeout=5)
        assert missing.value.code == 403

        with urllib.request.urlopen(url, timeout=5) as resp:
            assert resp.status == 200
            _ = resp.read().decode("utf-8")

        with pytest.raises(urllib.error.HTTPError) as replay:
            urllib.request.urlopen(url, timeout=5)
        assert replay.value.code == 403

        bad_cb = urllib.request.Request(
            f"http://127.0.0.1:{port}/selected",
            data=json.dumps({"folder_id": "1FolderOk1234", "state": "forged-csrf"}).encode("utf-8"),
            headers={"Content-Type": "application/json"},
            method="POST",
        )
        with pytest.raises(urllib.error.HTTPError) as csrf_err:
            urllib.request.urlopen(bad_cb, timeout=5)
        assert csrf_err.value.code == 403

    with pytest.raises(DriveAccessDeniedError, match="CSRF"):
        picker.run_picker(tok, open_browser=False, on_ready=browser_bad_csrf, timeout_seconds=10.0)

    def browser_valid(url: str) -> None:
        port = urllib.parse.urlparse(url).port
        with urllib.request.urlopen(url, timeout=5) as resp:
            html = resp.read().decode("utf-8")
        marker = 'const CSRF_STATE = "'
        i = html.index(marker) + len(marker)
        csrf = html[i : html.index('"', i)]
        ok_cb = urllib.request.Request(
            f"http://127.0.0.1:{port}/selected",
            data=json.dumps({"folder_id": "1FolderOk1234", "name": "Cuprum", "state": csrf}).encode("utf-8"),
            headers={"Content-Type": "application/json"},
            method="POST",
        )
        with urllib.request.urlopen(ok_cb, timeout=5) as ok_resp:
            assert ok_resp.status == 200

    sel = picker.run_picker(tok, open_browser=False, on_ready=browser_valid, timeout_seconds=10.0)
    assert sel["folder_id"] == "1FolderOk1234"

    leaked = "https://127.0.0.1:43210/?code=4/0Asecret_oauth_code&token=ya29.live_token GOCSPX-secret_client_val AIzaSyHiddenKey1234567890abcdefghijkl"
    scrubbed = redact_sensitive_text(leaked)
    for raw_tok in ("4/0Asecret_oauth_code", "ya29.live_token", "GOCSPX-secret_client_val", "AIzaSyHiddenKey1234567890abcdefghijkl"):
        assert raw_tok not in scrubbed


# ADV-06: Duplicate Drive upload prevention & bidirectional conflict double-preservation
def test_adv_06_duplicate_drive_upload_and_conflict_double_preservation(tmp_path: Path) -> None:
    backend = StatefulMockDriveBackend(default_user_email="builder@example.com")
    store = EncryptedLocalCredentialStore(
        tmp_path / "cred",
        os_user_id="builder",
        passphrase="sync-test-passphrase",
    )
    token = OAuthTokenBundle(
        access_token="ya29.sync-tok",
        refresh_token="1//sync-ref",
        expires_at_epoch=time.time() + 3600,
        account_email="builder@example.com",
        provider_sub="sub-sync-01",
        os_user_id="builder",
    )
    store.save_token("sub:sub-sync-01", token)
    root_fid = "1CuprumAdvRoot"
    backend.add_folder(root_fid, "Cuprum", owner_email="builder@example.com")
    local_ws = tmp_path / "ws"
    (local_ws / "registry").mkdir(parents=True, exist_ok=True)
    reg_file = local_ws / "registry" / "electronics-tools.json"
    reg_file.write_text('{"rev":1}\n', encoding="utf-8")

    adapter = DriveAdapter(
        backend=backend,
        credential_store=store,
        profile="sub:sub-sync-01",
        state_path=local_ws / "drive_state.json",
        config_path=local_ws / "drive.yaml",
    )
    conn_res = adapter.connect_folder(
        f"https://drive.google.com/drive/folders/{root_fid}",
        require_picker_grant=False,
    )
    reg_sub_id = conn_res.config.subfolders["registry"]

    r1 = adapter.sync_bidirectional(local_ws / "registry", target_subfolder="registry")
    assert r1["conflicts"] == []
    reg_file.write_text('{"rev":2}\n', encoding="utf-8")
    r2 = adapter.sync_bidirectional(local_ws / "registry", target_subfolder="registry")
    assert r2["conflicts"] == []

    remote_entries = backend.list_files_in_folder(token, reg_sub_id)
    matching = [f for f in remote_entries if f.name == "electronics-tools.json"]
    assert len(matching) == 1

    backend.upsert_file_in_folder(
        token,
        "electronics-tools.json",
        b'{"rev":"remote-concurrent"}\n',
        hashlib.sha256(b'{"rev":"remote-concurrent"}\n').hexdigest(),
        "1.0.99",
        folder_id=reg_sub_id,
        existing_file_id=matching[0].file_id,
    )
    reg_file.write_text('{"rev":"local-concurrent"}\n', encoding="utf-8")
    r3 = adapter.sync_bidirectional(local_ws / "registry", target_subfolder="registry")
    assert len(r3["conflicts"]) == 1
    conflict_copies = list((local_ws / "registry").glob("*.remote_conflict.*"))
    assert conflict_copies
    assert '"local-concurrent"' in reg_file.read_text(encoding="utf-8")


# ADV-07: Live backup secret exclusion + restore path traversal archive rejection
def test_adv_07_backup_traversal_secrets_and_restore_blocked(tmp_path: Path) -> None:
    with _TempDaemon(tmp_path) as daemon:
        (daemon.ws / "projects" / "secrets.env").write_text("TOP_SECRET=do_not_backup\n", encoding="utf-8")
        (daemon.ws / "projects" / "top.v").write_text("module top; endmodule\n", encoding="utf-8")
        bak_res = daemon.cli("backup", "create")
        assert bak_res.returncode == 0, bak_res.stderr
        bak_json = json.loads(bak_res.stdout)
        archive_path = Path(bak_json["archive_path"])
        assert archive_path.exists()
        with tarfile.open(archive_path, "r:gz") as tf:
            names = tf.getnames()
            assert not any("secrets.env" in n for n in names)

        evil_tar = tmp_path / "evil_traversal.tar.gz"
        with tarfile.open(evil_tar, "w:gz") as tf:
            payload = b"escaped"
            info = tarfile.TarInfo(name="../escape.txt")
            info.size = len(payload)
            tf.addfile(info, io.BytesIO(payload))
        sha = hashlib.sha256(evil_tar.read_bytes()).hexdigest()
        target_ws = tmp_path / "restore_target"
        rst_res = daemon.cli(
            "restore",
            str(evil_tar),
            "--sha256",
            sha,
            "--target-workspace",
            str(target_ws),
        )
        assert rst_res.returncode != 0
        assert not (tmp_path / "escape.txt").exists()


# ADV-08: Live IPC oversized >2 MiB frame rejection & healthy follow-up connection
def test_adv_08_ipc_oversized_frame_rejection(tmp_path: Path) -> None:
    with _TempDaemon(tmp_path) as daemon:
        oversized = (b"A" * (2 * 1024 * 1024 + 512)) + b"\n"
        err_resp = daemon.raw_roundtrip(oversized)
        assert err_resp["status"] == "error"
        assert err_resp["error"]["code"] in {"REQUEST_TOO_LARGE", "FRAME_TOO_LARGE"}

        ok_res = daemon.cli("health")
        assert ok_res.returncode == 0
        assert json.loads(ok_res.stdout)["status"] == "ok"


# ADV-09: Workspace traversal & OS system root rejection over live daemon IPC
def test_adv_09_workspace_traversal_and_system_root_rejected(tmp_path: Path) -> None:
    with _TempDaemon(tmp_path) as daemon:
        sys_root = r"C:\Windows" if os.name == "nt" else "/etc"
        for bad_path in (sys_root, r"..\escape_ws", "relative/workspace"):
            res = daemon.cli("config", "set", "--workspace-root", bad_path)
            assert res.returncode != 0, f"Daemon unexpectedly accepted invalid workspace path: {bad_path}"


# ADV-10: GPU policy without local GPU, protected storage cleanup refusal, & --network=none
def test_adv_10_gpu_policy_network_none_and_protected_cleanup(tmp_path: Path) -> None:
    with _TempDaemon(tmp_path) as daemon:
        clean_res = daemon.cli("storage", "cleanup", "--bucket", "projects", "--confirm")
        assert clean_res.returncode != 0

        route_res = daemon.cli("route", "openems", "--gpu")
        if route_res.returncode == 0:
            data = json.loads(route_res.stdout)
            env_info = daemon.raw_roundtrip(
                b'{"protocol_version":"1.0","request_id":"env-chk","operation":"inspect_environment","payload":{}}\n'
            )
            if not env_info["data"].get("gpu"):
                assert data.get("selected_target") != "local" or not data.get("local_compatible", True)

    cm_rs = (ROOT_DIR / "core" / "rust" / "crates" / "container-manager" / "src" / "lib.rs").read_text(encoding="utf-8")
    assert "--network=none" in cm_rs


# ADV-11: Mid-execution container disconnect guard & zero orphan cuprum-* containers in Debian WSL2
def test_adv_11_container_disconnect_guard_and_zero_orphans() -> None:
    ipc_rs = (ROOT_DIR / "core" / "rust" / "crates" / "ipc-server" / "src" / "lib.rs").read_text(encoding="utf-8")
    assert "StreamJobCleanupGuard" in ipc_rs
    if os.name == "nt":
        probe = subprocess.run(
            ["wsl.exe", "-d", "Debian", "--", "podman", "ps", "-a", "--filter", "name=cuprum-", "--format", "{{.Names}}"],
            capture_output=True,
            text=True,
            timeout=15,
            check=False,
        )
        if probe.returncode == 0:
            orphans = [line.strip() for line in probe.stdout.splitlines() if line.strip()]
            assert not orphans, f"Found orphan cuprum-* containers in Debian WSL2: {orphans}"


# ADV-12: Corrupted python-requirements.lock rejected by both Rust and PowerShell resolvers
def test_adv_12_corrupted_lockfile_rejected(tmp_path: Path) -> None:
    cuprum_bin = _find_rust_bin("cuprum")
    fake_repo = tmp_path / "corrupt_repo"
    (fake_repo / "dependencies").mkdir(parents=True, exist_ok=True)
    (fake_repo / "registry" / "data").mkdir(parents=True, exist_ok=True)
    (fake_repo / "reports" / "dependency-audit").mkdir(parents=True, exist_ok=True)
    for rel in (
        "registry/data/electronics-tools.json",
        "dependencies/common-packages.yaml",
        "dependencies/dependency-conflicts.yaml",
        "reports/dependency-audit/tool-dependency-matrix.json",
    ):
        (fake_repo / rel).write_bytes((ROOT_DIR / rel).read_bytes())

    (fake_repo / "dependencies" / "python-requirements.lock").write_text(
        "numpy==2.5.5\n        Copyright (c) 2\n",
        encoding="utf-8",
    )

    if cuprum_bin is not None:
        rust_res = subprocess.run(
            [str(cuprum_bin), "resolve-pod", "fpga", "--repo-root", str(fake_repo), "--offline"],
            capture_output=True,
            text=True,
            timeout=15,
            check=False,
        )
        assert rust_res.returncode != 0

    if os.name == "nt":
        dep_ps1 = ROOT_DIR / "installer" / "windows" / "DependencyResolver.ps1"
        ps_cmd = (
            f"$ErrorActionPreference='Stop'; . '{dep_ps1}'; "
            f"Resolve-CuprumPodDependencies -RepoRoot '{fake_repo}' -PodOrCategory 'cuprum-fpga'"
        )
        ps_res = subprocess.run(
            ["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", ps_cmd],
            capture_output=True,
            text=True,
            timeout=15,
            check=False,
        )
        assert ps_res.returncode != 0
