"""Architecture Audit & Redesign integration tests across Windows Named Pipe and Debian UDS."""

from __future__ import annotations

import io
import os
import sqlite3
import subprocess
import sys
import tarfile
import uuid
from pathlib import Path

import pytest

ROOT_DIR = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT_DIR))
sys.path.insert(0, str(ROOT_DIR / "interfaces" / "python"))
sys.path.insert(0, str(ROOT_DIR / "adapters" / "google-drive"))

from cli.main import main as cli_main  # noqa: E402
from cuprum_api import (  # noqa: E402
    CuprumClient,
    DriveAccessDeniedError,
    FileCredentialStore,
    OAuthTokenBundle,
    PickerSelectionGrant,
    authorize_folder_via_picker,
)
from cuprum_api.ipc import IpcTransportError  # noqa: E402
from google_drive_v3 import StatefulMockDriveBackend  # noqa: E402


def _locate_cuprumd() -> Path:
    if os.name == "nt":
        candidates = [
            ROOT_DIR / "core" / "rust" / "target" / "debug" / "cuprumd.exe",
            ROOT_DIR / "core" / "rust" / "target" / "release" / "cuprumd.exe",
        ]
    else:
        candidates = [
            Path("/mnt/d/Electronics/cache/rust-target-linux/release/cuprumd"),
            Path("/mnt/d/Electronics/cache/rust-target-linux/debug/cuprumd"),
            Path("/usr/local/bin/cuprumd"),
            ROOT_DIR / "core" / "rust" / "target" / "debug" / "cuprumd",
        ]
    for cand in candidates:
        if cand.exists():
            return cand
    pytest.fail(f"Missing compiled cuprumd binary; checked: {[str(c) for c in candidates]}")


def _spawn_cuprumd_ipc(tmp_path: Path, db_path: Path) -> tuple[subprocess.Popen[str], dict[str, Path | str]]:
    cuprumd_bin = _locate_cuprumd()
    env = os.environ.copy()
    env["CUPRUM_REGISTRY_PATH"] = str(ROOT_DIR / "registry" / "data" / "electronics-tools.json")
    env["CUPRUM_SQLITE_PATH"] = str(db_path)
    transport_kwargs: dict[str, Path | str] = {}
    if os.name == "nt":
        pipe_name = rf"\\.\pipe\cuprum-redesign-{uuid.uuid4().hex}"
        env["CUPRUM_WINDOWS_PIPE"] = pipe_name
        transport_kwargs["pipe_name"] = pipe_name
    else:
        sock_path = tmp_path / f"cuprum_{uuid.uuid4().hex[:8]}.sock"
        env["CUPRUM_SOCKET_PATH"] = str(sock_path)
        transport_kwargs["socket_path"] = sock_path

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
    return proc, transport_kwargs


def test_duplicate_tool_profiles_yaml_removed_and_json_canonical() -> None:
    yaml_path = ROOT_DIR / "workloads" / "profiles" / "tool_profiles.yaml"
    json_path = ROOT_DIR / "workloads" / "profiles" / "tool_profiles.json"
    assert not yaml_path.exists(), "Duplicate tool_profiles.yaml must stay removed"
    assert json_path.exists(), "Canonical tool_profiles.json must exist"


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

    from cuprum_api.drive_adapter import DriveAdapter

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


