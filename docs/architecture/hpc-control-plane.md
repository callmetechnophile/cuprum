# Cuprum HPC Control Plane — Architecture Specification

**Status:** Proposed architecture baseline  
**Scope:** Architecture and repository gap analysis only; no runtime implementation is included.  
**Target:** Extend Cuprum from a Linux engineering workstation control plane into an optional HPC-aware engineering workload platform with a secure MCP interface.

## 1. Executive decision

Cuprum will retain its Rust-owned local control plane and add an optional distributed HPC control plane.

The architecture is:

- **Workstation mode:** a local Cuprum daemon manages local tools, environments, resources and workloads.
- **HPC client mode:** a workstation connects to an existing Cuprum controller and submits/observes workloads through an installed scheduler such as Slurm.
- **HPC management mode:** an organization deploys one Cuprum controller and node agents on selected compute nodes. Cuprum provides cluster inventory, telemetry, policy, workload integration and provenance.
- **AI/MCP mode:** compatible AI agents use a constrained MCP server. MCP requests are authorized by Cuprum policy; agents never receive direct privileged node access.

Cuprum is not a replacement for Slurm, OpenPBS, Kubernetes, a distributed filesystem, a GPU driver stack or a foundation model.

## 2. Repository audit: existing foundations

The following observations are based on the inspected `main` snapshot at commit `50be24aadfc6dd54a1bb75fd3a3f09a057f155f48ff2fce44ccfb1f8d4e71e03`. PR #10 was open and unmerged at audit time; its documentation changes are not treated as part of main.

### 2.1 Reusable components

| Existing component | Current responsibility evidenced in source | HPC reuse |
|---|---|---|
| `cuprum-cli` / `ipc-server` | Rust CLI and Linux daemon; bounded NDJSON IPC over Unix-domain socket | Keep as local client/daemon boundary |
| `cuprum-core` | Owns registry, state, local environment, projects and service composition | Retain local core; extract interfaces where distributed |
| `scheduler-engine` | SQLite-persisted local job lifecycle with 12 states and hybrid workflow validation | Reuse lifecycle concepts; do not treat as a cluster scheduler |
| `workload-analyzer` | Estimates CPU, RAM, GPU VRAM, storage and runtime footprint from tool profiles and inputs | Extend into resource request estimation with confidence/provenance |
| `execution-policy` | Evaluates local and Colab execution options and requires confirmation | Extend into cluster policy and authorization; preserve deterministic decisions |
| `container-manager` | Builds Podman plans and executes rootless Podman jobs with resource limits | Keep local runtime adapter; add HPC runtime adapter boundary |
| `environment-engine` | Discovers Linux platform, architecture, CPU count, RAM, disk, Podman and basic GPU information | Reuse probes; add node topology and richer accelerator telemetry |
| `security-manager` | Credential protection, keystore, path and command validation, redaction | Reuse primitives; add cluster identity, mTLS and authorization policy |
| `storage-manager` | Local storage accounting and staging reservations | Extend through storage-provider adapters and per-user quotas |
| `result-manager` | Results and execution provenance integration | Extend with cluster, scheduler and node execution identity |
| `telemetry-engine` | In-memory structured event log | Not sufficient for cluster telemetry; redesign as durable event/metrics pipeline |

### 2.2 Important distinctions

- The current `scheduler-engine` is a **local persisted job-state manager**, not a multi-node resource scheduler.
- The current `telemetry-engine` stores structured events in an in-memory vector. It is not a durable time-series store, node heartbeat service or cluster metrics backend.
- `LocalEnvironmentSnapshot` currently covers logical CPU count, total/available RAM, disk, Podman and a basic GPU descriptor. It does not define a complete NUMA, CPU topology, GPU partition, interconnect or distributed-storage inventory.
- The current container `ResourceLimits` exposes memory and CPU limits. It is not a complete cluster resource allocation model.
- The IPC contract is local Unix-domain-socket IPC. It must not be stretched into a network protocol.
- The source contains a real streaming Podman execution path in `ipc-server`; older audit reports that call execution entirely stubbed are stale relative to this inspected source. Current execution behavior still needs dedicated end-to-end qualification before being treated as production-ready.
- The current product remains Linux-native. Windows is a WSL2 bootstrap/client host, not an HPC controller or compute-node runtime.

