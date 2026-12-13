# IPC Protocol Specification (v1.0)

Communication between Python (`CuprumClient`) and the authoritative Rust daemon (`cuprumd`) uses newline-delimited JSON (NDJSON) over:

- **Primary (Debian 13 / WSL2)**: Unix Domain Socket `/run/cuprum/cuprum.sock`
- **Windows Host Dev/Testing**: Named Pipe `\\.\pipe\cuprum-ipc`

Every request specifies `"protocol_version": "1.0"`, a unique `"request_id"`, `"operation"`, optional `"stream": true`, and JSON `"payload"`.

## Exposed RPC Operations

| Domain | Operations |
|---|---|
| Health & Environment | `health_check`, `discover_environment` (`cuda_version`, `runtime_compatibility`) |
| Workspace Config | `config_get`, `config_set` (`workspace_root`, `projects_root`, `results_root`, `wsl_storage_root`) |
| Registry & Deps | `load_registry`, `query_registry`, `get_category`, `get_tool`, `resolve_dependencies`, `export_registry_json` |
| Tool & Containers | `check_installation`, `tool_inspect_local`, `tool_install`, `tool_update`, `prepare_environment`, `container_list`, `container_build` |
| Workload & Jobs | `analyze_workload`, `get_execution_options`, `confirm_execution`, `start_job`, `get_job_status`, `cancel_job` (real PID kill), `complete_job`, `validate_hybrid_workflow`, `update_colab_capabilities` |
| Provenance & Results | `record_provenance`, `get_provenance`, `collect_results` |
| Storage Budget | `get_storage_status`, `reserve_staging`, `release_staging` |
| Sessions & Backups | `session_start`, `session_status`, `session_events`, `backup_create`, `backup_list`, `restore_archive`, `system_shutdown` |
| Google Drive Control | `google_auth_start`, `google_auth_complete`, `google_account_status`, `google_disconnect`, `google_revoke_access`, `google_select_folder`, `google_validate_folder`, `google_initialize_folder`, `google_sync_status`, `google_sync_now`, `google_sync_history`, `google_resolve_conflict`, `sync_drive` |

## Streaming & Cancellation

When `"stream": true` is sent, `cuprumd` emits sequential NDJSON events (`sequence` monotonically increasing):
1. `{"type":"response","status":"accepted",...}`
2. One or more `{"type":"progress","stage":...,"percentage":...,"message":...}`
3. `{"type":"complete","status":"success",...}`

On `cancel_job`, `CuprumEngine` looks up any tracked subprocess PID in `active_pids` and terminates the child process (`kill -TERM` on Unix, `taskkill /PID ... /T /F` on Windows) before transitioning the job state to `cancelled`.
