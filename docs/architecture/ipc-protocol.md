# IPC Protocol & External Adapter Contract (v1.0)

Communication between the authoritative Rust CLI (`cuprum`), external callers, and the Rust daemon (`cuprumd`) uses bounded newline-delimited JSON (NDJSON, max 2 MiB per frame) with OS peer authentication over:

- **Debian 13 / WSL2**: Unix Domain Socket `/run/cuprum/cuprum.sock` (`SO_PEERCRED` uid check)
- **Windows Host Dev/Tests**: Named Pipe `\\.\pipe\cuprum-ipc` (`GetNamedPipeClientProcessId` + `EqualSid` check)

Every request carries `"protocol_version": "1.0"`, a unique `"request_id"`, `"operation"`, optional `"stream": true`, and JSON `"payload"`.

## Rust Daemon RPC Operations

| Domain | Operations |
|---|---|
| Health & Diagnostics | `health_check`, `doctor`, `discover_workspace`, `discover_environment`, `provision_plan`, `diagnostics_bundle` |
| Workspace & Projects | `config_get`, `config_set`, `project_create`, `project_list`, `project_get`, `project_associate_tool` |
| Registry & Dependencies | `load_registry`, `query_registry`, `get_category`, `get_tool`, `resolve_dependencies`, `resolve_pod_dependencies`, `export_registry_json` |
| Tool & Containers | `check_installation`, `tool_inspect_local`, `tool_install`, `tool_update`, `prepare_environment`, `container_list`, `container_build` |
| Workload & Jobs | `analyze_workload`, `get_execution_options`, `confirm_execution`, `start_job`, `get_job_status`, `cancel_job` (PID + `podman rm -f`), `complete_job`, `validate_hybrid_workflow`, `update_colab_capabilities` (policy-gated) |
| Provenance & Results | `record_provenance`, `get_provenance`, `collect_results` |
| Storage Budget | `get_storage_status`, `refresh_storage_usage`, `reserve_staging`, `release_staging`, `storage_cleanup_preview`, `storage_cleanup` |
| Sessions & Backups | `session_start`, `session_status`, `session_events`, `backup_create`, `backup_list`, `restore_archive`, `system_shutdown` |
| User-Owned Multi-Account Auth | `auth_status`, `auth_accounts`, `auth_switch`, `auth_logout`, `auth_revoke` |
| Google Drive Control (Rust SQLite) | `google_auth_start`, `google_auth_complete`, `google_account_status`, `google_disconnect`, `google_revoke_access`, `google_select_folder`, `google_validate_folder`, `google_initialize_folder`, `google_sync_status`, `google_sync_now`, `google_sync_history`, `google_resolve_conflict`, `drive_sync_entries_list`, `drive_sync_entry_upsert`, `sync_drive` |
| Rust -> Python External Adapter Bridge | `adapter_external_op` (`google_oauth.*`, `google_drive.*`, `google_colab.*`) |