### 2.3 Missing HPC capabilities

No current source evidence was found for:

- A cluster controller service or distributed node-agent binary.
- Agent enrollment, certificate issuance/rotation, heartbeats or node leases.
- Cluster/node/resource database entities and multi-cluster tenancy.
- Slurm, OpenPBS or HTCondor adapters.
- Scheduler-backed submit/query/cancel/reconcile operations.
- Cluster-wide CPU, memory, GPU, storage or network allocation visibility.
- NUMA, GPU partition/MIG, fabric and distributed filesystem telemetry.
- Cluster quota, fair-share or policy enforcement.
- Remote MCP server or typed MCP tool definitions.

These are new capabilities, not existing features to rename.

## 3. Architecture decision 1 — Controller and node agents

### 3.1 Selected topology

Use a **central controller with distributed node agents**.

The controller owns cluster-level policy and orchestration state. Node agents collect host telemetry and perform narrowly scoped, locally authorized operations. The scheduler remains authoritative for batch-job placement and allocation.

A controller may manage multiple clusters, but each cluster has an explicit scheduler adapter and trust boundary.

### 3.2 Component responsibilities

| Component | Owns | Must not own |
|---|---|---|
| Cuprum controller | Cluster inventory, policy, workload metadata, scheduler adapters, audit, MCP endpoint | Kernel-level resource enforcement or a competing batch scheduler |
| Node agent | Node identity, local hardware inventory, telemetry, health, local execution/runtime integration | Cluster-wide scheduling decisions or bypassing scheduler allocations |
| Scheduler adapter | Translation between Cuprum workload model and scheduler API/CLI; state reconciliation | Independent resource placement |
| MCP server | Typed, policy-checked AI-facing operations | Direct shell/root access or credential disclosure |
| Local daemon | Workstation-local tools, projects and local execution | Implicit authority over remote clusters |

### 3.3 Agent communication

Proposed transport: versioned gRPC over mutually authenticated TLS (mTLS).

Requirements:

- Each agent has a unique cryptographic identity bound to a cluster and node.
- Enrollment uses a short-lived, one-time token or administrator-approved certificate bootstrap.
- Certificates are rotated and revocable.
- Heartbeats carry agent version, node identity, boot ID, capability generation and health.
- Telemetry is timestamped, sequence-numbered and tagged with source/quality.
- Agents buffer a bounded amount of telemetry during controller disconnection and report gaps on reconnect.
- Controller commands have unique IDs, expiry, idempotency keys and auditable outcomes.
- Agent RPCs are allowlisted; no arbitrary command-execution RPC is exposed.
- Protocol versions are negotiated. Incompatible agents fail closed for state-changing operations.

The existing Unix socket + NDJSON v1 remains the local CLI-to-daemon protocol. It is not reused for remote cluster transport.

### 3.4 Failure behavior

- Controller outage must not terminate scheduler-managed running jobs.
- Scheduler state remains authoritative for queued/running/completed jobs.
- Node agents continue local telemetry buffering within configured limits.
- On reconnect, the controller reconciles scheduler state before accepting potentially conflicting mutations.
- Agent loss marks a node as stale/unknown, not automatically healthy or free.
- No resource is advertised as allocatable from stale telemetry.
- Controller recovery restores persistent state and re-queries the scheduler.
- A controller database must never be placed on a shared NFS filesystem for concurrent SQLite access.

### 3.5 Persistence

Initial single-controller deployment may use a local durable SQLite database, consistent with Cuprum's current deployment model. The database must be on controller-local storage with backups and migrations.

Before multi-controller high availability is supported, introduce a server-grade shared database backend (PostgreSQL is the proposed target) and explicit leader/lease semantics. Do not attempt HA by sharing SQLite files across nodes.

