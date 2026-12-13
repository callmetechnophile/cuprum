"""Top-level CuprumClient facade routing all control operations through the Rust core."""

from __future__ import annotations

from datetime import datetime, timezone
from pathlib import Path
from typing import Any

from .authentication import CredentialStore
from .colab_adapter import ColabAdapter
from .drive_adapter import DriveAdapter, DriveBackend
from .ipc import IpcTransport, create_default_transport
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
        socket_path: str | Path | None = None,
        pipe_name: str | None = None,
        schema_path: str | Path | None = None,
        cache_dir: str | Path | None = None,
        drive_backend: DriveBackend | None = None,
        credential_store: CredentialStore | None = None,
        drive_state_path: str | Path | None = None,
        drive_config_path: str | Path | None = None,
    ) -> None:
        self.transport: IpcTransport = transport or create_default_transport(
            socket_path=socket_path,
            pipe_name=pipe_name,
        )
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
        return self.transport.call("health_check", {})

    def inspect_environment(self) -> dict[str, Any]:
        return self.transport.call("discover_environment", {})

    def sync_drive_via_rust(
        self,
        local_dir: Path,
        *,
        target_subfolder: str = "registry",
        version: str = "1.0.0",
        explicit_permission: bool = True,
    ) -> dict[str, Any]:
        """Executes bidirectional Drive sync and records audit state in the Rust core."""
        sync_res = self.drive.sync_bidirectional(
            local_dir,
            target_subfolder=target_subfolder,
            version=version,
            explicit_permission=explicit_permission,
        )
        folder_id = self.drive.folder_config.folder_id if self.drive.folder_config else None
        rust_audit = self.transport.call(
            "sync_drive",
            {
                "direction": "bidirectional",
                "folder_id": folder_id,
                "uploaded_count": len(sync_res.get("uploaded", [])),
                "downloaded_count": len(sync_res.get("downloaded", [])),
                "conflict_count": len(sync_res.get("conflicts", [])),
            },
        )
        return {"sync": sync_res, "rust_audit": rust_audit}

    def execute_confirmed_colab_job(
        self,
        job_id: str,
        *,
        tool_id: str,
        colab_executor: Any,
    ) -> dict[str, Any]:
        """Executes a Colab workload ONLY after Rust confirmation and records provenance in Rust."""
        status = self.jobs.get_status(job_id)
        if status.get("state") != "queued":
            raise PermissionError(
                f"Job `{job_id}` is in state `{status.get('state')}`; Rust policy requires confirmed 'queued' state."
            )
        self.jobs.start_job(job_id)
        try:
            exec_outcome = colab_executor()
            exit_code = int(exec_outcome.get("exit_code", 0))
            self.jobs.complete_job(job_id, exit_code=exit_code)
            provenance = {
                "job_id": job_id,
                "tool_id": tool_id,
                "execution_environment": status.get("environment", "colab_cpu"),
                "container_image": None,
                "completed_at": datetime.now(timezone.utc).isoformat(),
                "exit_code": exit_code,
                "artifacts": exec_outcome.get("artifacts", []),
                "measured_consumption": exec_outcome.get(
                    "measured_consumption",
                    {"peak_ram_mb": None, "elapsed_seconds": None, "output_bytes": None, "measured": False},
                ),
                "log_path": exec_outcome.get("log_path"),
            }
            self.jobs.record_provenance(job_id, provenance)
            return {"status": "completed", "provenance": provenance}
        except Exception:
            self.jobs.complete_job(job_id, exit_code=1)
            raise
