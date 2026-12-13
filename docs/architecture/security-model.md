# Security Model

Cuprum isolates user credentials, container privileges, IPC peers, filesystem access, and remote cloud synchronization.

## Credential Isolation & Multi-User Authentication

- **Per-User Identity**: Every account binding requires an explicit OIDC/OAuth subject identifier (`provider_sub`) and verified email (`email_verified=true`). Sentinel identifiers such as `"default"` and path-traversal strings are rejected (`InvalidAccountIdentifierError`).
- **OS-Backed Credential Stores (`build_platform_credential_store`)**:
  - **Windows Host**: `WindowsDpapiCredentialStore` protects tokens with `CryptProtectData` (`CurrentUser`) bound to account-scoped entropy (`environment`, `os_user_id`, `profile`).
  - **Linux / Native Debian**: `LinuxSecretServiceCredentialStore` stores tokens via D-Bus Secret Service (`secretstorage`); when unavailable without an explicitly configured passphrase/key, `SecretServiceUnavailableError` fails closed (never falling back silently to plaintext).
  - **Debian WSL2**: Bridges to Windows DPAPI using account-scoped entropy (`powershell.exe` + `ProtectedData`), or `EncryptedLocalCredentialStore` (AES-256-GCM + PBKDF2-HMAC-SHA256 200k iterations + AAD bound to `(environment, os_user_id, profile)`) with atomic `0o600` file writes when explicitly enabled.
- **Zero Secrets in Git / SQLite / IPC**: Rust (`ensure_no_secret_fields`) rejects any IPC payload containing `access_token`, `refresh_token`, `client_secret`, or `oauth_token`.
- **Log, Event & IPC Redaction**: `security-manager::redact_secrets` and Python `redact_sensitive_text` scrub OAuth `code=`/`token=` query parameters, `ya29.`/`1//`/`GOCSPX-`/`AIza` markers, and `Authorization: Bearer` tokens before inserting rows into `activity_events`, `IpcResponse::failure`, or `cuprum diagnostics` bundles.

## IPC Peer Authentication & Framing

- **Peer Identity Verification**:
  - **Unix Domain Socket**: `SO_PEERCRED` (`stream.peer_cred()`) verifies connecting `uid == current_daemon_euid()`.
  - **Windows Named Pipe**: `GetNamedPipeClientProcessId` + `OpenProcessToken` + `EqualSid` verifies connecting client SID matches the daemon process SID.
- **Bounded Per-Line NDJSON Framing**: `read_bounded_line` enforces `MAX_IPC_LINE_BYTES` (2 MiB) cleanly, returning `REQUEST_TOO_LARGE` without OOM or daemon crash.

## Container, Filesystem & Backup Security

- **Rootless Containers Default**: `ContainerManager` defaults to rootless `podman run` without shell interpolation and isolates network access via `--network=none` unless `CUPRUM_ALLOW_NETWORK=1` is explicitly enabled.
- **RAII Disconnect Cleanup**: `StreamJobCleanupGuard` terminates tracked child PIDs and invokes `podman rm -f cuprum-<job_id>` automatically on client disconnect, panic, or cancellation.
- **Explicit Hardware Grants**: Privileged execution, GPU allocation, and raw hardware passthrough (`USB`, `JTAG`, `GPU`) fail closed unless explicitly authorized and physically present.
- **Path Traversal, Symlink & Backup Defense**: `WorkspaceLayoutConfig::validate()` rejects `..`, relative paths, and OS system roots (`/etc`, `/usr`, `C:\Windows`). Backups (`0o600` atomic archives) exclude credential files (`is_forbidden_credential_entry`), verify SHA-256 checksums, refuse restoring over an active open database (`ActiveDatabaseConflict`), and extract via a `0o700` staging directory with `O_NOFOLLOW` protection against pre-existing symlink races.

## Google Drive Access Boundaries

- Preferred OAuth scope is `https://www.googleapis.com/auth/drive.file` alongside OIDC `openid email profile`.
- Local Google Picker server (`/picker`) gates access behind a single-use `hmac.compare_digest` nonce token and validates CSRF `state` on `/callback`.
- Bidirectional conflict detection preserves both local and `.remote-conflict` files without silent overwrites or automatic deletes.
