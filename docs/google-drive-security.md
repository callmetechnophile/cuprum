# Google Drive Security & Credential Architecture

## Secret Isolation Rules

1. **Zero Secrets in Git:** `CUPRUM_GOOGLE_CLIENT_ID`, client secrets, and user tokens must never be committed to source control, JSON tool registries, YAML configs, or log files.
2. **Rust IPC Never Handles Tokens:** `ensure_no_secret_fields` in `core/rust/crates/cuprum-core/src/drive.rs` actively rejects any IPC request containing `access_token`, `refresh_token`, `client_secret`, `id_token`, or `oauth_token`.
3. **Log Redaction:** `redact_sensitive_text()` strips bearer tokens and credential JSON key/value patterns before errors or diagnostics are printed.

## OS-Backed Per-User Storage & WSL2 DPAPI Bridge

- **Windows 11 Host:** `WindowsDpapiCredentialStore` encrypts tokens using Windows DPAPI (`CryptProtectData` / `DataProtectionScope::CurrentUser`) stored per `(environment, account)` under `D:\Electronics\secrets\tokens\<dev|prod>\<account>.dpapi.bin`.
- **Debian 13 WSL2:** Instead of silently writing plaintext JSON into Debian, `WindowsDpapiCredentialStore` detects `powershell.exe` and bridges encryption/decryption over stdin/stdout directly into Windows DPAPI so encrypted `.dpapi.bin` blobs remain bound to the Windows user account.

## Cross-Account & Cross-Folder Isolation

- `DriveControlStore` enforces active-account ownership per environment: switching from builder A (`alice@example.com`) to builder B (`bob@example.com`) blocks attempts by B to select, overwrite, or sync A's bound `folder_id`.
- `cuprum drive disconnect` clears local active session state; `cuprum drive revoke` calls Google's revocation endpoint (`https://oauth2.googleapis.com/revoke`), deletes local DPAPI blobs, and resets folder validation state in Rust SQLite.
