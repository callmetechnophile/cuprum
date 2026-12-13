"""Top-level CuprumClient facade communicating with the Rust core via IPC."""

from __future__ import annotations

from pathlib import Path
from typing import Any

from .authentication import CredentialStore
from .colab_adapter import ColabAdapter
from .drive_adapter import DriveAdapter, DriveBackend
from .ipc import DEFAULT_SOCKET_PATH, IpcTransport, UnixSocketTransport
from .job_client import JobClient
from .registry_client import RegistryClient
from .router_client import ComputeRouterClient
from .storage_client import StorageClient


class CuprumClient:
    """Unified Python client for Cuprum registry, storage, jobs, Drive, and Colab."""

    def __init__(
        self,
        *,
        transport: IpcTransport | None = None,
        socket_path: str | Path = DEFAULT_SOCKET_PATH,
        schema_path: str | Path | None = None,
        cache_dir: str | Path | None = None,
        drive_backend: DriveBackend | None = None,
        credential_store: CredentialStore | None = None,
        drive_state_path: str | Path | None = None,
        drive_config_path: str | Path | None = None,
    ) -> None:
        self.transport: IpcTransport = transport or UnixSocketTransport(socket_path=socket_path)
        self.registry = RegistryClient(
            self.transport,
            schema_path=Path(schema_path) if schema_path else None,
            cache_dir=Path(cache_dir) if cache_dir else None,
        )
        self.storage = StorageClient(self.transport)
        self.jobs = JobClient(self.transport)
        self.router = ComputeRouterClient(self.jobs)
        self.drive = DriveAdapter(
            backend=drive_backend,
            credential_store=credential_store,
            state_path=Path(drive_state_path) if drive_state_path else None,
            config_path=Path(drive_config_path) if drive_config_path else None,
        )
        self.colab = ColabAdapter()

    def health(self) -> dict[str, Any]:
        return self.transport.call("health", {})

    def inspect_environment(self) -> dict[str, Any]:
        return self.transport.call("inspect_environment", {})
