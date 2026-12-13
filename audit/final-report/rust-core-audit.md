# Cuprum Rust Core Engine Audit

**Scope**: All `18` Rust crates under `d:\cuprum\core\rust\crates\` (`43` passing unit/integration tests at `34071b2`), audited against live `cuprumd` daemon probes ([raw-debian-probe.txt](file:///d:/cuprum/audit/local-environment/raw-debian-probe.txt), [part-d-reproductions.txt](file:///d:/cuprum/audit/evidence/part-d-reproductions.txt)).

**Verdict**: While unit compilation and IPC framing work cleanly, `11` verified runtime/reliability defects (`D-01` through `D-11`) prevent real containerized job execution, interruptible long-running tasks, and safe archive restoration.

---

## 1. Critical Defects

### D-01: Subprocess Pipe Deadlock on Output > OS Buffer
- **Files**: [container-manager/src/lib.rs](file:///d:/cuprum/core/rust/crates/container-manager/src/lib.rs#L73-L129), [external_adapter.rs](file:///d:/cuprum/core/rust/crates/cuprum-core/src/external_adapter.rs#L138-L197)
- **Root Cause**: `execute_command_with_timeout` and `SubprocessPythonAdapter::invoke` configure `Stdio::piped()` for `stdout`/`stderr`, poll `child.try_wait()` in a `25ms` sleep loop, and read `stdout`/`stderr` only *after* process termination.
- **Impact**: Any subprocess (`buildah bud`, Podman workloads, verbose `external_adapter.py` responses) emitting >4–64 KB stalls indefinitely on pipe `write()` until the timeout expires and kills it.

### D-02: `Arc<Mutex<CuprumEngine>>` Held Across Blocking Subprocesses & HTTP/Sleep Loops
- **Files**: [ipc-server/src/lib.rs](file:///d:/cuprum/core/rust/crates/ipc-server/src/lib.rs#L27-L273), [repository_client.rs](file:///d:/cuprum/core/rust/crates/version-discovery-engine/src/repository_client.rs#L73-L176)
- **Root Cause**: `dispatch_operation` holds `tokio::sync::MutexGuard<CuprumEngine>` across synchronous blocking work (`buildah bud` 600s, `update check` `ureq` HTTP + `git` + `std::thread::sleep` backoff, `backup`/`restore` tar I/O) without `tokio::task::spawn_blocking`.
- **Impact**: All concurrent RPCs (`health`, `cancel_job`, `list_jobs`) freeze behind one slow call. Moreover, `DEFAULT_REQUEST_TIMEOUT_MS = 15_000` wraps synchronous code on a Tokio worker without cooperative preemption, causing long `update check` / `tool install` calls either to fail after 15s or continue blocking the worker thread.

### D-03: Stubbed `start_job`, `sync_drive`, `google_sync_now` & Synthetic Progress Streaming
- **Files**: [cuprum-core/src/lib.rs](file:///d:/cuprum/core/rust/crates/cuprum-core/src/lib.rs#L435-L509), [ipc-server/src/lib.rs](file:///d:/cuprum/core/rust/crates/ipc-server/src/lib.rs#L168-L263), [ipc-server/src/lib.rs](file:///d:/cuprum/core/rust/crates/ipc-server/src/lib.rs#L657-L681)
- **Evidence**: Live reproduction ([part-d-reproductions.txt](file:///d:/cuprum/audit/evidence/part-d-reproductions.txt#L13)) returned `5` instant streaming frames (`('response', None, 'accepted')`, `('progress', 20, None)`, `('progress', 65, None)`, `('progress', 90, None)`, `('complete', None, 'success')`) without running Podman.
- **Root Cause**: `"start_job"` marks SQLite status `Running` without spawning any container; `CuprumEngine::run_local_podman_job` has `0` callers anywhere in the repository; `"prepare_environment"`, `"collect_results"`, `"sync_drive"`, and `"google_sync_now"` only mutate/query metadata rather than executing runtime work; `process_request_stream` synthesizes progress events *after* synchronous `dispatch_operation` finishes.

---

## 2. High-Severity Defects

### D-04: `cancel_job` Never Terminates Running Subprocesses
- **Files**: [cuprum-core/src/lib.rs](file:///d:/cuprum/core/rust/crates/cuprum-core/src/lib.rs#L168-L289), [cuprum-core/src/lib.rs](file:///d:/cuprum/core/rust/crates/cuprum-core/src/lib.rs#L515-L530)
- **Root Cause**: `scheduler.active_pids` is never populated during execution (even in unwired `run_local_podman_job`, `attach_process` is called *after* `execute_podman_plan` completes). `cancel_job` updates SQLite state to `Cancelled` while leaving child processes running.

### D-05: Backup/Restore Integrity Bypass, Pre-Existing Symlink Escape & Live SQLite Path Mismatch
- **Files**: [backup.rs](file:///d:/cuprum/core/rust/crates/cuprum-core/src/backup.rs#L126-L323), [ipc-server/src/lib.rs](file:///d:/cuprum/core/rust/crates/ipc-server/src/lib.rs#L446-L460)
- **Root Cause**:
  1. `expected_sha256` is optional, allowing self-consistent unsigned tar archives to restore when omitted.
  2. Pass 1 validates only entries present in `manifest.file_checksums`; Pass 2 extracts unverified extra entries and allows duplicate archive entries to overwrite already-verified paths.
  3. Pass 2 follows pre-existing symlinks inside `target_layout.workspace_root` (`create_dir_all` / `fs::write` without `canonicalize().starts_with()`).
  4. `entry.read_to_end(&mut buf)` buffers entire entries unboundedly in RAM.
  5. `create_session_backup` copies open `state_db_path` via `fs::read` (non-atomic under active writes), and `restore_session_backup` writes `cuprum_state.sqlite` to `metadata/` whereas `CuprumEngine::open` reads `registry/cuprum_state.sqlite`.

### D-06: Missing Subprocess Timeouts, `git ls-remote` Argument Injection Risk & Orphaned Descendants
- **Files**: [repository_client.rs](file:///d:/cuprum/core/rust/crates/version-discovery-engine/src/repository_client.rs#L151-L160), [environment-engine/src/lib.rs](file:///d:/cuprum/core/rust/crates/environment-engine/src/lib.rs#L204-L786), [container-manager/src/lib.rs](file:///d:/cuprum/core/rust/crates/container-manager/src/lib.rs#L120-L124)
- **Root Cause**: `git_ls_remote_tags` ignores its `timeout_secs` parameter and omits `--` before `repo_url` (exposing `--upload-pack=` style flag risks if manifest URLs are poisoned); `environment-engine` invokes `.output()` without timeouts; `execute_command_with_timeout` kills only direct `child.kill()` instead of signaling the child process group (`pgid`).

### D-07: Daemon Ready Banner Race & Post-Bind Socket `chmod` Window
- **Files**: [ipc-server/src/main.rs](file:///d:/cuprum/core/rust/crates/ipc-server/src/main.rs#L73-L88), [ipc-server/src/lib.rs](file:///d:/cuprum/core/rust/crates/ipc-server/src/lib.rs#L1428-L1482)
- **Root Cause**: `println!("cuprumd listening on ...")` runs *before* `serve_unix_socket` or `serve_windows_named_pipe` binds the listener (observed on live WSL2 cold boot: [live-debian-tests.txt](file:///d:/cuprum/audit/evidence/live-debian-tests.txt#L3)); `serve_unix_socket` unlinks an existing socket without checking active daemon liveness and calls `chmod 0o660` after `bind()`, creating a brief world/umask window; `serve_windows_named_pipe` omits `reject_remote_clients(true)` and user SID DACLs.

---

## 3. Medium & Low Defects

- **D-08 (Medium)**: `install_missing_debian_packages` ([provision.rs](file:///d:/cuprum/core/rust/crates/cuprum-core/src/provision.rs#L182-L202)) ignores non-zero `apt-get install` exit codes and omits `--`; `container-manager` lifecycle helpers ignore non-zero exit codes; `plan_podman_run` does not reject `:` inside `project_host_dir` or wire `enforce_hardware_access`.
- **D-09 (Medium)**: Unbounded `lines.next_line()` IPC reader ([ipc-server/src/lib.rs](file:///d:/cuprum/core/rust/crates/ipc-server/src/lib.rs#L1377-L1383)); client-controlled `idempotent`/`max_retries` on `adapter_external_op`; `complete_job` defaults omitted `exit_code` to `0`; `u64 -> i64` casts wrap large `limit` values into SQLite `LIMIT -1` unlimited queries.
- **D-10 (Medium)**: Missing SQLite WAL mode and `PRAGMA busy_timeout`; [discovery_store.rs](file:///d:/cuprum/core/rust/crates/cuprum-core/src/discovery_store.rs#L94) queries nonexistent `version` column on `installed_tools` (`installed_version`); `scheduler-engine` discards SQLite persistence errors via `let _ =`; `version-discovery.lock` lacks PID liveness validation so crashed checks wedge future 14-day discovery runs.
- **D-11 (Low)**: `9` non-test `.unwrap()`/`.expect()` calls remain in [scheduler-engine/src/lib.rs](file:///d:/cuprum/core/rust/crates/scheduler-engine/src/lib.rs#L132-L503), and `inspect_local_images` swallows Podman JSON parse errors as empty image lists.
