# Cuprum HPC Control Plane — Architecture Specification

**Status:** Proposed architecture baseline  
**Scope:** Architecture and repository gap analysis only; no runtime implementation is included.  
**Target:** Extend Cuprum from a Linux engineering workstation control plane into an optional HPC-aware engineering workload platform with a secure MCP interface.

## 1. Executive decision

Cuprum will retain its Rust-owned local control plane and add an optional distributed HPC control plane.

The architecture is:

- **Workstation mode:** a local Cuprum daemon manages local tools, environments, resources and workloads.
- **HPC client mode:** a workstation connects to an existing Cuprum controller and submits/observes workloads through an installed OpenPBS scheduler.
- **HPC management mode:** an organization deploys one Cuprum controller and node agents on selected compute nodes. Cuprum provides cluster inventory, telemetry, policy, workload integration and provenance.
- **AI/MCP mode:** compatible AI agents use a constrained MCP server. MCP requests are authorized by Cuprum policy; agents never receive direct privileged node access.

Cuprum is not a replacement for OpenPBS, Slurm, Kubernetes, a distributed filesystem, a GPU driver stack or a foundation model.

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
- OpenPBS scheduler adapter.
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

Implement a scheduler-neutral Cuprum workload model and **OpenPBS as the first production adapter**.

OpenPBS is the scheduler of record for the initial cluster. Slurm and HTCondor are deferred adapters. Kubernetes remains a separate container-orchestration integration, not a batch-scheduler substitute.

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

The OpenPBS adapter should initially use supported PBS command interfaces (`qsub`, `qstat`, `qdel`, `pbsnodes`, `qmgr`) through safe argument vectors, with server/client version and capability detection. Prefer stable machine-readable output modes where the installed OpenPBS version supports them; isolate version-specific parsing behind adapter fixtures. Do not parse human-formatted tables as the primary contract when a structured mode is available.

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

The initial cluster target is **Podman on Linux compute nodes**, invoked only from within an OpenPBS allocation. This is a deliberate site profile, not a universal HPC assumption. Require rootless Podman per submitting user, user namespaces, subordinate UID/GID mappings, cgroup compatibility, a supported storage driver and site-approved networking. Do not run a shared rootful Podman service for user workloads. Add a runtime adapter boundary so Apptainer/Enroot can be added later if site requirements or workload compatibility demand it. The scheduler controls placement; Podman executes inside the allocated PBS job context.

## 5. Architecture decision 3 — Deployment and privilege model

### 5.1 Installation profiles

The installer exposes optional profiles:

| Profile | Installs/configures | Intended user |
|---|---|---|
| Workstation | Local CLI, daemon, local tool/runtime management | Individual engineer |
| Workstation + HPC Client | Workstation plus authenticated remote cluster configuration and scheduler client integration | Cluster user/researcher |
| HPC Controller | Controller service, durable state, scheduler adapters, policy and management API | Cluster administrator |
| HPC Compute Node Agent | Lightweight node agent and local telemetry/runtime integration | Compute-node administrator |

The HPC controller and node agent are separate deployment roles. The installer must not install controller services on every workstation or silently install/configure OpenPBS outside an explicit cluster-bootstrap operation.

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

The work is split into **nine independently reviewable implementation PRs**, H0 through H8. Each PR must preserve the existing workstation path and pass its own tests before the next dependent milestone is merged.

### H0 — Architecture contracts and threat model
- Finalize Rust domain types, OpenPBS adapter contract, versioned controller/agent protocol and cluster manifest schema.
- Define cluster/node/workload persistence entities and migration strategy.
- Define agent identity, enrollment, certificate lifecycle, authorization and trust boundaries.
- Record ADRs for controller authority, scheduler authority, failure behavior and compatibility policy.

**Exit:** reviewed ADRs, schemas, state model and threat model. No distributed runtime code is claimed.

### H1 — Host inventory and preflight
- Implement read-only discovery for prepared Linux hosts, architecture, OS/kernel, CPU, memory, storage, network, cgroups, OpenPBS prerequisites and rootless Podman prerequisites.
- Represent unavailable or stale measurements as unknown; do not infer capability from distribution name alone.
- Add a versioned host inventory report and deterministic preflight diagnostics.

