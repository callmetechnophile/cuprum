# Specification — Google Drive ADC Authentication (`--mode adc`)

## 1. Objective
Enable user-owned Google Drive authentication and operations (`cuprum auth login --mode adc`, `cuprum drive auth --mode adc`, `connect`, `initialize`, `list`, `sync`) using Google Cloud Application Default Credentials (`gcloud_adc`), matching Cuprum's existing `--mode adc` Colab integration without requiring a custom unverified GCP OAuth Consent Screen app.

## 2. Security & Privacy Requirements
- **Zero Repo Secrets or PII:** No real user email addresses, Google subject IDs, API keys, OAuth client secrets, or tokens may ever be committed to Git, tests, specs, plans, or reports.
- **Explicit Account Binding:** ADC authentication must verify OIDC identity (`oauth2/v3/userinfo`: `email`, `sub`, `email_verified=true`) and reject any account mismatch against `--account` / `--email` or active SQLite identity (`Cross-account operation blocked`).
- **Explicit Scope Verification:** For Google Drive ADC auth, verify via Google `tokeninfo` that the live ADC token includes `https://www.googleapis.com/auth/drive` or `https://www.googleapis.com/auth/drive.file`. Reject missing Drive scopes with actionable instructions (`gcloud auth application-default login --scopes=...`) without leaking secrets or hardcoding personal emails.
- **No Secret Duplication:** Keep `gcloud` ADC credentials inside the OS user's local `~/.config/gcloud/application_default_credentials.json`; load short-lived bearer tokens dynamically via `google.auth.default()` rather than writing refresh tokens or access tokens into Cuprum SQLite, YAML, or logs.
- **Preserve Existing Security Controls:** `anyone_with_link_editor` folder protection (`--allow-public-link`), non-folder/trashed checks, workspace path containment, secret redaction, and Rust-authoritative SQLite/retry enforcement remain intact.

## 3. Functional Interfaces
- **CLI (`cuprum-cli`):**
  - `cuprum auth login --email <email> [--mode <oauth2|adc>]` passes `auth_mode` to `google_oauth.authenticate`.
  - `cuprum drive auth [--account <email>] [--mode <oauth2|adc>]` delegates to `google_oauth.authenticate` with `scope_profile: "drive"`.
- **Rust Core (`cuprum-core`):**
  - `invoke_external_service` propagates `"auth_mode": "adc"` for `google_drive` and `google_oauth` (`account_status`, `refresh`) when the active SQLite account has `credential_store_backend == "gcloud_adc"` (unless `auth_mode` is explicitly overridden).
- **Python External Adapter (`adapters/external_adapter.py`):**
  - Supports `auth_mode == "adc"` for `google_oauth` (`authenticate`, `account_status`, `refresh`) and `google_drive` (`validate_folder`, `initialize_folder`, `list_files`, `sync_bidirectional`, `upload_admin_config`, `download_admin_config`) via an in-memory `_AdcCredentialStore` wrapper.
  - Rejects `open_picker` in `adc` mode when Picker client config is absent or broad `drive` scope is active, guiding the user to `cuprum drive connect <folder_url>`.
