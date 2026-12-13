"""Unix Domain Socket IPC client communicating strictly with the Rust core."""

from __future__ import annotations

import socket
from pathlib import Path
from typing import Any, Protocol

from .serialization import IpcRequest, IpcResponse

DEFAULT_SOCKET_PATH = "/run/cuprum/cuprum.sock"


class IpcTransportError(RuntimeError):
    """Raised when communication with the Rust core fails or returns an error."""

    def __init__(self, code: str, message: str) -> None:
        self.code = code
        super().__init__(f"[{code}] {message}")


class IpcTransport(Protocol):
    def call(self, operation: str, payload: dict[str, Any] | None = None) -> Any: ...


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
        resp = IpcResponse.from_json_line(raw)
        if resp.request_id != req.request_id:
            raise IpcTransportError(
                "REQUEST_ID_MISMATCH",
                f"Expected request_id {req.request_id}, received {resp.request_id}",
            )
        if resp.status != "success":
            err = resp.error or {}
            raise IpcTransportError(
                err.get("code", "UNKNOWN_ERROR"),
                err.get("message", "Rust core returned an error"),
            )
        return resp.data