**Exit:** fixture-backed preflight on the declared x86_64/ARM64 and Linux support matrix; no host mutation.

### H2 — OpenPBS single-host lab
- Pin the initial OpenPBS release and supported host matrix.
- Implement safe capability/version discovery and CLI adapter operations for `qsub`, `qstat`, `qdel`, `pbsnodes` and `qmgr`.
- Submit, inspect, cancel and reconcile jobs on an isolated single-host lab.
- Preserve submitting-user identity and opaque PBS job IDs; add parser fixtures and ambiguous-submit recovery.

**Exit:** repeatable submit/query/cancel/reconcile tests, including scheduler restart and timeout recovery.

### H3 — Multi-node OpenPBS cluster
- Extend the lab to one control/server host and at least two execution hosts.
- Configure and validate MOM registration, queues, vnode resources, host authorization and accounting.
- Add node/job reconciliation and failure tests without introducing a Cuprum scheduler.

**Exit:** multi-node jobs execute through OpenPBS; node loss, service restart and stale-state cases reconcile safely.

### H4 — Rootless Podman inside PBS allocations
- Add a runtime adapter boundary and Podman backend invoked only inside an OpenPBS allocation as the submitting user.
- Enforce digest-pinned images, declared mounts, explicit network policy, non-privileged containers and PBS-bounded CPU/memory.
- Qualify subordinate IDs, user namespaces, cgroups, storage, networking, signals, walltime and cleanup.
- Keep GPU/MPI/RDMA unsupported until the exact hardware and fabric profile passes qualification.

**Exit:** reproducible CPU workload across multiple execution nodes, with no rootful fallback and complete PBS/runtime provenance.

### H5 — Controller and node agents
- Implement the single-cluster controller service and separate node-agent binary.
- Add mTLS enrollment/rotation/revocation, heartbeats, inventory reporting, bounded telemetry spool and idempotent command envelopes.
- Keep local Unix-socket CLI/daemon IPC unchanged.
- Test controller outage, agent disconnect, certificate revocation, node reboot and recovery.

**Exit:** multiple agents maintain authenticated identity and reliable inventory; controller failure does not disrupt scheduler-managed jobs.

### H6 — Resource accounting and provenance
- Join requested workload resources, scheduler-confirmed allocations, observed usage and available capacity as distinct typed values.
- Add durable resource samples with timestamps, source, quality and stale/unknown semantics.
- Record PBS job ID, allocated nodes, runtime/image digest, tool version, source revision and artifact hashes.
- Keep time-series telemetry in an appropriate metrics backend; do not turn transactional SQLite into a metrics database.

**Exit:** integration tests prove no requested/allocated/observed conflation and provenance survives retries and controller restarts.

### H7 — MCP interface: read-only first, then authorized mutations
- Implement local stdio MCP tools for cluster, node, queue, job, resource and provenance inspection.
- Add workload estimation/validation and submit/cancel only behind identity, ACL, quota, policy, idempotency, approval and audit enforcement.
- Separate read and mutation permissions; redact secrets and bound tool outputs.
- Test with at least two independent MCP clients and adversarial authorization cases.

**Exit:** read-only inspection works without secret exposure; unauthorized mutations are rejected and every accepted mutation is auditable.

### H8 — New-cluster bootstrap and deployment profiles
- Add Workstation, HPC Client, HPC Controller and Compute Node Agent installation profiles.
- Bootstrap a new OpenPBS cluster only on prepared, networked Linux hosts using an administrator-provided inventory and approved management channel.
- Provide preflight, rendered plan/diff, explicit administrator approval, staged apply, health checks, rollback and data-preserving uninstall.
- Install rootless Podman per execution-node policy; never enable a shared privileged container daemon.
- Keep OS imaging, firmware/BMC, switching, IPAM, rack power, bare-metal provisioning and distributed filesystem deployment out of v1.

**Exit:** a disposable multi-node cluster can be installed, qualified, upgraded, rolled back and uninstalled; it submits a CPU workload through PBS and rootless Podman. Production readiness still requires broader security and failure qualification.

## 11. Build / integrate / cut

