"""Strict Rust Core / Python External Adapter architecture integration tests."""

from __future__ import annotations

import io
import json
import os
import sqlite3
import subprocess
import sys
import tarfile
import uuid
from pathlib import Path
from typing import Any

import pytest

ROOT_DIR = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT_DIR))
sys.path.insert(0, str(ROOT_DIR / "interfaces" / "python"))
sys.path.insert(0, str(ROOT_DIR / "adapters" / "google-drive"))

from cuprum_api import (  # noqa: E402
    DriveAccessDeniedError,
    DriveAdapter,
    FileCredentialStore,
    OAuthTokenBundle,
    PickerSelectionGrant,
    authorize_folder_via_picker,
)
from cuprum_api.ipc import IpcTransportError, UnixSocketTransport, WindowsNamedPipeTransport  # noqa: E402
from google_drive_v3 import StatefulMockDriveBackend  # noqa: E402


def _locate_rust_bin(name: str) -> Path:
    if os.name == "nt":
        candidates = [
            ROOT_DIR / "core" / "rust" / "target" / "debug" / f"{name}.exe",
            ROOT_DIR / "core" / "rust" / "target" / "release" / f"{name}.exe",
        ]
    else:
        candidates = [
            Path("/mnt/d/Electronics/cache/rust-target-linux/release") / name,
            Path("/mnt/d/Electronics/cache/rust-target-linux/debug") / name,
            Path("/usr/local/bin") / name,
            ROOT_DIR / "core" / "rust" / "target" / "debug" / name,
        ]
    for cand in candidates:
        if cand.exists():
            return cand
    pytest.fail(f"Missing compiled Rust binary `{name}`; checked: {[str(c) for c in candidates]}")


def _spawn_cuprumd_ipc(tmp_path: Path, db_path: Path) -> tuple[subprocess.Popen[str], Any, list[str]]:
    cuprumd_bin = _locate_rust_bin("cuprumd")
    env = os.environ.copy()
    env["CUPRUM_REGISTRY_PATH"] = str(ROOT_DIR / "registry" / "data" / "electronics-tools.json")
    env["CUPRUM_SQLITE_PATH"] = str(db_path)
    env["CUPRUM_PYTHON"] = sys.executable
    if os.name == "nt":
        endpoint = rf"\\.\pipe\cuprum-redesign-{uuid.uuid4().hex}"
        env["CUPRUM_WINDOWS_PIPE"] = endpoint
        transport: Any = WindowsNamedPipeTransport(endpoint)
        cli_flags = ["--pipe", endpoint]
    else:
        endpoint = str(tmp_path / f"cuprum_{uuid.uuid4().hex[:8]}.sock")
        env["CUPRUM_SOCKET_PATH"] = endpoint
        transport = UnixSocketTransport(endpoint)
        cli_flags = ["--socket", endpoint]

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
        stderr_out = proc.stderr.read() if proc.stderr else ""
        proc.kill()
        raise RuntimeError(f"cuprumd failed to start: stdout={line!r}, stderr={stderr_out!r}")
    if os.name != "nt":
        import time

        deadline = time.time() + 3.0
        while time.time() < deadline and not Path(endpoint).exists():
            time.sleep(0.05)
    return proc, transport, cli_flags


def _run_rust_cli(cli_flags: list[str], *args: str) -> dict[str, Any]:
    cuprum_bin = _locate_rust_bin("cuprum")
    res = subprocess.run(
        [str(cuprum_bin), *cli_flags, *args],
        cwd=str(ROOT_DIR),
        capture_output=True,
        text=True,
        check=False,
    )
    assert res.returncode == 0, f"cuprum {args} failed: stderr={res.stderr}\nstdout={res.stdout}"
    return json.loads(res.stdout)


