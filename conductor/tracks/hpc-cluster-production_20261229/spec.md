# Spec: Production HPC Cluster Readiness (`cuprum_controller`, `cuprum_agent`, Slurm/OpenPBS, GPU/MPI/RDMA, Scratch & Packaging)

## Context

Cuprum already includes single-cluster HPC foundations (`hpc-contracts`, `scheduler-engine::openpbs`, `container-manager::pbs_podman`, `hpc-control-plane`, and `cuprum hpc ...`). However, several pieces are still minimal stubs, single-shot entrypoints, or explicitly disabled by policy:
1. `cuprum_controller` uses a hardcoded zero manifest digest, sleeps indefinitely with no signal handling/stale-node reaper loop, uses unbounded thread-per-connection accept, and exposes no Prometheus `/metrics` endpoint.
2. `cuprum_agent` sends a single heartbeat and exits, hardcodes `hostname: "localhost"` and `HostRole::Execution`, uses ephemeral `Uuid::new_v4()` session IDs, and lacks periodic telemetry/spool replay and cert expiry reporting.
3. Only `OpenPbsAdapter` exists in `scheduler-engine`; there is no `SlurmAdapter` behind `hpc_contracts::SchedulerAdapter`.
4. `container-manager::pbs_podman` blocks allocated GPU scoping, policy-gated MPI (`PMIx`/`PBS_NODEFILE`/`SLURM_JOB_NODELIST`), policy-gated RDMA (`/dev/infiniband/*`), and truncates stdout/stderr in memory at `2 MiB` instead of streaming to a file/shared scratch path.
5. `hpc-control-plane` has no shared-vs-local scratch staging config or image pre-staging helper (`skopeo` mirror/SIF cache plan) and no dedicated controller/agent Debian/RPM systemd units or packaging scripts.

## Scope & Implementation Plan

All changes remain strictly Linux-only, Rust-native, rootless/least-privilege by default (no silent `--privileged`, no root daemon requirement for user jobs, no NFS/Lustre SQLite paths), and preserve backward compatibility with all existing `H0`–`H8` contracts and tests.

### Workstream 1 — Production `cuprum_controller` & `cuprum_agent` Daemons (`hpc-control-plane`)
- **`cuprum_controller` (`src/controller.rs`, `src/bin/cuprum_controller.rs`):**
  - Replace hardcoded zero manifest digest with CLI `--manifest` / `--cluster-name` digest calculation (or explicit `--manifest-sha256`).
  - Add bounded concurrency pool (`--max-connections`, default `64`), non-blocking stop check + `SIGTERM`/`SIGINT` graceful shutdown, and periodic stale-node reaper/status sweep.
  - Add optional authenticated/local `--metrics-listen` HTTP endpoint serving Prometheus exposition text (`render_prometheus_metrics`) plus controller health/node-count/stale-node/queue gauges.
  - Remove `.expect()` panics in favor of structured `Result`/exit codes.
- **`cuprum_agent` (`src/agent.rs`, `src/bin/cuprum_agent.rs`):**
  - Discover real node hostname (`/etc/hostname` or `uname -n`), persistent `boot_id` (`/proc/sys/kernel/random/boot_id`), and configurable `--role` (`control|login|execution`).
  - Add persistent daemon loop (`--interval-secs`, `--once` for smoke tests) with jittered exponential backoff, automatic `AgentSpool` drain/replay on reconnect, periodic host inventory/telemetry reporting, and `SIGTERM`/`SIGINT` graceful shutdown.
  - Add TLS cert expiry check/warning helper (`cert_expiry_warning_secs`) and hot-reloadable mTLS config builder for certificate rotation without restarting running jobs.

### Workstream 2 — Slurm Scheduler Adapter (`scheduler-engine`)
- Add `scheduler-engine/src/slurm.rs` implementing `hpc_contracts::SchedulerAdapter` for Slurm (`sbatch`, `squeue`, `scancel`, `scontrol`, `sinfo`) using direct `Command::new().args()` (no shell interpolation), bounded timeouts, output caps, unprivileged user preservation, `CUPRUM_IDEMPOTENCY_KEY` comment tagging for restart reconciliation, and deterministic fixture-backed unit tests.
- Expose `cuprum hpc scheduler --backend openpbs|slurm ...` in `cuprum-cli` (defaulting to `openpbs` for full backward compatibility).

### Workstream 3 — Cluster GPU Scoping, Policy-Gated MPI/RDMA, Scratch Staging & Streaming Logs (`container-manager/src/pbs_podman.rs`)
- Add explicit opt-in fields on `PbsPodmanExecSpec` / `RootlessPodmanJobPolicy` (all `false`/`None` by default so existing H4 tests remain fail-closed):
  - **Scoped GPU Allocation:** Pass only scheduler-allocated GPUs (`CUDA_VISIBLE_DEVICES` / `nvidia.com/gpu=<id>` CDI or `/dev/kfd` + allocated `/dev/dri/renderD*`), never blanket `/dev/nvidia*` or all GPUs.
  - **Policy-Gated MPI & RDMA:** Explicit flags to propagate `PBS_NODEFILE` / hostfile, bind-mount PMIx socket, set `ulimit -l unlimited`, and scope `/dev/infiniband/uverbs*` + `rdma_cm` — still enforcing `--cap-drop=ALL` (except explicit `IPC_LOCK` if RDMA memlock requires it) and refusing `--privileged`.
  - **Streaming Logs & Shared vs. Local Scratch:** Add optional `log_file_path` (stream stdout/stderr directly to a file with bounded line flushing instead of truncating at `2 MiB` in memory) plus `local_scratch_dir` (`$PBS_TMPDIR` / `TMPDIR` / Podman `graphroot` on local SSD) and `shared_staging_dir` (`stage_in` / `stage_out` with SHA-256 verification).
  - **Offline / Air-Gapped Image Pre-Staging:** Add helper `build_registry_prestage_plan` producing deterministic `skopeo copy` / read-only SquashFS-SIF cache commands for cluster-local mirror registries.

### Workstream 4 — HPC Packaging (`.deb`, `.rpm` `.spec`, Systemd Units) & Verification
- Add hardened systemd service units: `packaging/hpc/cuprum-controller.service` and `packaging/hpc/cuprum-agent.service` (`NoNewPrivileges=yes`, `ProtectSystem=strict`, `PrivateTmp=yes`, `Restart=on-failure`, `ReadWritePaths=`).
- Add `packaging/hpc/cuprum-hpc.spec` (RPM spec for Rocky/Alma/RHEL HPC nodes) and `distribution/linux/build-hpc-deb.sh` (packages `cuprum_controller`, `cuprum_agent`, `cuprum_mcp`, and hardened systemd units).
- Add regression/unit/integration tests covering controller bounded concurrency + `/metrics` + graceful shutdown, agent spool replay loop, Slurm parser/submit/cancel/reconcile, scoped GPU/MPI/RDMA/streaming-log/scratch staging, and packaging syntax validation.

### Honest Verification Boundaries
- Unit/integration tests run locally in WSL2 Debian 13 (mocked OpenPBS/Slurm runners, real loopback mTLS controller+agent loop, real local file streaming/staging, real `.deb` build check).
- Live multi-node physical OpenPBS/Slurm clusters, InfiniBand/RDMA fabric, and air-gapped registry mirrors require cluster hardware and will be clearly documented as `NOT TESTED` / `BLOCKED` in the verification summary rather than claimed as live-qualified.