### Build for real
- Cuprum controller and node-agent contracts.
- Resource inventory and telemetry quality model.
- Scheduler-neutral workload model.
- OpenPBS adapter (first production target); Slurm/HTCondor remain deferred adapters.
- Policy, authorization, audit and provenance.
- MCP tool server and safe operation model.
- Installer role/profile management.

### Integrate
- OpenPBS scheduling in v1; Slurm/HTCondor as later adapters.
- Site identity provider and authentication.
- Rootless Podman in v1; Apptainer/Enroot as later runtime adapters.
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

1. OpenPBS version, package source, server/scheduler/MOM topology and enabled accounting features.
2. Site authentication model and whether user jobs must be submitted through SSH, PAM, service delegation or another approved mechanism.
3. Compute-node network reachability and whether inbound agent connections are prohibited.
4. GPU vendor, driver, device exposure and telemetry access.
5. Rootless Podman feasibility on every execution node: user namespaces, subordinate IDs, cgroups, storage driver, networking, GPU passthrough and site policy.
6. Storage systems, quotas, scratch lifecycle and data movement policy.
7. OpenPBS queues, resources, vnode definitions, limits, project/accounting policy and administrative restrictions.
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


## 14. Initial deployment profile — OpenPBS + rootless Podman + new cluster

This is the selected initial target and overrides generic scheduler/runtime examples above where they conflict.

### 14.1 Scope and deployment assumptions

The first supported deployment is a **new, small, single-cluster OpenPBS environment** on prepared Linux hosts.

Cuprum v1 assumes:
- Hosts are already provisioned with supported Linux distributions, working network connectivity, stable hostnames/DNS, synchronized time and administrator access.
- One designated control host runs the OpenPBS server and scheduler services. A separate login node is recommended for user access; it may be co-located with the control host only for a lab-scale deployment.
- One or more execution hosts run OpenPBS MOM and rootless Podman.
- OpenPBS remains the authoritative batch scheduler.
- Cuprum controller manages cluster configuration and observability; it does not schedule jobs independently.
- Podman runs inside a PBS allocation as the submitting user. It is not used to launch work outside the scheduler's resource allocation.
- Shared project/data storage is provided by the cluster administrator. Cuprum may validate and manage staging metadata but does not implement a distributed filesystem.

### 14.2 Reference topology

```text
Engineer workstation
  cuprum CLI / local daemon
       | authenticated controller API
       v
HPC control host
  Cuprum controller + durable local DB
  OpenPBS server + scheduler + accounting
       |
       +--------------------+
       |                    |
  Login / submit host   Execution nodes
                       OpenPBS MOM
                       rootless Podman
                       CPU / GPU / local scratch
       |                    |
       +---- shared project / result storage ----+
```

The controller may initially share the PBS control host for a lab cluster, but the services must have separate Unix users, service units, data directories and restart policies. Production sizing should separate controller and scheduler roles.

### 14.3 OpenPBS bootstrap boundary

Cuprum should implement an **OpenPBS deployment adapter**, not reimplement OpenPBS configuration semantics.

The adapter may:
- Preflight supported OS, architecture, package availability, host resolution, time synchronization, ports and required storage.
- Install pinned/approved OpenPBS packages on designated hosts after explicit administrator approval.
- Configure server, scheduler and MOM roles using supported OpenPBS configuration mechanisms.
- Configure queues, vnode resources, host authorization and accounting according to a declarative Cuprum cluster manifest.
- Enable/start services, query health and report actionable diagnostics.
- Detect configuration drift and produce a proposed change plan before applying it.
- Preserve configuration backups and support rollback to the last known-good Cuprum-managed configuration.

The adapter must not:
- Invent or patch OpenPBS internals.
- Assume package names, service names, config paths or command output are identical across every OpenPBS release and distribution.
- Rewrite administrator-owned scheduler policy without explicit ownership/approval.
- claim a node is schedulable until OpenPBS reports it online and the validation workload passes.
- silently open firewall ports, alter SSH policy or change kernel boot parameters.

The first implementation should support one pinned OpenPBS release family and a narrow Linux host matrix. Expand only after repeatable integration tests.

### 14.4 Rootless Podman execution contract