def test_strict_python_confinement_and_canonical_profiles() -> None:
    forbidden_python_paths = [
        ROOT_DIR / "interfaces" / "python" / "cli",
        ROOT_DIR / "interfaces" / "python" / "cuprum_api" / "diagnostics.py",
        ROOT_DIR / "interfaces" / "python" / "cuprum_api" / "workspace.py",
        ROOT_DIR / "interfaces" / "python" / "cuprum_api" / "sync_db.py",
        ROOT_DIR / "interfaces" / "python" / "cuprum_api" / "registry_client.py",
        ROOT_DIR / "interfaces" / "python" / "cuprum_api" / "storage_client.py",
        ROOT_DIR / "interfaces" / "python" / "cuprum_api" / "job_client.py",
        ROOT_DIR / "interfaces" / "python" / "cuprum_api" / "router_client.py",
        ROOT_DIR / "interfaces" / "python" / "cuprum_api" / "client.py",
        ROOT_DIR / "adapters" / "podman" / "podman_adapter.py",
        ROOT_DIR / "workloads" / "analyzers",
        ROOT_DIR / "workloads" / "workflows",
        ROOT_DIR / "workloads" / "profiles" / "tool_profiles.yaml",
    ]
    for p in forbidden_python_paths:
        assert not p.exists(), f"Prohibited local-system Python module/duplicate still exists: {p}"
    assert (ROOT_DIR / "workloads" / "profiles" / "tool_profiles.json").exists()
    assert (ROOT_DIR / "adapters" / "external_adapter.py").exists()


def test_public_link_editor_warning_and_explicit_opt_in(tmp_path: Path) -> None:
    backend = StatefulMockDriveBackend()
    folder_id = "1PublicEditorFolder123"
    backend.add_folder(folder_id, "Shared Public Folder", anyone_with_link_editor=True)

    token = authorize_folder_via_picker(
        OAuthTokenBundle(access_token="tok-pub", account_email="builder@example.com"),
        PickerSelectionGrant(folder_id=folder_id, granted_by_picker=True),
    )
    cred_store = FileCredentialStore(tmp_path / "creds")
    cred_store.save_token("default", token)

    adapter = DriveAdapter(
        backend=backend,
        credential_store=cred_store,
        state_path=tmp_path / "sync.json",
        config_path=tmp_path / "drive.yaml",
    )
    folder_url = f"https://drive.google.com/drive/folders/{folder_id}"

    with pytest.raises(DriveAccessDeniedError, match="Anyone with the link"):
        adapter.connect_folder(folder_url, config_path=tmp_path / "drive.yaml", allow_public_link=False)

    res = adapter.connect_folder(folder_url, config_path=tmp_path / "drive.yaml", allow_public_link=True)
    assert res.connected
    assert len(res.security_warnings) == 1
    assert "not private authentication" in res.security_warnings[0]