Each node agent may maintain a small local SQLite spool/cache. It is not authoritative for cluster-wide state.

## 4. Architecture decision 2 — Scheduler strategy

### 4.1 Selected strategy

Implement a scheduler-neutral Cuprum workload model and **Slurm as the first production adapter**.

Priority:
1. Slurm.
2. OpenPBS.
3. HTCondor.
4. Kubernetes as a separate container-orchestration integration, not a batch-scheduler substitute.

The adapter boundary must be stable before adding secondary schedulers.

### 4.2 Scheduler authority

The scheduler is authoritative for queue state, placement, job allocation and scheduler-enforced resource limits.

Cuprum may:
- Estimate resource requirements.
- Validate requests against Cuprum policy and known cluster capabilities.
- Submit, inspect and cancel scheduler jobs through the adapter.
- Observe scheduler allocation and compare it with node telemetry.
- Explain queue state and resource usage.
- Preserve workload and artifact provenance.

Cuprum must not:
- Reserve CPU/GPU/memory outside scheduler control.
- Report a requested resource as allocated before scheduler confirmation.
- Override scheduler fair-share, priority, partitions, reservations or administrator policy.
- Kill processes on a node merely because a UI or AI agent requests cancellation; cancellation must go through the scheduler or a specifically authorized local operation.

### 4.3 Adapter contract

Define a Rust trait (exact naming can be finalized during implementation) with operations equivalent to:

- `discover_capabilities`
- `list_partitions_or_queues`
- `list_nodes`
- `submit_job`
- `get_job`
- `list_jobs`
- `cancel_job`
- `get_allocation`
- `reconcile`

Every adapter returns normalized Cuprum models plus the original scheduler ID and sanitized raw diagnostic context.

The Slurm adapter should initially use supported Slurm CLI interfaces (`sbatch`, `squeue`, `sacct`, `scancel`, `sinfo`) through safe argument vectors, with version/capability detection. Slurm REST support can be an optional later transport. Parse machine-readable output where available; do not parse human-formatted tables as the primary contract.

Submission must preserve the authenticated submitting user's scheduler identity. Do not submit every user's jobs under a shared privileged service account.

### 4.4 Workload and allocation model

Cuprum workload requests need typed resource quantities and units:

- CPU: cores, threads, sockets, affinity and optional NUMA constraints.
- Memory: bytes, per-node/per-task semantics and optional NUMA constraints.
- GPU: vendor/model constraints, count, VRAM, device profile and optional MIG/partition requirements.
- Storage: scratch capacity, filesystem class, quota and staging needs.
- Network: interface/fabric constraints only where the site exposes reliable capabilities.
- Runtime: Podman, Apptainer/Singularity, Enroot or site-provided runtime, selected by capability and policy.
- Scheduling: partition/queue, walltime, account/project, QoS and priority request, all subject to site policy.

Keep **requested**, **scheduler-allocated**, **observed-used**, **reserved**, **available** and **unknown** as separate values. Unknown is not zero.

The illustrative YAML in this specification is not a scheduler submission file. The adapter compiles a validated Cuprum model into scheduler-specific requests.

### 4.5 HPC container runtime reality

Do not assume rootless Podman is available or permitted on every HPC cluster. Keep Podman as the preferred workstation runtime. Add an HPC runtime interface and qualify Apptainer/Singularity or Enroot integrations against target sites. The scheduler controls job placement; the runtime executes inside the allocated job context.

## 5. Architecture decision 3 — Deployment and privilege model

### 5.1 Installation profiles

The installer exposes optional profiles:

| Profile | Installs/configures | Intended user |
|---|---|---|
| Workstation | Local CLI, daemon, local tool/runtime management | Individual engineer |
| Workstation + HPC Client | Workstation plus authenticated remote cluster configuration and scheduler client integration | Cluster user/researcher |
| HPC Controller | Controller service, durable state, scheduler adapters, policy and management API | Cluster administrator |
| HPC Compute Node Agent | Lightweight node agent and local telemetry/runtime integration | Compute-node administrator |