Each PBS job must execute Podman as the submitting user inside the allocation. The execution plan must:
- Use a digest-pinned image and a verified tool entrypoint.
- Mount only declared project inputs, outputs and scratch paths.
- Apply network policy explicitly; default to no network unless the workload declares a justified requirement.
- Drop unnecessary capabilities and prohibit privileged containers.
- Set memory/CPU limits consistent with the PBS allocation; never request more than the scheduler granted.
- Propagate PBS job identity, allocated hosts and relevant resource metadata into provenance.
- Handle PBS signals, walltime expiry, cancellation and cleanup without orphaning containers.
- Avoid relying on rootless Podman networking for MPI or high-speed fabric traffic until the specific cluster network mode is qualified.
- Treat GPU access as unsupported until device visibility, driver compatibility and isolation are tested on the actual GPU nodes.

**Hard gate:** if rootless Podman cannot operate under the target site's user-namespace, cgroup, storage or security policy, the deployment must fail preflight. It must not silently fall back to rootful Podman, Docker or an alternate runtime.

### 14.5 Cluster manifest and staged apply

The cluster definition should be declarative and versioned. At minimum it describes:
- Cluster ID and OpenPBS version.
- Control, login and execution host identities.
- Host OS/architecture and package source policy.
- PBS role per host.
- Queue and vnode resource definitions.
- CPU, memory and optional GPU resource labels.
- Podman version and rootless prerequisites.
- Shared storage mount expectations and scratch policy.
- Network/port policy and administrator-owned values.

Deployment workflow:
1. Discover hosts and collect read-only preflight.
2. Render a deployment plan and configuration diff.
3. Require explicit administrator approval.
4. Apply packages/configuration in dependency order.
5. Verify services, node registration, queues and resource definitions.
6. Submit a small non-production validation job.
7. Run a rootless Podman smoke workload through OpenPBS.
8. Mark the cluster **qualified** only when all required checks pass.

A failed stage stops further mutation and reports which hosts were changed. Rollback must restore Cuprum-managed configuration and package state where safe; it must not blindly downgrade OS packages or remove administrator data.

### 14.6 Revised implementation sequence

| Order | Milestone | Deliverable | Hard exit gate |
|---|---|---|---|
| 0 | Architecture and threat model | OpenPBS/agent contracts, privilege model, manifest schema | Reviewed contracts and explicit admin boundaries |
| 1 | Host inventory and preflight | Linux host discovery, SSH/management connectivity, package and network checks | Read-only preflight works on all supported host roles |
| 2 | OpenPBS single-host lab | Pinned OpenPBS server/scheduler and local MOM deployment | Submit/query/cancel a basic job reliably |
| 3 | OpenPBS multi-node cluster | Server plus at least two execution nodes, queues and vnode resources | Nodes register and execute jobs; restart/reconcile tests pass |
| 4 | Rootless Podman qualification | Per-user Podman inside PBS allocations | CPU workload succeeds; failure modes and cleanup pass |
| 5 | Cuprum controller and node agents | mTLS identity, inventory, heartbeat, durable state | Agent/controller restart and disconnection tests pass |
| 6 | Resource and provenance integration | PBS allocation + observed node usage + artifacts | No requested/allocated/observed value conflation |
| 7 | MCP read-only tools | Cluster, node, queue and job inspection | Two clients; no mutation or secret leakage |
| 8 | MCP authorized mutations | Validated submission/cancellation with approval and audit | Adversarial authorization and idempotency tests pass |
| 9 | Installer/bootstrap profiles | Workstation, Client, Controller, Node Agent and cluster bootstrap | Disposable multi-node install/upgrade/rollback/uninstall passes |

### 14.7 Explicitly deferred

- Bare-metal provisioning, PXE, firmware, BIOS/BMC management and switch configuration.
- Automatic network fabric design or IP address management.
- Shared filesystem deployment (NFS/Lustre/GPFS/BeeGFS) and storage hardware management.
- OpenPBS high availability and multi-server federation.
- Multi-cluster federation.
- MPI performance tuning and RDMA optimization.
- Production GPU/MIG isolation until hardware-specific qualification.
- Apptainer/Enroot support until Podman feasibility is established or a target site requires another runtime.