def test_real_rust_cli_config_projects_session_provenance_backup_and_restore(tmp_path: Path) -> None:
    db_path = tmp_path / "db" / "cuprum.sqlite"
    proc1, transport1, cli_flags1 = _spawn_cuprumd_ipc(tmp_path, db_path)
    ws1 = tmp_path / "ws_primary"
    proj_dir = tmp_path / "custom_projects"
    res_dir = tmp_path / "custom_results"
    ws2 = tmp_path / "ws_restored_device"
    job_id = str(uuid.uuid4())

    try:
        h = _run_rust_cli(cli_flags1, "health")
        assert h["status"] == "ok"
        assert h["schema_version"] >= 3

        doc = _run_rust_cli(cli_flags1, "doctor")
        assert doc["workspace"]["valid"] is True

        cfg = _run_rust_cli(
            cli_flags1,
            "config",
            "set",
            "--workspace-root",
            str(ws1),
            "--projects-root",
            str(proj_dir),
            "--results-root",
            str(res_dir),
            "--create-dirs",
        )
        assert Path(cfg["workspace_root"]) == ws1
        assert proj_dir.is_dir()
        assert res_dir.is_dir()

        proj = _run_rust_cli(cli_flags1, "projects", "create", "mosfet-design", "--tool", "devsim")
        assert proj["name"] == "mosfet-design"
        assert (proj_dir / "mosfet-design" / "inputs").is_dir()

        insp = _run_rust_cli(cli_flags1, "tools", "inspect", "devsim")
        assert insp["tool_id"] == "devsim"

        # Persist job provenance via Rust IPC
        transport1.call(
            "record_provenance",
            {
                "job_id": job_id,
                "provenance": {
                    "job_id": job_id,
                    "tool_id": "ngspice",
                    "execution_environment": "local",
                    "container_image": "localhost/cuprum-icdesign:latest",
                    "completed_at": "2026-12-13T10:00:00Z",
                    "exit_code": 0,
                    "artifacts": [],
                    "measured_consumption": {
                        "peak_ram_mb": 256,
                        "elapsed_seconds": 3.2,
                        "output_bytes": 1024,
                        "measured": True,
                    },
                    "log_path": None,
                },
            },
        )

        # Clean shutdown via Rust CLI creates verified archive and exits daemon cleanly
        sd = _run_rust_cli(cli_flags1, "shutdown")
        assert sd["clean_shutdown"] is True
        assert proc1.wait(timeout=5) == 0
        bk = sd["backup"]
        archive_path = Path(bk["archive_path"])
        assert archive_path.exists()

        # Spin up target-device daemon instance to verify restore validation and recovery
        proc2, transport2, cli_flags2 = _spawn_cuprumd_ipc(tmp_path / "device2", tmp_path / "db2" / "cuprum.sqlite")
        try:
            # Corrupt SHA-256 rejected by Rust
            with pytest.raises(IpcTransportError) as bad_sha:
                transport2.call(
                    "restore_archive",
                    {
                        "archive_path": str(archive_path),
                        "expected_sha256": "deadbeef",
                        "target_workspace_root": str(ws2),
                    },
                )
            assert bad_sha.value.code == "BACKUP_ERROR"

            # Path traversal archive rejected by Rust
            evil_archive = tmp_path / "evil.tar.gz"
            with tarfile.open(evil_archive, "w:gz") as tf:
                ti = tarfile.TarInfo(name="../escape.txt")
                payload = b"evil"
                ti.size = len(payload)
                tf.addfile(ti, io.BytesIO(payload))
            with pytest.raises(IpcTransportError) as evil_err:
                transport2.call(
                    "restore_archive",
                    {"archive_path": str(evil_archive), "target_workspace_root": str(ws2)},
                )
            assert evil_err.value.code == "BACKUP_ERROR"

            # Cross-device restore via Rust CLI succeeds
            restored = _run_rust_cli(
                cli_flags2,
                "restore",
                str(archive_path),
                "--sha256",
                bk["archive_sha256"],
                "--target-workspace",
                str(ws2),
            )
            assert restored["status"] == "restored"
            assert (ws2 / "metadata" / "events" / "session_events.json").is_file()
        finally:
            proc2.terminate()
            proc2.wait(timeout=5)
    finally:
        if proc1.poll() is None:
            proc1.terminate()
            proc1.wait(timeout=5)

    # Restart cuprumd & verify SQLite provenance survives across restarts
    proc2, transport2, _ = _spawn_cuprumd_ipc(tmp_path, db_path)
    try:
        persisted = transport2.call("get_provenance", {"job_id": job_id})
        assert persisted["tool_id"] == "ngspice"
        assert persisted["exit_code"] == 0
    finally:
        proc2.terminate()
        proc2.wait(timeout=5)


def test_pre_migration_backup_created_when_legacy_sqlite_migrated(tmp_path: Path) -> None:
    db_dir = tmp_path / "legacy_db"
    db_dir.mkdir(parents=True, exist_ok=True)
    db_path = db_dir / "cuprum.sqlite"
    state_db = db_dir / "cuprum_state.sqlite"
    with sqlite3.connect(state_db) as conn:
        conn.execute("CREATE TABLE user_legacy_notes (id INTEGER PRIMARY KEY, note TEXT)")
        conn.execute("INSERT INTO user_legacy_notes (id, note) VALUES (1, 'keep_user_data')")
        conn.commit()

    proc, transport, _ = _spawn_cuprumd_ipc(tmp_path, db_path)
    try:
        assert transport.call("health_check")["schema_version"] >= 3
    finally:
        proc.terminate()
        proc.wait(timeout=5)

    backups = list((db_dir / "backups").glob("cuprum_state.pre_migration.*.sqlite"))
    assert len(backups) >= 1, "Pre-migration backup must be generated automatically"
    with sqlite3.connect(state_db) as conn:
        row = conn.execute("SELECT note FROM user_legacy_notes WHERE id = 1").fetchone()
        assert row is not None and row[0] == "keep_user_data"


def test_rust_core_invokes_python_external_adapter_cleanly(tmp_path: Path) -> None:
    db_path = tmp_path / "ext_db" / "cuprum.sqlite"
    proc, transport, cli_flags = _spawn_cuprumd_ipc(tmp_path, db_path)
    try:
        colab_det = _run_rust_cli(cli_flags, "colab", "detect")
        assert "detected" in colab_det

        # Direct Rust -> Python adapter call validates external boundary cleanly
        with pytest.raises(IpcTransportError) as bad_op:
            transport.call(
                "adapter_external_op",
                {"service": "podman", "operation": "run_container", "idempotent": False},
            )
        assert bad_op.value.code == "SECURITY_ERROR"
    finally:
        proc.terminate()
        proc.wait(timeout=5)
