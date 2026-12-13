"""Tests for External Adapter JSON protocol, boundary enforcement, and Rust IPC serialization."""

from __future__ import annotations

import json
import socket
import subprocess
import sys
import threading
from pathlib import Path
from typing import Any

import pytest

ROOT_DIR = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT_DIR))
sys.path.insert(0, str(ROOT_DIR / "adapters"))

from cuprum_api import (  # noqa: E402
    PROTOCOL_VERSION,
    CuprumSerializationError,
    IpcRequest,
    IpcResponse,
    UnixSocketTransport,
)
from external_adapter import handle_adapter_request  # noqa: E402


def test_ipc_request_response_protocol_validation() -> None:
    req = IpcRequest(operation="health_check", payload={})
    wire = req.to_json_line()
    parsed = json.loads(wire)
    assert parsed["protocol_version"] == PROTOCOL_VERSION

    with pytest.raises(CuprumSerializationError):
        IpcResponse.from_json_line('{"protocol_version":"2.0","request_id":"1","status":"ok"}')


def test_external_adapter_strict_boundary_and_secret_redaction() -> None:
    # Disallowed local system operations MUST be rejected cleanly by Python external adapter
    for bad_svc, bad_op in [
        ("podman", "run_container"),
        ("debian", "apt_install"),
        ("registry", "load_tools"),
        ("local_cli", "execute"),
    ]:
        resp = handle_adapter_request(
            {
                "protocol_version": PROTOCOL_VERSION,
                "request_id": "req-bad",
                "service": bad_svc,
                "operation": bad_op,
                "idempotent": False,
                "payload": {},
            }
        )
        assert resp["status"] == "error"
        assert resp["error"]["code"] == "OPERATION_OUTSIDE_ADAPTER_BOUNDARY"

    # Version mismatch rejected
    bad_ver = handle_adapter_request(
        {
            "protocol_version": "9.9",
            "request_id": "req-ver",
            "service": "google_colab",
            "operation": "discover_capabilities",
            "idempotent": True,
            "payload": {},
        }
    )
    assert bad_ver["status"] == "error"
    assert bad_ver["error"]["code"] == "PROTOCOL_VERSION_MISMATCH"

    # Permitted Colab capability check succeeds over stdin->stdout JSON boundary
    proc = subprocess.run(
        [sys.executable, str(ROOT_DIR / "adapters" / "external_adapter.py")],
        input=json.dumps(
            {
                "protocol_version": PROTOCOL_VERSION,
                "request_id": "req-colab-cap",
                "service": "google_colab",
                "operation": "discover_capabilities",
                "idempotent": True,
                "payload": {},
            }
        )
        + "\n",
        capture_output=True,
        text=True,
        check=False,
    )
    out = json.loads(proc.stdout.strip())
    assert out["request_id"] == "req-colab-cap"
    assert out["status"] == "success"
    assert "cli_available" in out["data"]


def test_unix_socket_transport_if_supported(tmp_path: Path) -> None:
    if not hasattr(socket, "AF_UNIX"):
        pytest.skip("AF_UNIX unavailable on this platform")

    sock_path = tmp_path / "cuprum_test.sock"
    server_sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    server_sock.bind(str(sock_path))
    server_sock.listen(1)

    def serve_once() -> None:
        conn, _ = server_sock.accept()
        with conn:
            line = conn.recv(4096).decode("utf-8").strip()
            req = json.loads(line)
            resp = {
                "protocol_version": PROTOCOL_VERSION,
                "request_id": req["request_id"],
                "status": "success",
                "data": {"status": "ok"},
            }
            conn.sendall((json.dumps(resp) + "\n").encode("utf-8"))

    t = threading.Thread(target=serve_once, daemon=True)
    t.start()
    try:
        transport = UnixSocketTransport(sock_path)
        assert transport.call("health_check")["status"] == "ok"
    finally:
        server_sock.close()
