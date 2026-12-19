"""Linux Unix Domain Socket IPC client (`/run/cuprum/cuprum.sock`)."""

from __future__ import annotations

import json
import os
import socket
from pathlib import Path
from typing import Any, Iterator, Protocol

from .serialization import IpcRequest, IpcResponse

DEFAULT_SOCKET_PATH = "/run/cuprum/cuprum.sock"


class IpcTransportError(RuntimeError):
    """Raised when communication with the Rust core fails or returns an error."""

    def __init__(self, code: str, message: str) -> None:
        self.code = code
        super().__init__(f"[{code}] {message}")


class IpcTransport(Protocol):
    def call(self, operation: str, payload: dict[str, Any] | None = None) -> Any: ...


def _parse_single_response(req_id: str, raw_line: str) -> Any:
    resp = IpcResponse.from_json_line(raw_line)
    if resp.request_id != req_id:
        raise IpcTransportError(
            "REQUEST_ID_MISMATCH",
            f"Expected request_id {req_id}, received {resp.request_id}",
        )
    if resp.status != "success":
        err = resp.error or {}
        raise IpcTransportError(
            err.get("code", "UNKNOWN_ERROR"),
            err.get("message", "Rust core returned an error"),
        )
    return resp.data


class UnixSocketTransport:
    """Connects to `/run/cuprum/cuprum.sock` and sends newline-delimited JSON requests."""

    def __init__(
        self,
        socket_path: str | Path = DEFAULT_SOCKET_PATH,
        timeout_seconds: float = 15.0,
    ) -> None:
        self.socket_path = str(socket_path)
        self.timeout_seconds = timeout_seconds

    def call(self, operation: str, payload: dict[str, Any] | None = None) -> Any:
        if not hasattr(socket, "AF_UNIX"):
            raise IpcTransportError(
                "UDS_UNSUPPORTED",
                "AF_UNIX sockets are unavailable in this Python runtime; run inside Debian WSL2.",
            )

        req = IpcRequest(operation=operation, payload=payload or {})
        wire = (req.to_json_line() + "\n").encode("utf-8")

        try:
            with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as sock:
                sock.settimeout(self.timeout_seconds)
                sock.connect(self.socket_path)
                sock.sendall(wire)
                chunks: list[bytes] = []
                while True:
                    chunk = sock.recv(65536)
                    if not chunk:
                        break
                    chunks.append(chunk)
                    if b"\n" in chunk:
                        break
        except OSError as exc:
            raise IpcTransportError(
                "IPC_CONNECTION_FAILED",
                f"Failed communicating with Rust core at {self.socket_path}: {exc}",
            ) from exc

        raw = b"".join(chunks).decode("utf-8").splitlines()[0]
        return _parse_single_response(req.request_id, raw)

    def call_stream(self, operation: str, payload: dict[str, Any] | None = None) -> Iterator[dict[str, Any]]:
        if not hasattr(socket, "AF_UNIX"):
            raise IpcTransportError("UDS_UNSUPPORTED", "AF_UNIX unavailable.")
        req = IpcRequest(operation=operation, payload=payload or {})
        wire_obj = json.loads(req.to_json_line())
        wire_obj["stream"] = True
        wire = (json.dumps(wire_obj, separators=(",", ":")) + "\n").encode("utf-8")

        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as sock:
            sock.settimeout(self.timeout_seconds)
            sock.connect(self.socket_path)
            sock.sendall(wire)
            buf = ""
            while True:
                chunk = sock.recv(65536)
                if not chunk:
                    break
                buf += chunk.decode("utf-8")
                while "\n" in buf:
                    line, buf = buf.split("\n", 1)
                    if not line.strip():
                        continue
                    event = json.loads(line)
                    yield event
                    if event.get("type") in {"complete", "error"}:
                        return


def create_default_transport(
    *,
    socket_path: str | Path | None = None,
    timeout_seconds: float = 15.0,
) -> IpcTransport:
    return UnixSocketTransport(
        socket_path=socket_path or os.environ.get("CUPRUM_SOCKET_PATH", DEFAULT_SOCKET_PATH),
        timeout_seconds=timeout_seconds,
    )
