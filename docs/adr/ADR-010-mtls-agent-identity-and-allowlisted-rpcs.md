# ADR-010: Cryptographic Agent Identity, mTLS Lifecycle & Allowlisted RPC Surface

- **Status:** Accepted (H0 Baseline)
- **Date:** 2026-12-21
- **Context:** [docs/architecture/hpc-control-plane.md](../architecture/hpc-control-plane.md) Section 3.3 & Section 5.2

## Decision

1. **Cryptographic Node & Agent Identity:**
   - Node primary keys are cluster-scoped UUIDs (`node_id`) paired with cryptographic X.509 certificate fingerprints (`cert_sha256`), never bare mutable hostnames alone.
   - Enrollment requires a short-lived, single-use administrator-issued bootstrap token (`EnrollmentRequest`) bound to a `cluster_id` and expected node identity.
   - Certificates support scheduled rotation (`RotationRequest`) and immediate controller-side revocation (`RevocationRecord`), rejected fail-closed at mTLS handshake and application envelope checks.
2. **Versioned Protocol & Fail-Closed Negotiation:**
   - Protocol identifier is fixed at `hpc.v1`. Incompatible protocol major versions are rejected fail-closed for all mutating/control RPCs.
3. **Allowlisted RPCs & Replay Protection:**
   - Controller -> Agent commands are restricted strictly to an allowlisted `AgentRpcMethod` enum (`CollectInventory`, `QueryHealth`, `InspectRuntime`, `PrepareStaging`, `CheckAllocationUsage`, `CleanupOrphanedContainer`). Arbitrary shell commands or generic command strings are unrepresentable in the schema and rejected.
   - Every command carries unique `command_id` (UUID), `issued_at`, `expires_at`, and `idempotency_key`. Replayed or expired envelopes fail closed and record an `AuditEvent`.
   - Heartbeats and telemetry batches carry strictly monotonic `sequence_number` values per `(agent_id, boot_id)` to detect tampering or gaps.

## Consequences

- Eliminates arbitrary remote-execution blast radius if an agent credential or controller RPC caller is compromised.
- Prevents stale or replayed control commands from affecting compute nodes after reboot or network partition.
