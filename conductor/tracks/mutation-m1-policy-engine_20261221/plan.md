# Plan: PR #23 (M1) — Mutation Mode Policy and Authorization Engine

- [x] **0. Baseline & Branch Alignment**
  - Squash-merge M0 (`PR #22`) into `main`.
  - Rebase `mutation/m1-policy-engine` cleanly onto `main` preserving `docs/implementation/mutation/m1-policy-engine.md`.

- [x] **1. Implement `cuprum-core::mutation_policy` & SQLite Schema v14**
  - Update `core/rust/crates/cuprum-core/src/migrations.rs` (`CURRENT_SCHEMA_VERSION = 14`) adding `mutation_policy_state`, `mutation_grants`, `mutation_approvals`, `mutation_idempotency`, and append-only `mutation_audit_events` tables.
  - Add `core/rust/crates/cuprum-core/src/mutation_policy.rs` implementing:
    - Modes (`Normal`, `Mutation`, `Restricted`), `ActionRiskLevel` (`ReadOnly`, `ProjectWrite`, `HighRiskRemoteOrDestructive`), `ToolCapabilitySpec`, `MutationDecision`, and fail-closed `evaluate_and_record_mutation(...)` evaluator.
    - Least-privilege grant & revocation management, per-project quota checking, stronger explicit approval checks for destructive/remote/credential/account/cluster mutations, idempotency replay protection, and secret-redacted append-only audit persistence via `security_manager::redact_secrets`.

- [x] **2. Enforce Policy at Daemon Boundary (`ipc-server`) & Wire CLI (`cuprum --mutation`)**
  - Enforce `mutation_policy` checks on mutating IPC endpoints in `ipc-server/src/lib.rs` (e.g., `mutation_mode_status`, `mutation_mode_activate`, `mutation_mode_deactivate`, `mutation_grant_set`, `mutation_grant_revoke`, `mutation_approval_grant`, `mutation_evaluate_action`, plus gating project-scoped tool/cluster mutations without breaking legacy non-project tests).
  - Add `--mutation status|activate|deactivate|restrict` CLI parser & dispatch in `cuprum-cli/src/lib.rs` exposing effective permissions cleanly without credential exposure.

- [x] **3. Add Comprehensive Adversarial & Threat-Model Tests + Documentation**
  - Add `core/rust/crates/cuprum-core/tests/m1_policy_engine_tests.rs` proving: deny-by-default in `normal` and `restricted`, cross-project isolation, capability & risk-level matching, grant revocation, high-risk approval enforcement, idempotency replay handling, secret redaction in audit payloads, and fail-closed behavior if DB/audit is read-only or corrupt.
  - Add `tests/test_mutation_m1_policy.py` exercising compiled `cuprum --mutation` + `cuprumd` over real UDS IPC.
  - Create `docs/security/mutation-mode-policy.md` documenting the threat model, permission/risk matrix, and audit schema.

- [x] **4. Verify Locally, Push & Complete PR #23**
  - Update `conductor/tracks.md` and `plan.md`.
  - Run `cargo fmt --check`, `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`, `cargo test --locked -p cuprum-core -p ipc-server -p cuprum-cli --lib`, `validate_registry.py`, and `pytest`.
  - Mark PR `#23` ready, push `mutation/m1-policy-engine`, verify GitHub CI passes 100%, and squash-merge `#23` into `main` before proceeding to PR `#24` (`M2`).
