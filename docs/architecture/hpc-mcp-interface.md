# HPC Model Context Protocol (MCP) Controlled Interface (`H7`)

**Status:** Implemented (`H7`)  
**Specification Baseline:** `docs/architecture/hpc-control-plane.md` (§7)  
**Implementation:** `core/rust/crates/hpc-control-plane/src/mcp.rs`, `cuprum_mcp` binary, `cuprum hpc mcp`

## 1. Deployment & Framing

- **Local / Stdio MCP Server:** `cuprum_mcp --db <sqlite_path> --cluster-id <uuid> --client-id <uuid> [--registry <json>] [--mock-openpbs]` or `cuprum hpc mcp ...`.
- Interoperates cleanly with independent MCP clients by supporting both:
  1. Newline-delimited JSON-RPC 2.0 (`\n`-framed)
  2. LSP-style `Content-Length: <N>\r\n\r\n` stdio framing

## 2. Read-Only vs. Authorized Mutation Separation

| Tool Class | Tools | Required Scope | Extra Gates |
|---|---|---|---|
| Read-Only Inspection | `list_clusters`, `list_nodes`, `get_node_resources`, `get_cluster_capacity`, `list_queues`, `list_jobs`, `get_job_status`, `get_job_allocation`, `get_resource_utilization`, `search_engineering_tools`, `get_execution_provenance` | `read_only`, `submit`, or `admin` | Client not revoked, cluster ACL |
| Dry-Run Planning | `estimate_workload_requirements`, `validate_workload_request` | `read_only`, `submit`, or `admin` | Quotas, digest pin, rootless Podman policy |
| State-Changing Mutation | `submit_workload`, `cancel_workload` | `submit` or `admin` (`read_only` rejected) | Cluster ACL, non-root actor, per-user quota, explicit single-use `approval_id`, `SubmissionIdempotencyKey`, OpenPBS adapter, SQLite `audit_events` |

## 3. AI Safety & Fail-Closed Boundaries

- **No raw shell, no root, no privileged Podman:** Unallowlisted tools (e.g. `bash`, `shell`) are rejected with `-32601` and audited. Rootless Podman (`cap_drop_all`, `no_new_privileges`, pinned `sha256:` digest, forbidden `/etc`/`/proc`/`/var/run/docker.sock` mount checks) is mandatory.
- **Secret Redaction & Output Bounding:** Every tool response passes through `security_manager::redact_secrets` + PEM private key filtering and is bounded to `MAX_MCP_TOOL_OUTPUT_BYTES` (64 KiB).
- **Client Revocation:** Revoking an `mcp_clients` entry takes effect immediately on the next `tools/call`.
