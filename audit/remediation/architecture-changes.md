# Cuprum Architecture Changes (`fix/full-system-remediation`)

## 1. Real-Time Async Container & Stream Architecture (`container-manager`, `cuprum-core`, `ipc-server`)
- **`container-manager` (`src/lib.rs`):** Added `spawn_pipe_reader_streaming`, `execute_command_with_timeout_streaming`, and `ContainerManager::execute_podman_plan_streaming` so child stdout/stderr lines propagate synchronously to a thread-safe `LineCallback` as soon as `\n` is flushed by the child process, while still capping stored output buffers at `MAX_PIPE_CAPTURE_BYTES` (16 MiB) and draining overflow to prevent `SIGPIPE`.
- **`ipc-server` (`src/lib.rs`, `src/main.rs`):** Replaced post-hoc synchronous event buffering with `dispatch_request_stream_tx` and `stream_podman_job_tx` over `tokio::sync::mpsc::unbounded_channel`, letting `handle_stream_rw` flush every `StreamEvent` to the Unix socket / Named Pipe immediately during container execution. Added Unix `SIGTERM` handling to `cuprumd` alongside `ctrl_c()`.
- **Cancellation & Container Cleanup:** Spliced `--name cuprum-<job_id>` in `CuprumEngine::prepare_local_podman_job`, added `CuprumEngine::cleanup_local_container` (`podman rm -f`) invoked from both `cancel_job` and `Ok(Err(_))` execution errors, and checked `JobState::Cancelled` before emitting completion states so cancelled containers never misreport `"failed"`.

## 2. Unified Tool Installation & In-Container Verification Architecture (`container-manager`, `tool-library`, `cuprum-core`, `ipc-server`)
- Centralized isolated container tool verification in `ContainerManager::verify_tool_in_image` (`podman run --rm --network=none --cap-drop=ALL --security-opt=no-new-privileges`) returning the first non-empty version/banner output line.
- Updated `LiveContainerProvisioner::build_and_verify_tool` and `ensure_tool_installed` to verify and reuse matching already-built local Podman category images (`--layers --pull=ifnewer` on Buildah builds) instead of unconditionally rebuilding from apt.
- Unified `check_installation` RPC in `ipc-server` across both `tool_installations` (authoritative install state/digest metadata) and `installed_tools`, and synchronized `update_execute_tool` / `update_execute_all` version updates into `RegistryStore`.

## 3. Multi-Account Drive State & Strict External Adapter Contract (`cuprum-core`, `adapters/`)
- Updated `drive_sync_entries` and `drive_sync_checkpoints` schemas and queries in `cuprum-core/src/drive.rs` to include lowercase-normalized `account_email` in composite primary keys, backed by `migrate_sync_tables_to_account_scope`.
- Kept Python restricted strictly to external Google API / Colab CLI adapter RPCs, adding `google_colab.{authenticate,list_remote_files,get_job_logs}` allowlist parity and cached subcommand `--help` flag detection (`--timeout`, `--env`, `--lines`, `--type`, `--all`).

## 4. Canonical Profiles, Debian 13 Registry Alignment & Cross-Platform Distribution
- Expanded `workloads/profiles/tool_profiles.json` to all 138 unique tools across the 11 engineering categories without duplicating forbidden YAML config files.
- Reconciled Debian 13 (Trixie) Containerfiles and `registry/validation/build_registry_data.py` (`yosys-abc`, `fpga-trellis`, `mlir-19-tools`, upstream source status for `elmer_fem` and `magic_vlsi`) and regenerated canonical catalogs/reports.
- Added `.gitattributes` enforcing `eol=lf` across `.sh`, `Containerfile*`, systemd units, Python, Rust, and JSON artifacts, plus `BrokenPipe`-safe stdout handling in `cuprum-cli`.
