# Specification: Cuprum Local Web Registration, First-Run Configuration & Encrypted Credentials

**Track ID:** `local-web-registration_20261214`
**Type:** Feature
**Created:** 2026-12-14
**Status:** Proposed (Awaiting User Approval)

---

## 1. Objective

Replace CLI-based interactive first-run questionnaires with a local, browser-based registration and configuration workstation hosted exclusively by Rust core on `http://127.0.0.1:5204`. Each user configures their personal Cuprum profile, Google OAuth2/Drive/Picker settings, verified Drive folder destination, privacy toggles, and appearance settings in one dark technical UI, producing a versioned `admin.json` configuration artifact containing AES-256-GCM encrypted API credentials (with master keys kept strictly inside the OS-backed per-user credential store and never written to `admin.json` or uploaded to Drive).

## 2. Architectural Invariants & Ownership

- **Authoritative Configuration Engine (Rust):** `cuprum-core`, `security-manager`, and a new `registration-server` crate own HTTP serving (`127.0.0.1:5204`), schema & field validation, AES-256-GCM credential encryption, OS-backed master key management, atomic `admin.json` writes, SQLite registration state, and CLI inspection/lifecycle commands.
- **External Service Adapter Boundary (Python):** `adapters/external_adapter.py`, `interfaces/python/cuprum_api/authentication.py`, and `adapters/google-drive/google_drive_v3.py` perform ONLY browser PKCE OAuth authorization, Google Picker invocation, Google Drive folder verification, and ID-preserving upload/verification of the privacy-filtered `admin.json` to `<USER_SELECTED_FOLDER_ID>/admin.json`.
- **Execution Platforms:** Tested on Windows 11 host and Debian 13.5 WSL2. Localhost-only server never binds `0.0.0.0` and shuts down cleanly upon registration completion or explicit cancellation.
- **Zero Central Server & Zero Secrets in JSON:** No central Cuprum backend, no shared Google account, no plaintext client secret, and no OAuth access/refresh tokens in `admin.json` (even encrypted).

## 3. Functional Requirements

### 3.1 Local Registration Server (`127.0.0.1:5204`)
- Bind exclusively to `127.0.0.1:5204` (`SO_REUSEPORT` disabled; exact `AddrInUse` conflict reported without silently switching ports).
- Startup flow on interactive first-run (or `cuprum register`) when `admin.json` is absent/incomplete; once completed, subsequent runs MUST NOT repeatedly prompt for registration.
- Open `http://127.0.0.1:5204` in the system default browser (`Start-Process`/`explorer.exe` on Windows, `wslview`/`xdg-open` on WSL2/Linux).
- Enforce:
  - Strict `Host` validation (`127.0.0.1:5204` or `localhost:5204`).
  - Strict `Origin` validation on mutating routes (reject foreign origins with `403`).
  - Short-lived registration session ID (configurable TTL, default 15 min) & cryptographically random `X-Cuprum-CSRF` token (expired sessions -> `401`, invalid/missing CSRF -> `403`).
  - Streaming pre-buffer request size limits (`64 KiB` JSON endpoints, `2 MiB + 16 KiB` logo upload -> `413 Payload Too Large`).
  - Sliding-window rate limiting (`429 Too Many Requests`).
  - Strict security headers (`Content-Security-Policy` blocking all external scripts/analytics, `X-Frame-Options: DENY`, `X-Content-Type-Options: nosniff`, `Cache-Control: no-store`).
  - Clean shutdown on `POST /api/registration/submit` (completion) or `POST /api/registration/cancel` (which leaves zero partial/valid `admin.json`).

### 3.2 Web Registration UI
- Exact top branding:
  - Title: `CUPRUM`
  - Immediately below: `ALL YOUR DATA WILL BE STORED IN YOUR DEVICE AND DRIVE ONLY`
