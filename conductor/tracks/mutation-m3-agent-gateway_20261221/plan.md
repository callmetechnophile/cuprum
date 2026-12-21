# Plan: PR #25 (M3) — Provider-Neutral Agent Gateway & Context Interface

- [x] **0. Baseline & Branch Alignment**
  - Squash-merged M2 (`PR #24`) into `main` (`ddc2569`).
  - Rebased `mutation/m3-agent-gateway` onto `main` preserving `docs/implementation/mutation/m3-agent-gateway.md`.

- [x] **1. Implement `cuprum-core::agent_gateway` & SQLite Schema v16**
  - Bump `CURRENT_SCHEMA_VERSION = 16` in `core/rust/crates/cuprum-core/src/migrations.rs` adding `agent_credentials`, `agent_preferences`, `agent_sessions`, and `agent_provenance_log` tables.
  - Add `ureq.workspace = true` (already in workspace lockfile) if HTTP transport is enabled in `cuprum-core/Cargo.toml` (check `Cargo.lock` compatibility first).
  - Create `core/rust/crates/cuprum-core/src/agent_gateway.rs` implementing:
    - Provider-neutral contracts (`AgentProviderAdapter`, `ProviderKind`, `ModelCapabilities`, `AgentSessionRecord`, `TypedAgentToolCall`, `AgentGatewayResponse`, `TokenCostMetadata`, `CancellationToken`).
    - Encrypted credential vault operations (`add`, `validate`, `select`, `rotate`, `revoke`, masked `list`) using `security_manager::MasterKeyStore` + AES-256-GCM + AAD.
    - Per-user & per-project provider/model selection and policy restriction checks.
    - M2 ACL-filtered project context assembly + M1 policy-gated typed tool-call dispatch (rejecting arbitrary shell/root and unauthorized cross-project context).
    - Bounded retry/backoff, timeout, cancellation, malformed output rejection, and scrubbed provenance logging (`agent_provenance_log` + M2 graph node/edge recording).
  - Wire exports & `CuprumEngine` M3 methods cleanly in `cuprum-core/src/lib.rs`.

- [x] **2. Wire IPC (`ipc-server`) & CLI (`cuprum agent ...`)**
  - Add IPC operations in `ipc-server/src/lib.rs`: `agent_credential_add`, `agent_credential_list`, `agent_credential_validate`, `agent_credential_rotate`, `agent_credential_revoke`, `agent_preference_set`, `agent_preference_get`, `agent_session_create`, `agent_session_invoke`, `agent_session_cancel`, `agent_session_logs` (always masking credentials and rejecting secret fields).
  - Add `cuprum agent creds|select|session|invoke|cancel|logs` parser & dispatch in `cuprum-cli/src/lib.rs`, update `usage_text()`, and add parser unit tests.

- [x] **3. Add Security, Failure-Mode & E2E Tests + Documentation**
  - Add `core/rust/crates/cuprum-core/tests/m3_agent_gateway_tests.rs` testing: AES-256-GCM secret encryption/rotation/revocation/masking, M2 cross-project context isolation, M1 tool-call authorization & forbidden shell rejection, and mock provider simulation of timeouts, HTTP 429 rate limits, malformed JSON responses, and mid-flight cancellation.
  - Add `tests/test_mutation_m3_agents.py` exercising compiled `cuprum agent` CLI + `cuprumd` over UDS IPC (ensuring zero plaintext API keys ever appear in SQLite rows, CLI JSON, or M2 graph nodes).
  - Create `docs/architecture/agent-gateway.md` documenting provider data handling, encryption boundaries, policy enforcement, and user API billing responsibility.

- [x] **4. Verify Locally, Push & Complete PR #25**
  - Update `conductor/tracks.md` and `plan.md`.
  - Run `cargo fmt --check`, `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`, `cargo test --locked -p cuprum-core -p ipc-server -p cuprum-cli --lib`, `validate_registry.py`, and `pytest`.
  - Mark PR `#25` ready, push `mutation/m3-agent-gateway`, verify 15/15 GitHub CI checks pass, and squash-merge `#25` into `main` before proceeding to PR `#26` (`M4`).
