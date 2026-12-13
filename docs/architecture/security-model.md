# Security Model

Cuprum isolates user credentials, container privileges, filesystem access, and remote cloud synchronization.

## Credential Isolation

- **Zero Secrets in Git / SQLite / IPC**: Rust (`ensure_no_secret_fields`) rejects any IPC Drive payload containing `access_token`, `refresh_token`, `client_secret`, or `oauth_token`.
- **Log & Event Redaction**: `security-manager::redact_secrets` strips sensitive keys and `Authorization: Bearer` tokens before inserting rows into `activity_events`.
- **Windows DPAPI Bridge**: On Windows, tokens are encrypted via `ProtectedData` (`CryptProtectData` CurrentUser). Inside Debian WSL2, Cuprum bridges through `powershell.exe` to Windows DPAPI when available, falling back to `0600` user-private files only when explicitly permitted on pure Linux hosts.

## Container & Filesystem Security

- **Rootless Containers Default**: `ContainerManager` defaults to rootless `podman run` argument arrays without shell interpolation.
- **Explicit Hardware Grants**: Privileged execution and raw hardware passthrough (`hardware_access`: USB, JTAG, GPU) fail unless explicitly granted per invocation (`ContainerManager::enforce_hardware_access`).
- **Path Traversal & Symlink Defense**: Both `security-manager::validate_relative_path` and `backup::restore_session_backup` verify every archive header in memory—rejecting `..`, absolute paths, root prefixes, symlinks, and hardlinks—and validate every SHA-256 checksum before writing any byte to disk.

## Google Drive Access Boundaries

- Preferred OAuth scope is `https://www.googleapis.com/auth/drive.file` with Google Picker grants.
- Public link `"Anyone with the link — Editor"` folders are blocked by default (`allow_public_link=False`) and emit an explicit warning explaining that public URLs are not private authentication even when explicitly opted into.
- Normal synchronization never requires `delete` capability on user folders.