- Dark technical engineering workstation aesthetic, responsive layout, zero external assets or analytics, live step progress indicator, inline accessible field errors, and completion/retry states.
- Four sections:
  - **Section A — Personal Profile:**
    - `Full name` (Text, required, `1..=120` chars)
    - `Username` (Text, required, policy `^[a-zA-Z][a-zA-Z0-9_-]{2,31}$`, unique locally)
    - `Email address` (Email, required, valid syntax)
    - `Date of birth` (Custom accessible interactive calendar with month/year navigation, ISO-8601 `YYYY-MM-DD`, rejects invalid calendar dates and future dates, explains why collected, no age/eligibility inference from unverified dates, excluded from Drive sync unless explicitly opted in)
    - `Profile logo` (Optional PNG/JPEG/WebP upload <= 2 MiB; validates magic-byte signatures, rejects disguised SVG/HTML/EXE/oversized files; stores sanitized file locally under `<assets>/profile/logo.<ext>` and stores only relative path in `admin.json`, never Base64)
  - **Section B — Google API Configuration:**
    - Separate labeled fields with format hints, validation status badges, and connection tests:
      1. Google OAuth Client ID (`*.apps.googleusercontent.com`, public non-secret metadata)
      2. Google Drive API configuration (project enablement check + test connection)
      3. Google Picker API key (`AIza...`, encrypted with AES-256-GCM before saving to `admin.json`)
      4. Google Picker Application / Project Number (numeric project identifier)
    - Real desktop OAuth2/PKCE authorization flow (`Sign in with Google`) rather than accepting email strings as auth. Never requests/stores client secrets in plaintext.
  - **Section C — Google Drive Folder Configuration:**
    - `Google Drive Folder Link` input + optional Google Picker trigger.
    - Parses URL -> extracts `folder_id` -> validates URL -> verifies authenticated user access, non-trashed folder MIME type, and permissions via Drive API -> displays verified folder name & connected account -> requires explicit user confirmation before writing `admin.json` or uploading.
  - **Section D — Storage & Synchronization:**
    - Displays local `admin.json` path, Drive destination (`<folder_id>/admin.json` + folder name), sync status, last sync time, connected account, and validation status.
    - Explicit privacy toggles (`drive_synchronization`, `synchronize_date_of_birth` default `false`, `synchronize_profile_logo` default `false`).

### 3.3 Encrypted API Credentials in `admin.json` (`AES-256-GCM`)
- Rust `ring::aead::AES_256_GCM` + `ring::rand::SystemRandom` + `zeroize::Zeroizing<[u8; 32]>`.
- 256-bit random CSPRNG master key, unique 96-bit random nonce per encryption, detached 128-bit authentication tag, Base64-encoded ciphertext/nonce/tag, bound with AAD (`cuprum-admin-v1|<os_user_id>|<field_name>|<key_reference>`).
- Versioned `EncryptedCredential` JSON structure: `encryption_schema_version`, `algorithm`, `ciphertext`, `nonce`, `tag`, `key_reference`.
- Protects Google Picker API key, optional Google API key, and additional third-party/integration API keys inside `admin.json`. Public `oauth_client_id` remains unencrypted metadata. OAuth access/refresh tokens, client secrets, and master keys MUST NOT enter `admin.json` (even encrypted) or Drive.
- Per-OS-user master key isolation:
  - Windows host & WSL2 Debian: Windows DPAPI (`CurrentUser` scope with per-user + `key_reference` entropy) storing wrapped master keys in restricted per-user storage (`%LOCALAPPDATA%\Cuprum\keys\...` or `$XDG_CONFIG_HOME/cuprum/keys/...`), plus native Linux D-Bus Secret Service (`secret-tool`/`secretstorage`) support. Never derives master keys from name/username/email/DOB/API key.
  - Supports key rotation (`rotate_master_key`), explicit recovery key backup/import (`export-key` / `import-key`), and fail-closed reporting when the credential store is unavailable.

### 3.4 Storage Locations, Schema, Drive Sync & Lifecycle
- Draft 2020-12 JSON Schema at `registry/schema/admin.schema.json` (`schema_version: "1.0.0"`).
- Default per-user paths:
  - Windows: `%LOCALAPPDATA%\Cuprum\config\admin.json`, `%LOCALAPPDATA%\Cuprum\assets\profile\`
  - Debian/Linux: `$XDG_CONFIG_HOME/cuprum/config/admin.json`, `$XDG_CONFIG_HOME/cuprum/assets/profile/`
- Atomic local writes (`tmp` + `fsync` + `admin.json.bak` preservation + rename) with `0o600` file / `0o700` dir permissions on Unix and ACL isolation on Windows.
- Privacy-filtered Drive upload to `<USER_SELECTED_FOLDER_ID>/admin.json` using ID-preserving update + SHA-256 verification. Failed Drive uploads preserve local `admin.json`, mark sync `pending` with redacted error details, and offer retry.
- Lifecycle & CLI support:
  - Profile edit, username change, email change (triggers re-verification), Google account switch, Drive folder replacement, OAuth reconnection, logo replacement, schema migration, corrupted `admin.json` recovery from backup, Drive sync recovery, and profile deletion.
  - CLI subcommands: `cuprum register`, `cuprum profile`, `cuprum config show`, `cuprum config validate`, `cuprum auth status`, `cuprum drive status`, `cuprum registration repair`, `cuprum credentials status|rotate-key`.
