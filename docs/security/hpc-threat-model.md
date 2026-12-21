# Cuprum HPC Control Plane — Security Threat Model (H0)

**Status:** H0 Baseline Contract  
**Scope:** Distributed OpenPBS + Rootless Podman cluster extension (complements workstation [threat-model.md](threat-model.md))

---

## 1. Trust Boundaries

| Boundary | Transport / Enforcement | Authority Model |
|---|---|---|
| Workstation `cuprum` CLI -> Controller API | Authenticated TLS + site identity mapping (`cluster_id`, user identity) | Workstation user can request inspection/submission only within user ACL & quota; no implicit cluster admin authority |
| Controller <-> Node Agent | gRPC over mutually authenticated TLS (`mTLS`, protocol `hpc.v1`) | Controller authorizes allowlisted node RPCs; Agent enforces local envelope expiry, `boot_id`, monotonicity, and fail-closed allowlist |
| Controller -> OpenPBS (`qsub`, `qstat`, `qdel`, `pbsnodes`, `qmgr`) | Direct process argument arrays preserving submitting user identity | OpenPBS is authoritative for queueing, placement, allocation, and scheduler resource limits |
| PBS Allocation -> Rootless Podman | Per-user `podman` inside scheduler allocation | Host user namespaces + cgroups + scheduler job limits; never rootful Podman or Docker socket |
| Compute Node OS -> Container Workload | `--cap-drop=ALL`, `--security-opt=no-new-privileges`, `--network=none` default | Unprivileged user container bounded to declared project/scratch mounts & digest-pinned image |

---

## 2. Threat Analysis & Required Mitigations

### T1. Credential Handling & Secret Disclosure
- **Threats:** Shared privileged submission accounts masking real user actions; plaintext private keys or enrollment tokens stored in manifests/configs or leaked into telemetry/MCP/job logs.
- **H0 Mitigations:**
  - `ClusterManifest` and `ControllerAgentProtocol` schemas strictly forbid embedded secret keys/passwords (`secret` fields are opaque keystore/OS-store references only).
  - OpenPBS job submissions require explicit `submitting_user` identity (`PerUser` submission policy; shared service submission rejected by schema/policy).
  - Agent enrollment uses short-lived single-use bootstrap tokens (`expires_at`, `consumed_at`), immediately exchanged for rotatable X.509 mTLS certificates tracked by `AgentIdentity` (`cert_sha256`, `revoked_at`).
  - Telemetry/audit/provenance structs separate public diagnostic context from credentials and integrate with `security-manager` secret redaction.

### T2. Replay, Out-of-Order Telemetry & Stale State Attacks
- **Threats:** Replay of captured `ControllerCommand` frames after execution/cancellation; injection of old heartbeats to disguise an offline/compromised node; duplicate `qsub` submission after RPC timeouts.
- **H0 Mitigations:**
  - Every `CommandEnvelope` carries unique `command_id` (UUID), `issued_at`, `expires_at`, and `idempotency_key`; expired (`now >= expires_at`) or already-completed `command_id` / `idempotency_key` envelopes are rejected fail-closed.
  - `Heartbeat` and `TelemetryBatch` require `boot_id` + strictly increasing `sequence_number`; sequence regressions or stale timestamps transition node health to `Stale` / `Unknown` (`is_allocatable = false`).
  - Ambiguous job submissions carry durable `SubmissionIdempotencyKey` (`submission_intent`) requiring scheduler `reconcile` query before retry.

### T3. Privilege Escalation & Container Breakout
- **Threats:** Arbitrary remote command execution via controller-agent RPC; host root compromise via node agent or rootful Podman; unpinned mutable tags (`:latest`) or `--privileged` container escape; unauthorized bind mounts (`/etc`, `/var/run`, `/`).
- **H0 Mitigations:**
  - `AgentRpcMethod` is a closed allowlist (`CollectInventory`, `QueryHealth`, `InspectRuntime`, `PrepareStaging`, `CheckAllocationUsage`, `CleanupOrphanedContainer`). Free-form shell execution is absent from protocol & schema.
  - `RootlessPodmanJobPolicy` requires digest-pinned `@sha256:` image refs, `rootless = true`, `privileged = false`, `cap_drop_all = true`, `no_new_privileges = true`, explicit mount paths checked against traversal/sensitive roots, and `resource_limits <= scheduler_allocation`.
  - Hosts failing rootless Podman prerequisites (userns, subuid/subgid, cgroups, overlay) fail preflight rather than silently falling back to rootful Podman or Docker.

### T4. Controller or Node Agent Compromise
- **Threats:** Compromised agent spoofing another node's metrics or cancelling other nodes' jobs; compromised controller driving unauthorized destructive node commands; stale hostname reassignment hijacking node identity.
- **H0 Mitigations:**
  - Agent identity binds `(cluster_id, node_id, cert_sha256)` cryptographically; hostname is metadata only, never primary identity.
  - Compromised agent revocation (`RevocationRecord`) invalidates its mTLS cert and isolates blast radius: an agent can only report local telemetry and act on allocations verified on its own node, never query other nodes' workloads or cluster secrets.
  - Even a compromised controller cannot issue arbitrary shell commands to agents because agents enforce the closed `AgentRpcMethod` allowlist + local policy bounds.
  - State-changing controller operations emit tamper-evident `AuditEvent` records (`actor`, `operation`, `approval`, `policy_decision`, `correlation_id`, `outcome`).

### T5. Scheduler Authority Bypass & Resource Conflation
- **Threats:** Reporting `requested` resources as `allocated` or `available`; terminating processes via host signals bypassing OpenPBS accounting; diverging Cuprum job state vs `qstat` terminal state.
- **H0 Mitigations:**
  - Typed domain separation (`ResourceQuantityView`): `requested`, `scheduler_allocated`, `observed_used`, `reserved`, `available`, and `unknown` are structurally distinct fields; `unknown` is explicitly typed (`Option` / `Unknown` variant) and never coerced to `0`.
  - `HpcJobState` enforces monotonic transitions (`submitted -> pending -> configuring -> running -> completing -> {completed, failed, cancelled, timeout, node_failed}`), blocking silent backward regression from terminal states without an explicit audited correction event.

---

## 3. Residual Risks Explicitly Tracked for H1–H8

1. Actual mTLS certificate distribution, CRL/OCSP checks, and OS keystore wiring are implemented and adversarial-tested in **H5**.
2. Live `qsub`/`qstat`/`pbsnodes` parser ambiguity and signal/walltime cleanup under real OpenPBS failure injection are qualified in **H2–H4**.
3. Multi-user authorization ACLs and prompt-injection/untrusted-input boundaries for AI/MCP clients are hardened in **H7**.
