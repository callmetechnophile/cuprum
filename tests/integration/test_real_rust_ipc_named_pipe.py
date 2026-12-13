"""Real Rust daemon (cuprumd.exe) integration tests over Windows Named Pipe + SQLite persistence."""

from __future__ import annotations

import os
import subprocess
import sys
import uuid
from pathlib import Path

import pytest

ROOT_DIR = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT_DIR))
sys.path.insert(0, str(ROOT_DIR / "interfaces" / "python"))

from cuprum_api import CuprumClient, FileCredentialStore, OAuthTokenBundle, PickerSelectionGrant, authorize_folder_via_picker  # noqa: E402
from cuprum_api.ipc import IpcTransportError, WindowsNamedPipeTransport  # noqa: E402
from interfaces.python.tests.test_drive_bidirectional_and_oauth import StatefulMockDriveBackend  # noqa: E402
from workloads.analyzers.footprint_analyzer import WorkloadInputs, analyze_simulation_footprint  # noqa: E402

CUPRUMD_BIN = ROOT_DIR / "core" / "rust" / "target" / "debug" / ("cuprumd.exe" if os.name == "nt" else "cuprumd")


def _spawn_cuprumd(pipe_name: str, db_path: Path) -> subprocess.Popen[str]:
    env = os.environ.copy()
    env["CUPRUM_REGISTRY_PATH"] = str(ROOT_DIR / "registry" / "data" / "electronics-tools.json")
    env["CUPRUM_SQLITE_PATH"] = str(db_path)
    env["CUPRUM_WINDOWS_PIPE"] = pipe_name
    proc = subprocess.Popen(
        [str(CUPRUMD_BIN)],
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
    return proc


@pytest.mark.skipif(os.name != "nt", reason="Windows Named Pipe test runs on Windows host")
def test_real_cuprumd_named_pipe_rpc_streaming_and_persistence(tmp_path: Path) -> None:
    if not CUPRUMD_BIN.exists():
        pytest.fail(f"Missing compiled cuprumd binary at {CUPRUMD_BIN}")

    db_path = tmp_path / "cuprum_jobs.db"
    pipe_1 = rf"\\.\pipe\cuprum-test-{uuid.uuid4().hex}"
    proc1 = _spawn_cuprumd(pipe_1, db_path)
    try:
        folder_id = "1LivePipeFolder12345"
        drive_backend = StatefulMockDriveBackend()
        drive_backend.add_folder(folder_id, "Cuprum Pipe Sync")
        token = authorize_folder_via_picker(
            OAuthTokenBundle(access_token="tok-pipe"),
            PickerSelectionGrant(folder_id=folder_id, granted_by_picker=True),
        )
        cred_store = FileCredentialStore(tmp_path / "creds")
        cred_store.save_token("default", token)
        client = CuprumClient(
            pipe_name=pipe_1,
            drive_backend=drive_backend,
            credential_store=cred_store,
            drive_state_path=tmp_path / "drive_sync.json",
            drive_config_path=tmp_path / "drive_config.yaml",
        )

        # 1. Health & real filesystem disk discovery
        health = client.health()
        assert health["status"] == "ok"
        assert health["protocol_version"] == "1.0"

        env_info = client.inspect_environment()
        assert env_info["available_disk_mb"] is not None
        assert env_info["available_disk_mb"] > 0
        assert env_info["workspace_disk"]["available_bytes"] > 0

        # 2. Registry & 8-bucket storage accounting
        tcad_cat = client.transport.call("query_registry", {"category_id": "semiconductor_tcad"})
        assert len(tcad_cat["tools"]) >= 15

        storage = client.storage.status()
        assert storage["budget_bytes"] == 50 * 1024 * 1024 * 1024
        assert storage["headroom_bytes"] == 2 * 1024 * 1024 * 1024
        assert len(storage["buckets"]) == 7
        client.storage.reserve_staging(2 * 1024 * 1024)
        released = client.transport.call("release_staging", {"bytes": 2 * 1024 * 1024})
        assert released["used_cache_bytes"] >= 0

        # 3. Analyze workload and assert Rust <-> Python golden parity
        outcome = client.jobs.analyze_workload(
            "devsim",
            project_size_mb=100.0,
            mesh_elements=2_000_000,
            parallel_workers=4,
        )
        rust_fp = outcome["footprint"]
        py_fp = analyze_simulation_footprint(
            WorkloadInputs(
                tool_id="devsim",
                project_size_mb=100.0,
                mesh_elements=2_000_000,
                parallel_workers=4,
            )
        )
        assert rust_fp["runtime_ram_mb"]["value"] == py_fp.runtime_ram_mb.value == 4800
        assert rust_fp["temporary_storage_mb"]["value"] == py_fp.temporary_storage_mb.value == 150.0
        assert rust_fp["output_size_mb"]["value"] == py_fp.output_size_mb.value == 50.0

        job_id = outcome["routing"]["job_id"]
        assert outcome["routing"]["user_confirmation_required"] is True
        assert outcome["routing"]["execution_started"] is False

        # 4. Execution policy rejects start before confirmation
        with pytest.raises(IpcTransportError) as unconfirmed_exc:
            client.jobs.start_job(job_id)
        assert "CONFIRMATION" in unconfirmed_exc.value.code.upper() or "CONFIRM" in str(unconfirmed_exc.value).upper()

        # Confirm local execution and stream progress via NDJSON
        confirmed = client.jobs.confirm_execution(job_id, "local", confirmed_by_user=True)
        assert confirmed["state"] == "queued"

        pipe_transport = client.transport
        assert isinstance(pipe_transport, WindowsNamedPipeTransport)
        events = list(pipe_transport.call_stream("start_job", {"job_id": job_id}))
        assert [e["sequence"] for e in events] == [1, 2, 3, 4, 5]
        assert events[0]["type"] == "response"
        assert [e["stage"] for e in events if e["type"] == "progress"] == ["preparing", "running", "collecting"]
        assert events[-1]["type"] == "complete"
        assert events[-1]["data"]["state"] == "running"

        # 5. Complete job & record provenance
        completed = client.jobs.complete_job(job_id, exit_code=0)
        assert completed["state"] == "completed"
        prov_res = client.jobs.record_provenance(
            job_id,
            {
                "job_id": job_id,
                "tool_id": "devsim",
                "execution_environment": "local",
                "container_image": "cuprum-tcad:latest",
                "completed_at": "2026-12-13T05:30:00Z",
                "exit_code": 0,
                "artifacts": [],
                "measured_consumption": {
                    "peak_ram_mb": 4200,
                    "elapsed_seconds": 12.5,
                    "output_bytes": 1024,
                    "measured": True,
                },
                "log_path": None,
            },
        )
        assert prov_res["recorded"] is True

        # 6. Rust-coordinated Drive bidirectional sync
        client.drive.connect_folder(f"https://drive.google.com/drive/folders/{folder_id}")
        local_reg = tmp_path / "sync_reg"
        local_reg.mkdir()
        (local_reg / "electronics-tools.json").write_text('{"tools": []}', encoding="utf-8")
        sync_out = client.sync_drive_via_rust(local_reg)
        assert len(sync_out["sync"]["uploaded"]) == 1
        assert sync_out["rust_audit"]["uploaded_count"] == 1
    finally:
        proc1.terminate()
        proc1.wait(timeout=5)

    # 7. Restart cuprumd against the SAME SQLite database and verify persistent job history
    pipe_2 = rf"\\.\pipe\cuprum-test-{uuid.uuid4().hex}"
    proc2 = _spawn_cuprumd(pipe_2, db_path)
    try:
        client2 = CuprumClient(pipe_name=pipe_2)
        persisted = client2.jobs.get_status(job_id)
        assert persisted["job_id"] == job_id
        assert persisted["state"] == "completed"
        assert persisted["environment"] == "local"
    finally:
        proc2.terminate()
        proc2.wait(timeout=5)