The HPC controller and node agent are separate deployment roles. The installer must not install controller services on every workstation or silently install/configure Slurm itself.

Profile selection must be reversible through explicit add/remove operations and preserve user data. Cluster registration and certificate enrollment are separate authenticated administrative steps.

### 5.2 Privilege boundaries

- Workstation mode runs as the user by default.
- Controller runs under a dedicated non-root service identity.
- Node agent runs unprivileged by default.
- A narrowly scoped privileged helper may be installed only for operations that cannot be performed unprivileged.
- Privileged helper operations are allowlisted, argument-validated, authenticated and audited.
- No general-purpose root shell or arbitrary command RPC is permitted.
- Do not assume a node agent can enforce CPU/GPU isolation itself; use scheduler, cgroups, device cgroups and site-approved mechanisms.

### 5.3 Multi-user and identity

- Map Cuprum identities to site identities; do not replace the site's LDAP/SSSD/PAM/SSH identity authority.
- Preserve per-user scheduler submission and accounting.
- Cluster membership and role authorization are explicit.
- Secrets are held in OS-backed credential stores or dedicated service credential storage, never in MCP context or plaintext configuration.
- Every state-changing request records actor, target, policy decision, approval, correlation ID and outcome.

### 5.4 Supported environments

The controller and agent are Linux-native. Support is capability-based, not inferred solely from distribution name.

Qualification must include x86_64 and ARM64, CPU-only and GPU nodes, supported Linux distributions, cgroup versions, kernel features, scheduler versions and local site security policies.

A successful build on one architecture does not establish that every engineering tool, GPU runtime or HPC fabric works on that architecture.

## 6. Resource inventory and telemetry model

### 6.1 Minimum node inventory

| Domain | Required fields/capabilities |
|---|---|
| Identity | Cluster ID, node ID, hostname, boot ID, agent version |
| CPU | Vendor/model, sockets, cores, threads, NUMA nodes, flags, online state |
| Memory | Total/available, NUMA distribution, huge pages, cgroup limits |
| GPU | Vendor/model, UUID, VRAM, driver/runtime, utilization, partition/MIG profile where available |
| Storage | Mounts, filesystem type, capacity, free space, quota, I/O telemetry where supported |
| Network | Interfaces, link state/speed, addresses as policy permits, fabric metadata where available |
| Runtime | Podman/Apptainer/Enroot and versions, cgroup mode, device visibility |
| Health | Heartbeat, load, thermal/power telemetry where exposed, agent health |

### 6.2 Data quality

Every measurement carries:
- Measurement timestamp and receive timestamp.
- Source (agent, scheduler, runtime, OS).
- Unit and sampling interval.
- Confidence/freshness.
- Missing/error status.

Do not equate scheduler allocation with actual consumption. Do not infer GPU VRAM usage from model metadata. Do not claim storage bandwidth or network fabric capability without measurement or authoritative site metadata.

### 6.3 Persistence and retention

Use durable event records for state changes and audit. Use a bounded time-series retention policy for high-frequency metrics. Avoid writing every high-frequency metric into the transactional workload database.

A metrics backend is a separate replaceable integration. The first implementation may use a bounded local store and export interface; production cluster deployments should support an external metrics backend rather than making the transactional database a time-series engine.

## 7. MCP and AI control plane

### 7.1 Deployment

- Local coding-agent integration: MCP server over stdio, connected to the local Cuprum daemon.
- Remote cluster integration: authenticated remote MCP endpoint over TLS, behind the organization's identity/access gateway.
- MCP server communicates with the Cuprum controller/API. It never connects directly to compute nodes or scheduler credentials without controller authorization.

### 7.2 Initial tool classes

**Read-only tools**
- `list_clusters`
- `list_nodes`
- `get_node_resources`
- `get_cluster_capacity`
- `list_queues`
- `list_jobs`
- `get_job_status`
- `get_job_allocation`
- `get_resource_utilization`
- `search_engineering_tools`
- `get_execution_provenance`

