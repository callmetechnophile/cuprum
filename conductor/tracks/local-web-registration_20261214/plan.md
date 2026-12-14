# Implementation Plan: Cuprum Local Web Registration & Encrypted `admin.json`

**Track ID:** `local-web-registration_20261214`
**Spec:** [spec.md](file:///d:/cuprum/conductor/tracks/local-web-registration_20261214/spec.md)
**Created:** 2026-12-14
**Status:** [x] Complete (All 5 Phases Verified Across Windows 11 & Debian 13.5 WSL2)

---

## Phase 1: AES-256-GCM Credential Encryption & OS Key Management (`security-manager` + `cuprum-core`)

### Tasks
- [x] Task 1.1: Add `ring = "0.17"`, `zeroize = "1.9"`, and `base64 = "0.22"` (already locked in `core/rust/Cargo.lock`) to `security-manager/Cargo.toml` and `windows-sys` DPAPI bindings where compiled on Windows.
- [x] Task 1.2: Implement `security-manager::crypto` with `EncryptedCredential` (v`1.0.0`, `AES-256-GCM`, 96-bit random nonce, 128-bit detached auth tag, Base64 fields, `key_reference`, AAD binding) and `Zeroizing<[u8; 32]>` protected key buffers.
- [x] Task 1.3: Implement `MasterKeyProvider` supporting per-OS-user Windows DPAPI (`CryptProtectData`/`CryptUnprotectData` on Windows, stdin/stdout PowerShell DPAPI bridge on WSL2 Debian), Linux D-Bus Secret Service (`secret-tool`), explicit opt-in test keystore for unit/adversarial tests, key rotation, and explicit offline key recovery export/import.
- [x] Task 1.4: Extend `security_manager::redact_secrets` for arbitrary registered API keys, encrypted `key_reference` envelopes, and third-party tokens.

### Verification
- [x] Rust unit tests verifying valid encrypt/decrypt, modified ciphertext/nonce/tag rejection, wrong/missing master key rejection, key rotation preserving readability, cross-OS-user denial, simulated cross-device recovery gating, unavailable keystore error, and redaction.

---

## Phase 2: Authoritative `admin.json` Schema, Validators & Lifecycle (`registry/schema/admin.schema.json` + `cuprum-core`)

### Tasks
- [x] Task 2.1: Create JSON Schema Draft 2020-12 file `registry/schema/admin.schema.json` (`schema_version: "1.0.0"`) with strict `additionalProperties` / field patterns and encrypted credential schema.
- [x] Task 2.2: Add SQLite schema migration v6 in `cuprum-core/src/migrations.rs` (`admin_profiles` metadata, sync status, backup SHA-256, username uniqueness index per OS user).
- [x] Task 2.3: Implement `cuprum-core::admin_config` covering per-user paths (`%LOCALAPPDATA%\Cuprum\config\admin.json` / `$XDG_CONFIG_HOME/cuprum/config/admin.json`), profile/DOB/image magic-byte validators (`PNG`/`JPEG`/`WebP` <= 2 MiB), Draft 2020-12 structural validator in Rust, atomic write + `admin.json.bak` recovery, and privacy-filtered `build_drive_sync_payload`.
- [x] Task 2.4: Integrate full lifecycle operations into `CuprumEngine` (`cuprum-core/src/lib.rs`) including registration status check, profile edit, username/email change (invalidating `authentication_status` to `reverification_required` until OAuth re-verified), Drive folder swap, logo swap, corrupted `admin.json` repair, Drive retry, and deletion.

### Verification
- [x] Rust unit tests for schema validation, calendar DOB & future-date rejection, malicious image signature/oversize rejection, atomic rollback/backup recovery, cross-user path isolation, privacy filtering (`date_of_birth` / `profile_logo`), and zero tokens/master-keys in `admin.json`.

---

## Phase 3: Google Drive Root `admin.json` Adapter & IPC Operations (`adapters/`, `ipc-server`, `cuprum-cli`)

### Tasks
- [x] Task 3.1: Extend `adapters/google-drive/google_drive_v3.py` and `adapters/external_adapter.py` with `upload_admin_config` (uploading ONLY privacy-filtered encrypted `admin.json` directly into `<folder_id>/admin.json` using ID-preserving update + SHA-256 verification) and `download_admin_config` (for recovery/conflict check), rejecting any token/master-key fields pre-upload.
- [x] Task 3.2: Add IPC operations to `ipc-server` (`registration_status`, `profile_show`, `profile_edit`, `profile_delete`, `config_show`, `config_validate`, `registration_repair`, `credentials_status`, `credentials_rotate_key`) enforcing peer UID / Windows Pipe SID checks and redacted responses.
- [x] Task 3.3: Add Rust CLI commands in `cuprum-cli` (`register`, `profile`, `config show`, `config validate`, `registration repair`, `credentials status|rotate-key`) plus first-run auto-launch behavior that triggers browser registration cleanly when unregistered and never re-prompts once completed.

### Verification
- [x] Python loopback HTTP tests + Rust CLI/IPC tests verifying privacy-filtered Drive `admin.json` upload/update/failure handling, secret rejection, and CLI commands (`cuprum profile`, `cuprum config show`, `cuprum config validate`, `cuprum registration repair`).

---

## Phase 4: Local Web Registration Server (`127.0.0.1:5204`) & Dark Engineering UI (`crates/registration-server`)

### Tasks
- [x] Task 4.1: Scaffold `crates/registration-server` (added to workspace `core/rust/Cargo.toml`) implementing a pure-Rust `tokio` HTTP/1.1 server strictly bound to `127.0.0.1:5204` (`SO_REUSEPORT` off, explicit conflict reporting without fallback port selection).
- [x] Task 4.2: Implement HTTP security middleware: `Host` & `Origin` enforcement, short-lived session TTL, single-session `X-Cuprum-CSRF` token, pre-read body size caps (`413`), sliding-window rate limiting (`429`), strict CSP / no-store headers, and clean shutdown on submit or cancel.
- [x] Task 4.3: Implement REST endpoints (`/`, `/api/status`, `/api/validate-field`, `/api/upload-logo`, `/api/logo-preview`, `/api/google/test-config`, `/api/google/oauth/start`, `/api/google/oauth/status`, `/api/google/picker`, `/api/google/folder/verify`, `/api/registration/submit`, `/api/registration/retry-sync`, `/api/registration/cancel`).
- [x] Task 4.4: Build and embed the dark technical registration web application (`crates/registration-server/assets/index.html` / embedded modules) featuring:
  - Header `CUPRUM` and exact statement `ALL YOUR DATA WILL BE STORED IN YOUR DEVICE AND DRIVE ONLY`
  - Accessible custom calendar picker (month/year navigation, future rejection, collection explanation & privacy notice)
  - Optional PNG/JPEG/WebP logo upload + preview
  - Separated Section B Google OAuth Client ID, Drive API config, Picker API key, and Picker Project Number fields with Test Connection & OAuth sign-in
  - Section C Drive Folder Link verification & explicit confirmation step
  - Section D Storage/Sync overview & consent toggles + completion/retry screen.

### Verification
- [x] Live Rust HTTP server integration tests on `127.0.0.1:5204` (bind isolation, port conflict refusal, session expiry, CSRF failure, foreign origin rejection, oversized body rejection, malicious upload rejection, cancel leaving no profile, full mocked OAuth + Drive end-to-end registration + auto-shutdown).

---

## Phase 5: End-to-End Security Suite, Documentation & Cross-Platform Validation

### Tasks
- [x] Task 5.1: Add all 18 mandatory registration security tests + 7 mandatory encryption security tests across `core/rust` and `tests/security/test_local_web_registration_security.py`.
- [x] Task 5.2: Update `docs/architecture/security-model.md`, `docs/google-oauth-setup.md`, and `.github/workflows/ci.yml` if needed so `registration-server` and new security tests run in CI.
- [x] Task 5.3: Run full `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, and `pytest -ra tests interfaces/python/tests` on BOTH **Windows 11 host** and **Debian 13.5 WSL2**, plus live `127.0.0.1:5204` server startup & UI verification in a real browser/HTTP smoke test.
- [x] Task 5.4: Update `conductor/tracks/local-web-registration_20261214/` completion metadata and produce verifiable evidence distinguishing built/verified local components from live Google Cloud external tests (`BLOCKED_EXTERNAL` if interactive OAuth token absent).

### Verification
- [x] Zero compiler/clippy warnings and zero test failures across both Windows 11 and Debian 13.5 WSL2.
- [x] Reproducible evidence attached for every security requirement.
