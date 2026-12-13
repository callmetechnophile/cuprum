"""Top-level CuprumClient facade routing all control operations through the Rust core."""

from __future__ import annotations

from datetime import datetime, timezone
import os
from pathlib import Path
from typing import Any

from .authentication import (
    DRIVE_FILE_SCOPE,
    AuthenticationError,
    CredentialStore,
    LoopbackOAuthFlow,
    OAuth2ClientConfig,
    OAuthTokenBundle,
    PickerSelectionGrant,
    authorize_folder_via_picker,
)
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

    def _drive_env(self, environment: str | None = None) -> str:
        return (environment or os.environ.get("CUPRUM_ENV") or "prod").strip().lower()

    def google_auth_start(
        self,
        *,
        environment: str | None = None,
        scopes: tuple[str, ...] = (DRIVE_FILE_SCOPE,),
        client_id_configured: bool = True,
    ) -> dict[str, Any]:
        return self.transport.call(
            "google_auth_start",
            {
                "environment": self._drive_env(environment),
                "scopes": list(scopes),
                "client_id_configured": client_id_configured,
            },
        )

    def google_auth_complete(
        self,
        bundle: OAuthTokenBundle,
        *,
        session_id: str | None = None,
        environment: str | None = None,
    ) -> dict[str, Any]:
        env_name = self._drive_env(environment or bundle.environment)
        profile = self.drive._profile
        if not bundle.account_email and self.drive._backend is not None and hasattr(self.drive._backend, "get_authenticated_user"):
            info = self.drive._backend.get_authenticated_user(bundle)  # type: ignore[attr-defined]
            bundle = OAuthTokenBundle(
                access_token=bundle.access_token,
                refresh_token=bundle.refresh_token,
                token_uri=bundle.token_uri,
                scopes=bundle.scopes,
                expires_at_epoch=bundle.expires_at_epoch,
                picker_granted_folder_ids=bundle.picker_granted_folder_ids,
                account_email=info.get("email_address"),
                display_name=info.get("display_name"),
                environment=env_name,
            )
        if not bundle.account_email:
            raise AuthenticationError("Could not determine authenticated Google account email.")
        if self.drive._credential_store is not None:
            self.drive._credential_store.save_token(profile, bundle)

        expires_iso = (
            datetime.fromtimestamp(bundle.expires_at_epoch, tz=timezone.utc).isoformat()
            if bundle.expires_at_epoch is not None
            else None
        )
        backend_name = getattr(self.drive._credential_store, "backend_name", "credential_store")
        return self.transport.call(
            "google_auth_complete",
            {
                "environment": env_name,
                "session_id": session_id,
                "account_email": bundle.account_email,
                "display_name": bundle.display_name,
                "scopes": list(bundle.scopes),
                "token_expires_at": expires_iso,
                "has_refresh_token": bool(bundle.refresh_token),
                "credential_store_backend": backend_name,
            },
        )

    def google_authenticate(
        self,
        *,
        client_config: OAuth2ClientConfig | None = None,
        flow: LoopbackOAuthFlow | None = None,
        environment: str | None = None,
        scopes: tuple[str, ...] = (DRIVE_FILE_SCOPE,),
        open_browser: bool = True,
    ) -> dict[str, Any]:
        env_name = self._drive_env(environment)
        cfg = client_config or OAuth2ClientConfig.from_env(environment=env_name)
        started = self.google_auth_start(
            environment=env_name,
            scopes=scopes,
            client_id_configured=bool(cfg.client_id),
        )
        active_flow = flow or LoopbackOAuthFlow(cfg)
        token = active_flow.run_local_browser_flow(scopes=scopes, open_browser=open_browser)
        return self.google_auth_complete(token, session_id=started["session_id"], environment=env_name)

    def google_account_status(self, *, environment: str | None = None) -> dict[str, Any]:
        return self.transport.call("google_account_status", {"environment": self._drive_env(environment)})

    def google_disconnect(
        self,
        *,
        environment: str | None = None,
        account_email: str | None = None,
        delete_local_token: bool = True,
    ) -> dict[str, Any]:
        env_name = self._drive_env(environment)
        if delete_local_token and self.drive._credential_store is not None:
            self.drive._credential_store.delete_token(self.drive._profile)
        return self.transport.call(
            "google_disconnect",
            {"environment": env_name, "account_email": account_email},
        )

    def google_revoke_access(
        self,
        *,
        flow: LoopbackOAuthFlow | None = None,
        client_config: OAuth2ClientConfig | None = None,
        environment: str | None = None,
        account_email: str | None = None,
    ) -> dict[str, Any]:
        env_name = self._drive_env(environment)
        revoked_remote = False
        if self.drive._credential_store is not None:
            bundle = self.drive._credential_store.load_token(self.drive._profile)
            if bundle is not None:
                account_email = account_email or bundle.account_email
                active_flow = flow or (
                    LoopbackOAuthFlow(client_config or OAuth2ClientConfig.from_env(environment=env_name))
                )
                revoked_remote = active_flow.revoke_and_logout(self.drive._credential_store, self.drive._profile)
        rust_status = self.transport.call(
            "google_revoke_access",
            {"environment": env_name, "account_email": account_email},
        )
        return {"revoked_remote": revoked_remote, "account": rust_status}

    def google_connect_folder(
        self,
        folder_url: str | None = None,
        *,
        picker_flow: Any | None = None,
        use_picker: bool = False,
        config_path: Path | None = None,
        verify_write: bool = True,
        sync_mode: str = "manual",
        require_picker_grant: bool = True,
        allow_public_link: bool = False,
        sync_projects: bool = False,
        sync_results: bool = False,
        environment: str | None = None,
    ) -> dict[str, Any]:
        env_name = self._drive_env(environment)
        acct = self.google_account_status(environment=env_name)
        if not acct.get("connected"):
            raise PermissionError("Connect a Google account before selecting a Drive folder.")
        acct_email = acct.get("account_email")

        selection_method = "picker" if use_picker else "manual_url"
        folder_name = "Cuprum"
        if use_picker:
            if picker_flow is None:
                raise RuntimeError("No Google Picker flow configured.")
            if self.drive._credential_store is None:
                raise PermissionError("CredentialStore required for Picker folder authorization.")
            tok = self.drive._credential_store.load_token(self.drive._profile)
            if tok is None:
                raise PermissionError("OAuth token missing from CredentialStore.")
            picked = picker_flow.run_picker(tok)
            folder_id = picked["folder_id"]
            folder_name = picked.get("folder_name", "Cuprum")
            folder_url = picked["folder_url"]
            updated_tok = authorize_folder_via_picker(
                tok,
                PickerSelectionGrant(folder_id=folder_id, granted_by_picker=True),
            )
            self.drive._credential_store.save_token(self.drive._profile, updated_tok)
        elif folder_url is None:
            raise ValueError("Provide `folder_url` or set `use_picker=True`.")
        else:
            from .drive_adapter import parse_drive_folder_url

            folder_id = parse_drive_folder_url(folder_url)

        self.transport.call(
            "google_select_folder",
            {
                "environment": env_name,
                "account_email": acct_email,
                "folder_id": folder_id,
                "folder_name": folder_name,
                "folder_url": folder_url,
                "selection_method": selection_method,
            },
        )
        conn_res = self.drive.connect_folder(
            folder_url,
            config_path=config_path,
            verify_write=verify_write,
            sync_mode=sync_mode,
            require_picker_grant=require_picker_grant,
            allow_public_link=allow_public_link,
            sync_projects=sync_projects,
            sync_results=sync_results,
        )
        caps = conn_res.config.capabilities
        self.transport.call(
            "google_validate_folder",
            {
                "environment": env_name,
                "account_email": acct_email,
                "folder_id": conn_res.config.folder_id,
                "can_read": caps.can_read,
                "can_create": caps.can_create,
                "can_update": caps.can_update,
                "can_delete": caps.can_delete,
                "trashed": False,
            },
        )
        binding = self.transport.call(
            "google_initialize_folder",
            {
                "environment": env_name,
                "account_email": acct_email,
                "folder_id": conn_res.config.folder_id,
                "cuprum_root_id": conn_res.config.cuprum_root_id,
                "subfolders": conn_res.config.subfolders,
                "sync_projects": sync_projects,
                "sync_results": sync_results,
            },
        )
        return {"connection": conn_res, "rust_binding": binding}

    def google_sync_now(
        self,
        local_dir: Path,
        *,
        target_subfolder: str = "registry",
        version: str = "1.0.0",
        environment: str | None = None,
        explicit_permission: bool = True,
        projects_dir: Path | None = None,
        results_dir: Path | None = None,
    ) -> dict[str, Any]:
        env_name = self._drive_env(environment)
        status = self.google_sync_status(environment=env_name)
        if not status.get("connected"):
            raise PermissionError("No connected Google account; running Cuprum in local-only mode.")
        if not status.get("folder_validated") or not status.get("folder_initialized"):
            raise PermissionError("Drive folder must be validated and initialized before synchronization.")

        sync_res = self.drive.sync_bidirectional(
            local_dir,
            target_subfolder=target_subfolder,
            version=version,
            explicit_permission=explicit_permission,
        )
        optional_syncs: dict[str, Any] = {}
        if status.get("sync_projects") and projects_dir is not None and projects_dir.exists():
            optional_syncs["projects"] = self.drive.sync_bidirectional(
                projects_dir,
                target_subfolder="projects",
                version=version,
                explicit_permission=explicit_permission,
            )
        if status.get("sync_results") and results_dir is not None and results_dir.exists():
            optional_syncs["simulation_results"] = self.drive.sync_bidirectional(
                results_dir,
                target_subfolder="simulation_results",
                version=version,
                explicit_permission=explicit_permission,
            )

        all_conflicts = list(sync_res.get("conflicts", []))
        uploaded_total = len(sync_res.get("uploaded", []))
        downloaded_total = len(sync_res.get("downloaded", []))
        for sub_out in optional_syncs.values():
            uploaded_total += len(sub_out.get("uploaded", []))
            downloaded_total += len(sub_out.get("downloaded", []))
            all_conflicts.extend(sub_out.get("conflicts", []))

        rust_conflicts = [
            {
                "logical_path": f"{target_subfolder}/{c['name']}",
                "drive_file_id": c.get("drive_file_id"),
                "local_sha256": None,
                "remote_sha256": None,
                "preserved_remote_path": str(c.get("preserved_remote_copy", "")),
            }
            for c in all_conflicts
        ]
        rust_audit = self.transport.call(
            "google_sync_now",
            {
                "environment": env_name,
                "account_email": status.get("account_email"),
                "direction": "bidirectional",
                "folder_id": status.get("folder_id"),
                "uploaded_count": uploaded_total,
                "downloaded_count": downloaded_total,
                "local_pending_count": 0,
                "remote_pending_count": 0,
                "sync_status": "completed_with_conflicts" if rust_conflicts else "completed",
                "conflicts": rust_conflicts,
            },
        )
        return {"sync": sync_res, "optional_syncs": optional_syncs, "rust_audit": rust_audit}

    def google_sync_status(self, *, environment: str | None = None) -> dict[str, Any]:
        return self.transport.call("google_sync_status", {"environment": self._drive_env(environment)})

    def google_sync_history(self, *, environment: str | None = None, limit: int = 20) -> dict[str, Any]:
        return self.transport.call(
            "google_sync_history",
            {"environment": self._drive_env(environment), "limit": limit},
        )

    def google_resolve_conflict(
        self,
        conflict_id: str,
        resolution: str,
        *,
        local_dir: Path | None = None,
        target_subfolder: str = "registry",
        environment: str | None = None,
    ) -> dict[str, Any]:
        env_name = self._drive_env(environment)
        # Resolve in Rust control store first (validates policy) and mirror locally if numeric conflict ID exists
        rust_res = self.transport.call(
            "google_resolve_conflict",
            {"environment": env_name, "conflict_id": conflict_id, "resolution": resolution},
        )
        unresolved = self.drive.sync_db.list_unresolved_conflicts()
        match = next(
            (c for c in unresolved if str(c["conflict_id"]) == conflict_id or c["logical_path"] == rust_res.get("logical_path")),
            None,
        )
        if match is not None:
            self.drive.resolve_conflict(
                int(match["conflict_id"]),
                resolution,
                local_dir=local_dir,
                target_subfolder=target_subfolder,
            )
        return rust_res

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

    def config_get(self) -> dict[str, Any]:
        return self.transport.call("config_get", {})

    def config_set(
        self,
        *,
        workspace_root: str | None = None,
        projects_root: str | None = None,
        results_root: str | None = None,
        cache_root: str | None = None,
        backups_root: str | None = None,
        metadata_root: str | None = None,
        containers_root: str | None = None,
        wsl_storage_root: str | None = None,
        create_dirs: bool = False,
    ) -> dict[str, Any]:
        payload: dict[str, Any] = {"create_dirs": create_dirs}
        for key, val in (
            ("workspace_root", workspace_root),
            ("projects_root", projects_root),
            ("results_root", results_root),
            ("cache_root", cache_root),
            ("backups_root", backups_root),
            ("metadata_root", metadata_root),
            ("containers_root", containers_root),
            ("wsl_storage_root", wsl_storage_root),
        ):
            if val is not None:
                payload[key] = val
        return self.transport.call("config_set", payload)

    def tool_inspect_local(self, tool_id: str, *, requested_version: str | None = None) -> dict[str, Any]:
        payload: dict[str, Any] = {"tool_id": tool_id}
        if requested_version is not None:
            payload["requested_version"] = requested_version
        return self.transport.call("tool_inspect_local", payload)

    def tool_install(
        self,
        tool_id: str,
        *,
        project: str | None = None,
        execute_build: bool = False,
    ) -> dict[str, Any]:
        payload: dict[str, Any] = {"tool_id": tool_id, "execute_build": execute_build}
        if project is not None:
            payload["project"] = project
        return self.transport.call("tool_install", payload)

    def tool_update(
        self,
        tool_id: str,
        *,
        project: str | None = None,
        execute_build: bool = False,
    ) -> dict[str, Any]:
        payload: dict[str, Any] = {"tool_id": tool_id, "execute_build": execute_build}
        if project is not None:
            payload["project"] = project
        return self.transport.call("tool_update", payload)

    def container_list(self) -> dict[str, Any]:
        return self.transport.call("container_list", {})

    def container_build(self, category_image: str, *, timeout_secs: int = 600) -> dict[str, Any]:
        return self.transport.call(
            "container_build",
            {"category_image": category_image, "timeout_secs": timeout_secs},
        )

    def session_start(self, *, account_email: str | None = None) -> dict[str, Any]:
        payload: dict[str, Any] = {}
        if account_email is not None:
            payload["account_email"] = account_email
        return self.transport.call("session_start", payload)

    def session_status(self) -> dict[str, Any]:
        return self.transport.call("session_status", {})

    def session_events(self, *, session_id: str | None = None, limit: int = 50) -> dict[str, Any]:
        payload: dict[str, Any] = {"limit": limit}
        if session_id is not None:
            payload["session_id"] = session_id
        return self.transport.call("session_events", payload)

    def get_provenance(self, job_id: str) -> dict[str, Any]:
        return self.transport.call("get_provenance", {"job_id": job_id})

    def backup_create(self) -> dict[str, Any]:
        return self.transport.call("backup_create", {})

    def backup_list(self, *, limit: int = 20) -> dict[str, Any]:
        return self.transport.call("backup_list", {"limit": limit})

    def restore_archive(
        self,
        archive_path: str | Path,
        *,
        expected_sha256: str | None = None,
        target_workspace_root: str | Path | None = None,
    ) -> dict[str, Any]:
        payload: dict[str, Any] = {"archive_path": str(archive_path)}
        if expected_sha256 is not None:
            payload["expected_sha256"] = expected_sha256
        if target_workspace_root is not None:
            payload["target_workspace_root"] = str(target_workspace_root)
        return self.transport.call("restore_archive", payload)

    def system_shutdown(self, *, create_backup: bool = True) -> dict[str, Any]:
        return self.transport.call("system_shutdown", {"create_backup": create_backup})