**State-changing tools**
- `estimate_workload_requirements`
- `validate_workload_request`
- `submit_workload`
- `cancel_workload`
- `install_tool` (where policy permits)

State-changing tools require actor authorization, policy evaluation, quota validation, idempotency and an auditable approval path. Cancellation and installation are not implicitly trusted merely because the caller is an MCP client.

### 7.3 AI safety boundary

- MCP schemas are strict and versioned.
- Tool outputs are bounded and secret-redacted.
- AI-provided scripts, arguments and resource requests are untrusted.
- Read-only and mutating permissions are separate.
- Administrative operations require stronger authorization and explicit approval.
- Enforce per-user quotas, cluster ACLs and scheduler account limits.
- Never expose raw credentials, private keys, unrestricted shell access or root capabilities.
- Record the exact request, policy evaluation and operation outcome.
- Support revocation of MCP clients and tokens.

MCP standard compatibility does not guarantee that every coding tool supports the same transport or protocol version. Client compatibility must be tested independently.

## 8. Proposed data model

Minimum logical entities:

| Entity | Purpose |
|---|---|
| Cluster | Scheduler type, endpoint, identity provider and policy reference |
| Node | Stable cluster-scoped node identity and current status |
| AgentIdentity | Certificate identity, enrollment and revocation state |
| NodeCapability | Versioned hardware/runtime capability inventory |
| ResourceSample | Time-stamped telemetry with source and quality |
| Workload | Scheduler-neutral requested workload |
| SchedulerJob | External scheduler ID, normalized state and raw state mapping |
| Allocation | Scheduler-confirmed CPU/memory/GPU/node allocation |
| ExecutionAttempt | Attempt number, runtime, exit status and timestamps |
| Artifact | Input/output references, hashes and storage location |
| ProvenanceRecord | Tool version, image digest, source revision, parameters and execution identity |
| AuditEvent | Actor, operation, approval, policy result and outcome |

Use stable UUIDs for Cuprum identities and preserve external scheduler IDs as opaque strings. Every cluster-scoped entity carries a cluster ID. Do not use hostname as the sole node primary key.

## 9. State and reconciliation

Cuprum's local job lifecycle can inform the normalized state machine, but scheduler states must be mapped without losing the original scheduler state.

Minimum normalized states:

- submitted
- pending
- configuring
- running
- completing
- completed
- failed
- cancelled
- timeout
- node_failed
- unknown

A periodic reconciler compares Cuprum workload records with scheduler state. It must be idempotent, tolerate duplicate events and avoid regressing terminal states without an explicit correction event.

A scheduler submission timeout is ambiguous: the scheduler may have accepted the job even if Cuprum did not receive the response. Use a durable submission intent/idempotency key and reconciliation query before retrying to avoid duplicate jobs.

## 10. Implementation plan and exit criteria

### H0 — Architecture contracts
- Finalize Rust domain types and scheduler adapter contract.
- Define agent identity/enrollment and versioned protocol.
- Define cluster/node/workload schema and migration strategy.
- Define security threat model and trust boundaries.

**Exit:** reviewed ADRs, API schemas, state machine and threat model. No distributed runtime code yet.

### H1 — Local resource and workload foundation
- Expand local resource inventory with typed CPU/memory/GPU/storage fields.
- Separate requested, allocated, observed, available and unknown.
- Add tests for unit conversion, stale measurements and missing values.

**Exit:** deterministic, fixture-backed resource reports on x86_64 and ARM64 CI where available.

### H2 — Slurm client adapter
- Implement Slurm capability discovery and safe CLI integration.
- Submit/query/cancel/reconcile a real test job on an isolated Slurm test cluster.
- Preserve user identity and external scheduler IDs.

**Exit:** integration evidence for queue transitions, cancellation, timeouts and ambiguous submit recovery.

