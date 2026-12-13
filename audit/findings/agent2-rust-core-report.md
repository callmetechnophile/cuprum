# Agent 2 (Rust Core Auditor) Report — `d:\cuprum\core\rust`

## Summary Findings

### [D-01] CRITICAL: Pipe Deadlock in `execute_command_with_timeout` and `SubprocessPythonAdapter::invoke`
- **Files**: `core/rust/crates/container-manager/src/lib.rs:73-129`, `core/rust/crates/cuprum-core/src/external_adapter.rs:138-197`
- **Evidence**: Both pipe `stdout`/`stderr` and poll `child.try_wait()` with `sleep(25ms)`, reading `stdout`/`stderr` only *after* process exit. Any subprocess (such as real `buildah bud` or large `external_adapter.py` output) emitting >4–64 KB blocks indefinitely in OS pipe `write()` until timeout kills it.

### [D-02] CRITICAL: `Arc<Mutex<CuprumEngine>>` Held Across Blocking Subprocesses, Synchronous HTTP & Sleep Loops on Tokio
- **Files**: `core/rust/crates/ipc-server/src/lib.rs:27, 160-164, 270-273, 335-393, 435-478, 577-580, 1037-1059, 1126-1322`; `version-discovery-engine/src/repository_client.rs:73-176, 304-332`
- **Evidence**: `dispatch_operation` holds `engine.lock().await` across synchronous blocking calls (`buildah` 600s, `update_check` `ureq` + `git` + `std::thread::sleep`, `backup`/`restore` I/O) on Tokio worker threads without `spawn_blocking`, starving all concurrent RPCs (`health`, `cancel_job`) and making `tokio::time::timeout(15s)` non-interrupting.

### [D-03] CRITICAL: IPC Job Lifecycle & Streaming Stubbed (`start_job` Spawns Nothing; `run_local_podman_job` Unwired)
- **Files**: `core/rust/crates/cuprum-core/src/lib.rs:435-509`; `core/rust/crates/ipc-server/src/lib.rs:168-263, 550-572, 657-681, 718-728, 742-780, 941-986`; `core/rust/crates/cuprum-cli/src/lib.rs:454-506`
- **Evidence**: `"start_job"` transitions SQLite state to `Running` without spawning any Podman container; `CuprumEngine::run_local_podman_job` has 0 callers; `"prepare_environment"`, `"collect_results"`, `"sync_drive"`, and `"google_sync_now"` record state/counts without executing container/sync work; `process_request_stream` emits static synthetic progress events *after* blocking completion.

### [D-04] HIGH: `cancel_job` Never Kills Running Subprocesses
- **Files**: `core/rust/crates/cuprum-core/src/lib.rs:168, 289, 468-472, 515-530`
- **Evidence**: `active_pids` is never populated during execution (in unwired `run_local_podman_job`, `attach_process` is even called *after* `execute_podman_plan` finishes), so `cancel_job` marks SQLite `Cancelled` while leaving child processes running.

### [D-05] HIGH: Backup/Restore Integrity Bypass, Pre-Existing Symlink Escape & Live SQLite Mismatch
- **Files**: `core/rust/crates/cuprum-core/src/backup.rs:126-132, 225-323`; `core/rust/crates/ipc-server/src/lib.rs:446-460`
- **Evidence**:
  - Pass 1 checks only keys present in `manifest.file_checksums`; Pass 2 writes extra unverified archive entries and overwrites duplicates after checking only the first entry.
  - Optional `expected_sha256` accepts self-consistent forged archives if omitted.
  - Pre-existing symlinks in `target_layout.workspace_root` are followed during `create_dir_all`/`fs::write` (no `canonicalize()` + `starts_with()`).
  - Unbounded `entry.read_to_end(&mut buf)` OOM risk.
  - `create_session_backup` reads `state_db_path` via `fs::read` while open, and `restore_session_backup` extracts to `metadata/cuprum_state.sqlite` whereas `CuprumEngine::open` uses `registry/cuprum_state.sqlite`.

### [D-06] HIGH: Missing Subprocess Timeouts, Git Argument Injection Risk, and Process-Group Orphan Leaks
- **Files**: `version-discovery-engine/src/repository_client.rs:151-160`; `environment-engine/src/lib.rs:204, 361, 399, 456, 538, 671, 725, 786`; `container-manager/src/lib.rs:100, 120-124`
- **Evidence**: `git_ls_remote_tags` ignores `timeout_secs` and omits `--` before `repo_url`; `environment-engine` uses blocking `.output()` with no timeouts; `child.kill()` kills direct PID only, leaving child process-group grandchildren alive.

### [D-07] HIGH: `cuprumd` stdout Ready Banner Race & Unix Socket Unlink/Chmod Window
- **Files**: `core/rust/crates/ipc-server/src/main.rs:73-77, 84-88`; `core/rust/crates/ipc-server/src/lib.rs:1428-1438`
- **Evidence**: `println!("cuprumd listening on ...")` runs *before* socket/pipe bind; `serve_unix_socket` unlinks existing socket without checking liveness and runs `chmod 0o660` after `bind()`.

### [D-08] MEDIUM: Unchecked `apt-get install` / Container Exit Codes & Unvalidated `-v` Mount Specs
- **Files**: `cuprum-core/src/provision.rs:182-202`; `container-manager/src/lib.rs:195-356, 391-409, 516-528`; `ipc-server/src/lib.rs:360-393`
- **Evidence**: `install_missing_debian_packages` ignores `install_res.exit_code` and lacks `--` before package names; container lifecycle methods return `Ok` on non-zero exit codes; `plan_podman_run` doesn't validate `:` in `project_host_dir` or wire `enforce_hardware_access`.

### [D-09] MEDIUM: IPC Framing, Client-Controlled Retry Policy & SQLite `LIMIT -1` Wrap
- **Files**: `ipc-server/src/lib.rs:407, 440, 519-528, 556-559, 672-676, 1133-1162, 1377-1383`; `sessions.rs:134, 154`; `backup.rs:184`; `drive.rs:835`; `tool-library/src/registry.rs:211`
- **Evidence**: Unbounded line reader (`lines.next_line()`); `adapter_external_op` honors client-supplied `idempotent`/`max_retries`; `complete_job` defaults missing `exit_code` to `0`; `limit` `u64 -> i64` casts wrap to negative unlimited `LIMIT`; `prepare_environment` uses `Path::new(".")`.

### [D-10] MEDIUM: SQLite Concurrency Gaps, Split-Brain Tool Tables & Non-Recovering Discovery Lock
- **Files**: `cuprum-core/src/migrations.rs:27-74`; `scheduler-engine/src/lib.rs:59-75, 188-202, 281, 309, 355, 384-504`; `discovery_store.rs:83-100`; `version-discovery-engine/src/scheduler.rs:71-89`; `tool-library/src/installation_resolver.rs:357`
- **Evidence**: Missing `PRAGMA busy_timeout` / WAL mode; `discovery_store.rs:94` queries wrong column `version` on `installed_tools`; `scheduler-engine` ignores some `persist_job` errors via `let _ =`; `version-discovery.lock` lacks PID liveness check so crash permanently blocks future discovery.

### [D-11] LOW: Non-Test `.unwrap()`/`.expect()` in `scheduler-engine` & Swallowed Image Parse Errors
- **Files**: `scheduler-engine/src/lib.rs:132, 402-503`; `container-manager/src/lib.rs:446`; `cuprum-core/src/config.rs:81-96`
- **Evidence**: 9 `.unwrap()`/`.expect()` calls in non-test code inside `scheduler-engine`; `podman images` parse errors silently swallowed to empty list.
