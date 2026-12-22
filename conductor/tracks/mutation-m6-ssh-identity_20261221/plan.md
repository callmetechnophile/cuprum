# Plan: PR #28 (M6) — SSH Identity, User Mapping, and Remote Sessions

- [x] **0. Baseline & Branch Alignment**
  - Squash-merged M5 (`PR #27`) into `main` (`7f2d01f`).
  - Rebased `mutation/m6-ssh-identity` onto `main` preserving `docs/implementation/mutation/m6-ssh-identity.md`.

- [x] **1. Implement `cuprum-core::ssh_identity` & SQLite Schema v19**
  - Bump `CURRENT_SCHEMA_VERSION = 19` in `core/rust/crates/cuprum-core/src/migrations.rs` adding `cuprum_identities`, `ssh_host_profiles`, `ssh_user_mappings`, `ssh_remote_sessions`, and `ssh_audit_events`.
  - Create `core/rust/crates/cuprum-core/src/ssh_identity.rs` implementing:
    - Immutable `cuprum_user_id` + unique username creation, revocation, expiry checks.
    - SSH host profile management with pinned SHA-256 host-key trust policy (`StrictPinned`, rejecting mismatches/unknown keys without silent TOFU).
    - Host-scoped OS/cluster user mapping enforcing non-root defaults, no username-derived secrets, per-user non-shared credentials, host allowlists, and M0 project membership.
    - Versioned remote session lifecycle (`create`, `status`, `attach`, `detach`, `terminate`, `expire_stale`) bound to immutable `cuprum_user_id`, `project_id`, `remote_workdir`, `audit_correlation_id`, M1 capability allowlist, and M2 provenance sync.
  - Wire exports & `CuprumEngine` M6 wrappers in `cuprum-core/src/lib.rs`.

- [x] **2. Wire IPC (`ipc-server`) & CLI (`cuprum --ssh`, `--project o <p> --ssh <host>`)**
  - Add IPC operations in `ipc-server/src/lib.rs`: `ssh_identity_register`, `ssh_identity_revoke`, `ssh_profile_register`, `ssh_mapping_set`, `ssh_session_open`, `ssh_session_status`, `ssh_session_attach`, `ssh_session_detach`, `ssh_session_terminate`, `ssh_session_cleanup`, `ssh_audit_list`.
  - Update `parse_project_cli_args` / add `parse_ssh_cli_args` in `cuprum-cli/src/lib.rs` to handle BOTH standalone `cuprum --ssh <profile> [--user <u>]` AND combined `cuprum --project o <project> --ssh <profile> [--user <u>]`, update `usage_text()`, and add parser unit tests without breaking existing M0 `--project` tests.

- [x] **3. Add Security/Adversarial Tests & Architecture Doc**
  - Add `core/rust/crates/cuprum-core/tests/m6_ssh_identity_tests.rs` testing host-key mismatch, expired/revoked identities, unauthorized mappings, root rejection, option-injection rejection, session expiry/cleanup, immutable user ID audit records, and SSH vs OpenPBS distinction.
  - Add `tests/test_mutation_m6_ssh.py` verifying compiled `cuprum --ssh` and `cuprum --project o <name> --ssh <profile>` over UDS IPC.
  - Create `docs/architecture/ssh-identity-sessions.md`.

- [x] **4. Verify Locally, Push & Complete PR #28**
  - Update `conductor/tracks.md` and `plan.md`.
  - Run `cargo fmt --check`, `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`, `cargo test --locked -p cuprum-core -p ipc-server -p cuprum-cli --lib`, `validate_registry.py`, and `pytest`.
  - Mark PR `#28` ready, push `mutation/m6-ssh-identity`, verify 15/15 GitHub CI checks pass, and squash-merge `#28` into `main` before proceeding to PR `#29` (`M7`).
