# P1.6 Persistent Local Scheduler Qualification Report

- **Branch:** `feature/p1-engineering-qualification`
- **Primary Files:**
  - [scheduler-engine/src/lib.rs](file:///d:/cuprum/core/rust/crates/scheduler-engine/src/lib.rs)
  - [cuprum-core/src/lib.rs](file:///d:/cuprum/core/rust/crates/cuprum-core/src/lib.rs)
  - [ipc-server/src/lib.rs](file:///d:/cuprum/core/rust/crates/ipc-server/src/lib.rs)
  - [cuprum-cli/src/lib.rs](file:///d:/cuprum/core/rust/crates/cuprum-cli/src/lib.rs)

---

## Implemented Architecture

1. **Extended Persistent Job Record (`cuprum_jobs.sqlite`):**
   - `ScheduledJob` persists `priority`, `depends_on`, `project_path`, `command`, `resource_request`, `retry_count`, `max_retries`, `execution_id`, `failure_reason`, `artifact_paths`, `started_at`, `completed_at`.
2. **Scheduling Policy & DAG Dependency Engine:**
   - `submit_job` + `add_job_dependencies`: validates multi-node DAG cycles via iterative DFS in `validate_hybrid_workflow`, preventing self-loops and $N$-hop cycles.
   - `dequeue_next_ready_job`: orders runnable jobs (`depends_on` all `Completed`) strictly by descending `priority` and ascending FIFO enqueue timestamp (`created_at`), while checking capacity (`max_concurrent_jobs`, `max_cpu_cores`, `max_memory_mb`, `gpu_slots`).
   - `retry_job` / `fail_job`: bounded retry policy preserving retry counters and terminal failure reasons.
3. **Daemon Queue Dispatcher (`serve_unix_socket_with_shutdown`):**
   - Runs background dispatcher polling runnable jobs, preparing Podman invocations under brief lock via `prepare_queued_podman_job`, **dropping the engine mutex before invoking Podman** so `health_check` and `list_jobs` remain responsive concurrently, and persisting completion/retry states.
   - Crash recovery on daemon open (`SchedulerEngine::open`) safely recovers interrupted active jobs without duplicate container spawning.
4. **IPC & CLI Operations:**
   - IPC operations: `submit_job`, `retry_job`, `inspect_job`, `job_logs`, `queue_status`.
   - CLI: `cuprum jobs <list|submit|inspect|cancel|retry|logs|queue>`.

---

## Verification Evidence

| Check | Result | Observed Evidence |
|---|---|---|
| `scheduler-engine` Unit Tests (`2/2`) | **PASS** | `p1_6_priority_fifo_dag_cycle_capacity_and_retry_recovery` + `persists_jobs_across_restarts_and_marks_interrupted_non_idempotent_failed` |
| `ipc-server` Responsiveness & Concurrency (`11/11`) | **PASS** | `list_jobs_returns_sqlite_jobs_even_when_engine_mutex_is_held`, `health_liveness_does_not_wait_for_engine_mutex`, `cancel_job_is_terminal_and_prevents_late_completion` |
| `cuprum-cli` Jobs CLI Test | **PASS** | `p1_6_p1_7_cli_jobs_submit_queue_inspect_logs_and_cancel_over_ipc` |
| **Live 20-Job 7-Domain DAG Qualification** | **PASS** (`20/20`) | Executed 4-stage dependent RTL DAG (`iverilog -> verilator -> yosys -> symbiyosys`) x2 alongside 6 other domains; final queue state `completed_count=20`, `failed_count=0`, `active_count=0`, host capacity detected as `16.0` CPU cores, `11609` MiB RAM, `1` GPU slot, `4` concurrent job cap |
| **Live Negative Control & Auto-Retry** | **PASS** | During pre-fix `ngspice` failure run, scheduler automatically incremented `retry_count=1` up to `max_retries=1` and persisted exact stderr failure logs |
