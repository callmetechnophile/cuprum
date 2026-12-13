"""Storage budget client querying the Rust 50 GB logical budget manager."""

from __future__ import annotations

from typing import Any

from .ipc import IpcTransport


class StorageClient:
    """Queries logical cache/staging usage and thresholds via Rust IPC."""

    def __init__(self, transport: IpcTransport) -> None:
        self._transport = transport

    def status(self) -> dict[str, Any]:
        return self._transport.call("storage_status", {})
