# Plan: PR #27 (M5) — Connected Account and Integration Manager

- [x] **0. Baseline & Branch Alignment**
  - Squash-merged M4 (`PR #26`) into `main` (`ec4f59d`).
  - Rebased `mutation/m5-account-integrations` onto `main` preserving `docs/implementation/mutation/m5-account-integrations.md`.

- [x] **1. Implement `cuprum-core::account_integrations` & SQLite Schema v18**
  - Bump `CURRENT_SCHEMA_VERSION = 18` in `core/rust/crates/cuprum-core/src/migrations.rs` adding `connected_accounts` and `connected_account_audit` tables.
  - Create `core/rust/crates/cuprum-core/src/account_integrations.rs` implementing:
    - Provider taxonomy (`GitHub`, `GoogleDrive`, `Nextcloud`, `Linear`, `Slack`), auth flow specs (`OAuthPkce`, `OAuthDevice`, `ScopedToken`), PKCE S256 challenge helper, and per-provider least-privilege scope checks.
    - Encrypted credential lifecycle via `security_manager::MasterKeyStore` (`add_connected_account`, `list_connected_accounts`, `validate_connected_account`, `reauthenticate_connected_account`, `replace_connected_credential`, `select_default_connected_account`, `disconnect_connected_account`).
    - Explicit M1-gated GitHub publish preflight & confirmation (`preflight_github_publish`, `execute_github_publish`) verifying connected account, `repo`/`write` scopes, owner/repo, visibility, branch, explicit confirmation, and M1 `HighImpact` approval.
    - M2 graph reference sync storing ONLY non-secret account IDs, labels, and provider relationships.
  - Wire M5 exports and `CuprumEngine` methods cleanly in `cuprum-core/src/lib.rs`.

- [x] **2. Wire IPC (`ipc-server`) & CLI (`cuprum --connected --acc ls|edit`)**
  - Add IPC RPCs in `ipc-server/src/lib.rs`: `connected_acc_list`, `connected_acc_add`, `connected_acc_validate`, `connected_acc_reauth`, `connected_acc_replace`, `connected_acc_select_default`, `connected_acc_disconnect`, `connected_acc_github_publish`, `connected_acc_sync_graph`.
  - Add `parse_connected_cli_args` in `cuprum-cli/src/lib.rs` handling `--connected --acc ls`, interactive & scripted `--connected --acc edit`, and `--connected github-publish`, plus `usage_text()` and unit tests.

- [x] **3. Add Comprehensive Security, Scope & Lifecycle Tests + Docs**
  - Add `core/rust/crates/cuprum-core/tests/m5_account_integrations_tests.rs` verifying connection, expiry, reauth, scope insufficiency, account switching, disconnect, GitHub publish confirmation & M1 enforcement, unsupported providers, and zero secrets in DB JSON/M2 graph/logs.
  - Add `tests/test_mutation_m5_accounts.py` verifying compiled `cuprum --connected --acc ls|edit` over UDS IPC.
  - Create `docs/architecture/connected-accounts.md`.

- [x] **4. Verify Locally, Push & Complete PR #27**
  - Update `conductor/tracks.md` and `plan.md`.
  - Run `cargo fmt --check`, `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`, `cargo test --locked -p cuprum-core -p ipc-server -p cuprum-cli --lib`, `validate_registry.py`, and `pytest`.
  - Mark PR `#27` ready, push `mutation/m5-account-integrations`, verify 15/15 GitHub CI checks pass, and squash-merge `#27` into `main` before proceeding to PR `#28` (`M6`).