def test_real_cuprumd_config_session_provenance_backup_and_restore(tmp_path: Path) -> None:
    db_path = tmp_path / "db" / "cuprum.sqlite"
    proc1, t_kwargs = _spawn_cuprumd_ipc(tmp_path, db_path)
    ws1 = tmp_path / "ws_primary"
    proj_dir = tmp_path / "custom_projects"
    res_dir = tmp_path / "custom_results"
    ws2 = tmp_path / "ws_restored_device"
    job_id = str(uuid.uuid4())

    try:
        client = CuprumClient(**t_kwargs)
        h = client.health()
        assert h["status"] == "ok"
        assert h["schema_version"] >= 2
        assert h["session_id"]

        # Configure user-owned independent workspace/project/result roots
        cfg = client.config_set(
            workspace_root=str(ws1),
            projects_root=str(proj_dir),
            results_root=str(res_dir),
            create_dirs=True,
        )
        assert Path(cfg["workspace_root"]) == ws1
        assert proj_dir.is_dir()
        assert res_dir.is_dir()
        assert client.config_get()["projects_root"] == str(proj_dir)

        insp = client.tool_inspect_local("devsim")
        assert insp["tool_id"] == "devsim"

        # Persist job provenance through IPC
        client.jobs.record_provenance(
            job_id,
            {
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
        )
        sess = client.session_status()
        assert not sess["clean_shutdown"]

        # Clean shutdown flushes metadata & generates verified tar.gz backup
        sd = client.system_shutdown(create_backup=True)
        assert sd["clean_shutdown"] is True
        bk = sd["backup"]
        archive_path = Path(bk["archive_path"])
        assert archive_path.exists()

        # Corrupt checksum must be rejected
        with pytest.raises(IpcTransportError) as bad_sha:
            client.restore_archive(archive_path, expected_sha256="deadbeef", target_workspace_root=ws2)
        assert bad_sha.value.code == "BACKUP_ERROR"

        # Craft path traversal archive and verify rejection
        evil_archive = tmp_path / "evil.tar.gz"
        with tarfile.open(evil_archive, "w:gz") as tf:
            ti = tarfile.TarInfo(name="../escape.txt")
            payload = b"evil"
            ti.size = len(payload)
            tf.addfile(ti, io.BytesIO(payload))
        with pytest.raises(IpcTransportError) as evil_err:
            client.restore_archive(evil_archive, target_workspace_root=ws2)
        assert evil_err.value.code == "BACKUP_ERROR"

        # Valid cross-device restore succeeds into ws2
        restored = client.restore_archive(
            archive_path,
            expected_sha256=bk["archive_sha256"],
            target_workspace_root=ws2,
        )
        assert restored["status"] == "restored"
        assert (ws2 / "metadata" / "events" / "session_events.json").is_file()
    finally:
        proc1.terminate()
        proc1.wait(timeout=5)

    # Restart daemon and confirm SQLite provenance survives process restart
    proc2, t_kwargs2 = _spawn_cuprumd_ipc(tmp_path, db_path)
    try:
        client2 = CuprumClient(**t_kwargs2)
        persisted = client2.get_provenance(job_id)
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

    proc, t_kwargs = _spawn_cuprumd_ipc(tmp_path, db_path)
    try:
        client = CuprumClient(**t_kwargs)
        assert client.health()["schema_version"] >= 2
    finally:
        proc.terminate()
        proc.wait(timeout=5)

    backups = list((db_dir / "backups").glob("cuprum_state.pre_migration.*.sqlite"))
    assert len(backups) >= 1, "Pre-migration backup must be generated automatically"
    with sqlite3.connect(state_db) as conn:
        row = conn.execute("SELECT note FROM user_legacy_notes WHERE id = 1").fetchone()
        assert row is not None and row[0] == "keep_user_data"


def test_cli_routes_drive_sync_and_config_backup_through_rust_ipc(tmp_path: Path, capsys: pytest.CaptureFixture[str]) -> None:
    db_path = tmp_path / "cli_db" / "cuprum.sqlite"
    proc, t_kwargs = _spawn_cuprumd_ipc(tmp_path, db_path)
    try:
        backend = StatefulMockDriveBackend()
        folder_id = "1CliDriveFolder12345"
        backend.add_folder(folder_id, "Cuprum CLI Sync")
        token = authorize_folder_via_picker(
            OAuthTokenBundle(access_token="tok-cli", account_email="cli@example.com"),
            PickerSelectionGrant(folder_id=folder_id, granted_by_picker=True),
        )
        cred_store = FileCredentialStore(tmp_path / "creds")
        cred_store.save_token("default", token)
        client = CuprumClient(
            **t_kwargs,
            drive_backend=backend,
            credential_store=cred_store,
            drive_state_path=tmp_path / "drive_sync.json",
            drive_config_path=tmp_path / "drive_cfg.yaml",
        )
        assert cli_main(["config", "set", "--workspace-root", str(tmp_path / "cli_ws"), "--create-dirs"], client=client) == 0
        capsys.readouterr()

        assert cli_main(["session", "status"], client=client) == 0
        sess_out = capsys.readouterr().out
        assert "session_id" in sess_out

        # Connect & sync single file via CLI and verify Rust Drive audit log received it
        client.google_auth_complete(token)
        client.google_connect_folder(f"https://drive.google.com/drive/folders/{folder_id}", config_path=tmp_path / "drive_cfg.yaml")
        sample = tmp_path / "config.yaml"
        sample.write_text("cuprum: true\n", encoding="utf-8")

        assert cli_main(["drive", "sync", str(sample), "--subfolder", "configs"], client=client) == 0
        capsys.readouterr()

        hist = client.google_sync_history()
        assert len(hist["history"]) >= 1
        assert hist["history"][0]["uploaded_count"] >= 1
    finally:
        proc.terminate()
        proc.wait(timeout=5)
