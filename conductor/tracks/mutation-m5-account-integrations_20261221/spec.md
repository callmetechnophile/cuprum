# Spec: PR #27 (M5) — Connected Account and Integration Manager

## Source Contract
- `docs/implementation/mutation/m5-account-integrations.md`
- Dependencies: M0 (`projects`), M1 (`mutation_policy`), M2 (`graph_context` references only — NEVER OAuth tokens/secrets in graph properties), `security_manager::MasterKeyStore`, and existing Google Drive / Colab / GitHub adapters.

## Requirements
1. **Unified Connected Account & Provider Abstraction (`cuprum-core::account_integrations`)**
   - Support concrete provider categories cleanly:
     - `github` (`IntegrationCategory::GitHub`)
     - `google_drive` & `nextcloud` (`IntegrationCategory::CloudDrive`)
     - `linear` & `slack` (`IntegrationCategory::Collaboration`)
   - Explicit auth flow metadata (`oauth_pkce`, `oauth_device`, `scoped_api_token`) with PKCE verifier/challenge helpers (`sha256` S256), least-privilege scope enforcement, expiry tracking, validation timestamps, and per-user + per-provider default selection.
   - Store encrypted credentials ONLY via `security_manager::MasterKeyStore` (`AES-256-GCM` + actor/provider AAD) in SQLite v18 (`connected_accounts`, `connected_account_audit`), never returning secrets in CLI/IPC JSON and storing only scrubbed account references (`GraphEntityKind::User` / `Event` / `Decision`) in M2 graph.
2. **Scoped Operations & M1-Gated GitHub Publish Flow**
   - Verify active status, non-expired credential, and required least-privilege scopes before any drive, collaboration, or GitHub publish operation.
   - Require M1 `evaluate_and_record_mutation` (`remote:publish`, `HighImpact`, explicit `--confirm` / single-use approval ID) on every write/publish action.
   - GitHub publish preflight must verify account connection, repository access (`repo` scope / owner+name), target visibility (`public`/`private`), target branch, and explicit confirmation (`confirmed: true`) before publishing — never auto-publishing silently or conflating accounts.
3. **CLI & IPC Contract**
   - `cuprum --connected --acc ls [--provider <p>]` — list connected accounts, provider, label, scopes, status, expiry, default flag, and last validation (zero secrets).
   - `cuprum --connected --acc edit` — non-interactive flag mode (`--action add|reauth|replace|default|disconnect --provider <p> ...`) AND interactive terminal stdin prompt flow for add, reauthenticate, replace credential, select default, or disconnect, plus `--confirm` publish preflight (`cuprum --connected github-publish ... --confirm`).
   - Expose typed IPC endpoints (`connected_acc_list`, `connected_acc_add`, `connected_acc_reauth`, `connected_acc_replace`, `connected_acc_select_default`, `connected_acc_disconnect`, `connected_acc_preflight_github`, `connected_acc_sync_graph`).
4. **Tests & Documentation**
   - Comprehensive tests (`m5_account_integrations_tests.rs`) covering PKCE/OAuth/token add, validation, expiry, reauth, scope insufficiency, account switching, disconnect, M1 GitHub publish confirmation & approval enforcement, zero secrets in M2 graph & audit, and unsupported providers.
   - E2E tests (`tests/test_mutation_m5_accounts.py`) + `docs/architecture/connected-accounts.md`.
