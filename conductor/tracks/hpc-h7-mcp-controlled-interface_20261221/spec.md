# Spec: PR #19 (H7) — MCP Read-Only Interface and Authorized Mutations

**Track:** `hpc-h7-mcp-controlled-interface_20261221`  
**PR / Branch:** `#19` / `hpc/h7-mcp-controlled-interface-v2` (rebased onto `main`)  
**Request Doc:** `docs/implementation/hpc/h7-mcp-controlled-interface-v2.md`  
**Architecture Baseline:** `docs/architecture/hpc-control-plane.md` (§7)

## Goal
Implement a typed, stdio JSON-RPC Model Context Protocol (MCP) server for Cuprum HPC exposing:
1. **Read-only inspection tools** first (`list_clusters`, `list_nodes`, `get_node_resources`, `get_cluster_capacity`, `list_queues`, `list_jobs`, `get_job_status`, `get_job_allocation`, `get_resource_utilization`, `search_engineering_tools`, `get_execution_provenance`).
2. **State-changing / mutation tools** (`estimate_workload_requirements`, `validate_workload_request`, `submit_workload`, `cancel_workload`) gated strictly behind separate read vs. mutation permissions, actor identity & cluster ACLs, per-user resource quotas, `HpcWorkloadContract` + `RootlessPodmanJobPolicy` validation, `SubmissionIdempotencyKey` replay protection, explicit approval records, and immutable SQLite audit logging.

## Acceptance Criteria
1. **Separation of Read vs. Mutation Permissions:** Read-only actors can invoke read tools (`list_*`, `get_*`, `search_*`, `estimate_*`, `validate_*`) while any mutation (`submit_workload`, `cancel_workload`) invoked by a read-only or revoked client fails closed with JSON-RPC authorization error and audit log entry.
2. **Policy, Quota, ACL & Idempotency Enforcement:** `submit_workload` and `cancel_workload` validate actor identity, cluster ACLs, per-user CPU/memory/GPU/concurrent-job quotas, digest-pinned `image_digest`, explicit approval token/flag, and `SubmissionIdempotencyKey` replay protection against the OpenPBS adapter (`SchedulerAdapter`).
3. **Zero Shell / Root / Secret Exposure:** No raw shell tool, no privileged Podman option, secret redaction via `security_manager::redact_secrets`, and deterministic byte-bounded outputs (`MAX_MCP_TOOL_OUTPUT_BYTES`) across all tool responses.
4. **Two Independent MCP Clients Tested:** Qualified in Python (`tests/test_hpc_h7_mcp.py`) using two independent MCP stdio JSON-RPC clients (strict schema/initialize-handshake client + subprocess line-framed client) plus adversarial Rust & Python tests (revoked token, missing approval, quota exceeded, unpinned image tag, traversal mount, read-only caller attempting `submit_workload`).

## Constraints
- OpenPBS remains authoritative (`SchedulerAdapter`); MCP submits to/cancels via `OpenPbsAdapter` (or configured test adapter) and never schedules independently.
- Preserve existing workstation UDS IPC (`cuprumd`) and existing CLI commands.
- Fail closed when prerequisites, policy, or authorization fail.
