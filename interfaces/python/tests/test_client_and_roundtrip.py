"""Tests for CuprumClient, IPC serialization, registry round-trips, jobs, and CLI."""

from __future__ import annotations

import json
import socket
import threading
from pathlib import Path
from typing import Any

import pytest

from cli.main import main as cli_main
from cuprum_api import (
    PROTOCOL_VERSION,
    CuprumClient,
    CuprumSerializationError,
    IpcRequest,
    IpcResponse,
    IpcTransportError,
    UnixSocketTransport,
)

ROOT_DIR = Path(__file__).resolve().parents[3]
SCHEMA_PATH = ROOT_DIR / "registry" / "schema" / "tool-registry.schema.json"
MANIFEST_PATH = ROOT_DIR / "registry" / "data" / "electronics-tools.json"


class MockRustTransport:
    """Simulates the Rust IPC server contract for unit tests."""

    def __init__(self) -> None:
        self.calls: list[tuple[str, dict[str, Any]]] = []
        self.registry = json.loads(MANIFEST_PATH.read_text(encoding="utf-8"))
        self.jobs: dict[str, dict[str, Any]] = {}

    def call(self, operation: str, payload: dict[str, Any] | None = None) -> Any:
        payload = payload or {}
        self.calls.append((operation, payload))
        if operation in {"health", "health_check"}:
            return {"status": "ok", "protocol_version": PROTOCOL_VERSION, "tools_loaded": 138}
        if operation == "load_registry":
            return self.registry
        if operation == "get_category":
            for cat in self.registry["categories"]:
                if cat["category_id"] == payload["category_id"]:
                    return cat
            raise IpcTransportError("REGISTRY_ERROR", "Category not found")
        if operation == "get_tool":
            for cat in self.registry["categories"]:
                for tool in cat["tools"]:
                    if tool["tool_id"] == payload["tool_id"]:
                        return tool
            raise IpcTransportError("REGISTRY_ERROR", "Tool not found")
        if operation in {"storage_status", "get_storage_status"}:
            return {"used_cache_bytes": 0, "budget_bytes": 50 * 1024**3, "staging_allowed": True}
        if operation == "analyze_workload":
            job_id = "11111111-1111-4111-8111-111111111111"
            self.jobs[job_id] = {"job_id": job_id, "state": "pending_confirmation"}
            return {
                "footprint": {"job_id": job_id, "tool_id": payload["tool_id"]},
                "routing": {
                    "job_id": job_id,
                    "prompt": "Where do you want to run this simulation?",
                    "recommended_environment": "local",
                    "recommendation_reason": "Local execution compatible.",
                    "options": [
                        {"environment": "local", "compatible": True, "reason": "Local execution compatible."}
                    ],
                    "user_confirmation_required": True,
                    "execution_started": False,
                },
            }
        if operation == "confirm_execution":
            job_id = payload["job_id"]
            if not payload.get("confirmed_by_user"):
                raise IpcTransportError("POLICY_REJECTED", "Confirmation required")
            self.jobs[job_id] = {
                "job_id": job_id,
                "state": "queued",
                "environment": payload["selected_environment"],
            }
            return self.jobs[job_id]
        if operation in {"job_status", "get_job_status"}:
            return self.jobs[payload["job_id"]]
        if operation == "start_job":
            job_id = payload["job_id"]
            self.jobs[job_id]["state"] = "running"
            return self.jobs[job_id]
        if operation == "complete_job":
            job_id = payload["job_id"]
            self.jobs[job_id]["state"] = "completed"
            return self.jobs[job_id]
        if operation == "sync_drive":
            return {"direction": payload.get("direction", "bidirectional"), "recorded": True}
        if operation == "cancel_job":
            job_id = payload["job_id"]
            self.jobs[job_id]["state"] = "cancelled"
            return self.jobs[job_id]
        raise IpcTransportError("UNKNOWN_OPERATION", operation)


def test_registry_load_cache_and_json_round_trip(tmp_path: Path) -> None:
    transport = MockRustTransport()
    client = CuprumClient(
        transport=transport,
        schema_path=SCHEMA_PATH,
        cache_dir=tmp_path / "cache",
    )

    reg = client.registry.load()
    assert len(reg["categories"]) == 11
    assert (tmp_path / "cache" / "electronics-tools.cache.json").exists()

    # Opening category after load uses local cache without extra IPC call
    calls_before = len(transport.calls)
    tcad = client.registry.get_category("semiconductor_tcad")
    assert len(tcad["tools"]) == 17
    assert len(transport.calls) == calls_before

    exported = client.registry.export_json(tmp_path / "exported.json")
    reimported = client.registry.import_json(exported)
    assert reimported == reg


def test_job_confirmation_cancellation_and_result_retrieval(tmp_path: Path) -> None:
    transport = MockRustTransport()
    client = CuprumClient(transport=transport, schema_path=SCHEMA_PATH)

    outcome = client.jobs.analyze_workload("devsim", input_file_size_mb=12.0)
    job_id = outcome["routing"]["job_id"]
    assert outcome["routing"]["user_confirmation_required"] is True

    with pytest.raises(IpcTransportError):
        client.jobs.confirm_execution(job_id, "local", confirmed_by_user=False)

    queued = client.jobs.confirm_execution(job_id, "local", confirmed_by_user=True)
    assert queued["state"] == "queued"

    cancelled = client.jobs.cancel(job_id)
    assert cancelled["state"] == "cancelled"

    src = tmp_path / "job_outputs"
    src.mkdir()
    (src / "iv_curve.csv").write_text("v,i\n0.1,0.001\n", encoding="utf-8")
    copied = client.jobs.download_results(src, tmp_path / "downloaded")
    assert len(copied) == 1
    assert copied[0].read_text(encoding="utf-8").startswith("v,i")


def test_ipc_request_response_protocol_validation() -> None:
    req = IpcRequest(operation="health", payload={})
    line = req.to_json_line()
    parsed = json.loads(line)
    assert parsed["protocol_version"] == PROTOCOL_VERSION

    with pytest.raises(CuprumSerializationError):
        IpcResponse.from_json_line(json.dumps({"protocol_version": "9.9", "request_id": "1", "status": "ok"}))


def test_unix_socket_transport_if_supported(tmp_path: Path) -> None:
    if not hasattr(socket, "AF_UNIX"):
        pytest.skip("AF_UNIX not supported on this Python build")

    sock_file = tmp_path / "cuprum.sock"
    server = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    try:
        server.bind(str(sock_file))
    except OSError:
        server.close()
        pytest.skip("AF_UNIX bind unavailable in this Windows environment")
    server.listen(1)

    def serve_once() -> None:
        conn, _ = server.accept()
        with conn:
            raw = conn.recv(65536).decode("utf-8").strip()
            req = json.loads(raw)
            resp = json.dumps(
                {
                    "protocol_version": PROTOCOL_VERSION,
                    "request_id": req["request_id"],
                    "status": "success",
                    "data": {"status": "ok"},
                }
            )
            conn.sendall((resp + "\n").encode("utf-8"))

    t = threading.Thread(target=serve_once, daemon=True)
    t.start()
    try:
        transport = UnixSocketTransport(socket_path=sock_file, timeout_seconds=2.0)
        assert transport.call("health") == {"status": "ok"}
    finally:
        t.join(timeout=2.0)
        server.close()


def test_cli_smoke(capsys: pytest.CaptureFixture[str]) -> None:
    client = CuprumClient(transport=MockRustTransport(), schema_path=SCHEMA_PATH)
    assert cli_main(["health"], client=client) == 0
    captured = capsys.readouterr()
    assert '"tools_loaded": 138' in captured.out
