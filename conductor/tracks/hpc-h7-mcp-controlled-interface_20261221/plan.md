# Plan: PR #19 (H7) — MCP Read-Only Interface and Authorized Mutations

- [x] **0. Baseline & Branch Alignment**
  - Squash-merge H6 (`PR #18`, `983b469`) into `main`.
  - Recreate `hpc/h7-mcp-controlled-interface-v2` cleanly onto `main` preserving `docs/implementation/hpc/h7-mcp-controlled-interface-v2.md`.

- [x] **1. Implement `hpc-control-plane::mcp` Authorization, Policy, Redaction & Tool Handlers**
  - Add `core/rust/crates/hpc-control-plane/src/mcp.rs` implementing:
    - Versioned MCP stdio JSON-RPC 2.0 server (`initialize`, `tools/list`, `tools/call`) with strict input schemas and bounded (`64 KiB`) + `security_manager::redact_secrets`-sanitized outputs.
    - Persistent authorization store (`mcp_clients`, `mcp_quotas`, `mcp_audit_events`) in controller SQLite supporting read-only vs. mutation scopes, client revocation, per-user quotas, explicit approval verification, and `SubmissionIdempotencyKey` replay protection.
    - All 11 read-only inspection tools plus `estimate_workload_requirements`, `validate_workload_request`, `submit_workload`, and `cancel_workload` backed by `ControllerStore`, `AccountingLedger`, `SchedulerAdapter`, and `RegistryEngine`.
    - Explicit rejection of raw shell execution, privileged Podman policies, unpinned images, forbidden host mounts, unauthorized/revoked actors, missing approvals, and quota violations (all recorded in `mcp_audit_events`).

- [x] **2. Add Dedicated `cuprum_mcp` Binary & CLI Subcommand (`cuprum hpc mcp`)**
  - Add `[[bin]] name = "cuprum_mcp"` in `hpc-control-plane` and `cuprum hpc mcp [--db <path>] [--cluster-id <uuid>] [--client-id <id>] [--actor <user>] [--scope read_only|submit|admin]` stdio entrypoint in `cuprum-cli`.
  - Reuse existing crates (`security-manager`, `registry-engine`, `scheduler-engine`, `hpc-contracts`, `hpc-control-plane`) without duplicating logic or adding heavy dependencies.

- [x] **3. Add Comprehensive Rust & Two-Client Python Adversarial Verification**
  - Add `core/rust/crates/hpc-control-plane/tests/h7_mcp_server_tests.rs` testing read-only inspection, two-client compatibility behavior, secret redaction, output truncation bounds, read-only caller rejected from mutation, revoked client rejection, missing approval rejection, quota exceeded rejection, unpinned image/host mount rejection, idempotent submit/cancel through mock/pinned OpenPBS adapter, and SQLite audit trail persistence.
  - Add `tests/test_hpc_h7_mcp.py` exercising the compiled `cuprum_mcp` / `cuprum hpc mcp` binary over real stdio pipes from **two independent Python MCP client implementations** (`StdioMcpClient` + independent `MinimalJsonRpcMcpClient`) plus adversarial rejection cases.

- [x] **4. Add Documentation, Verify Locally & Push PR #19**
  - Document MCP deployment, scopes, quotas, redaction, output bounds, and audit trail in `docs/architecture/hpc-mcp-interface.md`.
  - Update `conductor/tracks.md` and `plan.md`.
  - Run `cargo fmt --check`, `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`, `cargo test --locked -p hpc-control-plane -p cuprum-cli --lib`, `validate_registry.py`, and `pytest`.
  - Retarget PR `#19` to `main`, mark ready, push `hpc/h7-mcp-controlled-interface-v2`, verify GitHub Actions CI passes 100%, and squash-merge `#19` before moving to PR `#20` (`H8`).