### H3 — Controller and node agent
- Add controller service and separate node-agent binary.
- Implement mTLS enrollment, heartbeat, inventory and bounded telemetry spool.
- Test disconnection, certificate revocation, controller restart and node reboot.

**Exit:** multiple test nodes report reliable identity and resource snapshots; controller failure does not disrupt running scheduler jobs.

### H4 — HPC runtime and resource visibility
- Add runtime adapter boundary.
- Qualify Apptainer/Singularity or Enroot at a real target site.
- Reconcile scheduler allocations with node observations.

**Exit:** reproducible engineering workload runs inside scheduler allocation and produces verifiable provenance.

### H5 — MCP read-only interface
- Implement stdio local MCP first.
- Add typed read-only cluster/resource/job tools.
- Test with at least two independent MCP clients.

**Exit:** agents can inspect resources and jobs without access to secrets or arbitrary execution.

### H6 — Authorized AI mutations
- Add workload estimation, validation and submission.
- Add approval, quota, ACL, idempotency and audit enforcement.
- Add cancellation only after safe scheduler reconciliation.

**Exit:** adversarial tests prove unauthorized or malformed operations are rejected and every accepted mutation is auditable.

### H7 — Optional deployment profiles
- Add Workstation, HPC Client, HPC Controller and Compute Node Agent installation profiles.
- Test upgrade, rollback, role transitions and data-preserving uninstall.

**Exit:** disposable-cluster installation qualification for each role and documented recovery.

## 11. Build / integrate / cut

### Build for real
- Cuprum controller and node-agent contracts.
- Resource inventory and telemetry quality model.
- Scheduler-neutral workload model.
- Slurm adapter.
- Policy, authorization, audit and provenance.
- MCP tool server and safe operation model.
- Installer role/profile management.

### Integrate
- Slurm/OpenPBS/HTCondor scheduling.
- Site identity provider and authentication.
- Podman/Apptainer/Enroot execution runtimes.
- GPU vendor telemetry and driver interfaces.
- Distributed filesystems and metrics backends.
- External AI agents and models through MCP.

### Cut
- A new batch scheduler in the first release.
- A custom distributed filesystem.
- A custom GPU driver stack.
- A custom Kubernetes replacement.
- Unrestricted AI shell/root access.
- High-availability controller clustering before the single-controller model is reliable.

## 12. Risks and unresolved site-specific inputs

The following cannot be finalized without a target HPC environment:

1. Slurm version and enabled accounting/API features.
2. Site authentication model and whether user jobs must be submitted through SSH, PAM, service delegation or another approved mechanism.
3. Compute-node network reachability and whether inbound agent connections are prohibited.
4. GPU vendor, driver, MIG/partitioning and telemetry access.
5. Approved container runtime (Podman, Apptainer/Singularity, Enroot or none).
6. Storage systems, quotas, scratch lifecycle and data movement policy.
7. Scheduler partitions, accounts, QoS, fair-share and administrative restrictions.
8. Whether controller HA is an initial requirement or a later enterprise feature.

These are deployment constraints, not assumptions Cuprum should hardcode.

## 13. Non-goals for this specification

This document does not claim that the above architecture is implemented, tested or production-ready. It does not authorize changes to the existing local execution path, installer, scheduler or database schema. It establishes the proposed design baseline for review before implementation.

## Appendix A — Key repository references

- `core/rust/Cargo.toml`
- `core/rust/crates/scheduler-engine/src/lib.rs`
- `core/rust/crates/telemetry-engine/src/lib.rs`
- `core/rust/crates/workload-analyzer/src/lib.rs`
- `core/rust/crates/execution-policy/src/lib.rs`
- `core/rust/crates/environment-engine/src/lib.rs`
- `core/rust/crates/container-manager/src/lib.rs`
- `core/rust/crates/security-manager/src/lib.rs`
- `core/rust/crates/ipc-server/src/lib.rs`
- `docs/architecture/ipc-protocol.md`
- `docs/architecture/linux-platform-support.md`
- `docs/qualification/p1-install-lifecycle-rtl-workload.md`
