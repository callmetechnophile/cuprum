# Implementation Plan — Google Drive ADC Authentication (`--mode adc`)

## Phase 1 — Python External Adapter (`adapters/external_adapter.py`)
- [x] 1. Generalize `_verify_google_adc_identity()` and add `_load_google_adc_token_bundle()` to validate OIDC `userinfo`, query `https://oauth2.googleapis.com/tokeninfo` for actual granted scopes, verify Drive scope (`drive` or `drive.file`) when authenticating for Drive/OAuth, and enforce strict account lock (`email` / `sub`).
- [x] 2. Add an ephemeral `_AdcCredentialStore` wrapper (backed by live `google.auth.default()` refresh) and use it in `google_oauth` (`authenticate`, `account_status`, `refresh`) and `google_drive` when `auth_mode == "adc"`.
- [x] 3. Provide clear error guidance on `google_drive.open_picker` when running in `adc` mode without a Picker-capable OAuth client.

## Phase 2 — Rust Core & CLI (`cuprum-core`, `cuprum-cli`)
- [x] 4. Update `core/rust/crates/cuprum-core/src/lib.rs::invoke_external_service` so `google_drive` and `google_oauth` (`account_status`, `refresh`) inherit `"auth_mode": "adc"` when the active SQLite account uses `credential_store_backend == "gcloud_adc"`.
- [x] 5. Update `core/rust/crates/cuprum-cli/src/lib.rs` to forward `--mode <oauth2|adc>` in `cuprum auth login` and implement `cuprum drive auth [--account <email>] [--mode <oauth2|adc>]`.

## Phase 3 — Verification, Privacy Check & Local Runtime Sync
- [x] 6. Add Python unit/integration tests in `interfaces/python/tests/test_drive_bidirectional_and_oauth.py` and Rust tests in `cuprum-core` / `cuprum-cli`.
- [x] 7. Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`, targeted/workspace `cargo test`, `pytest`, and verify zero personal emails or secrets in `git diff`.
- [x] 8. Rebuild/install local `cuprum`/`cuprumd` binaries, restart `cuprumd.service`, sync updated adapters to `/mnt/d/Electronics/`, and provide the exact `gcloud auth application-default login` command for live Drive folder connection on this machine only.
