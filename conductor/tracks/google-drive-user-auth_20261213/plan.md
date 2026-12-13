# Implementation Plan: Cuprum Google Drive User Authentication & Folder Integration

**Track ID:** `google-drive-user-auth_20261213`  
**Spec:** [spec.md](spec.md)  
**Status:** [x] Implementation & Automated Verification Complete (Live OAuth/Picker Runtime Sign-in Explicitly Skipped Until Builder Login)

## Phase 1: Rust Authoritative Drive Controller & 12 IPC RPCs
- Add `DriveControlStore` (SQLite persistence in `core/rust/crates/cuprum-core/src/drive.rs`) for multi-account metadata (email, account key, env `dev`/`prod`, NO tokens), bound folder ID/name/subfolders/capabilities, sync run history, and unresolved conflicts.
- Enforce storage budget checks, account-to-folder ownership checks, and token field redaction/rejection across IPC payloads.
- Expose all 12 RPC operations in `core/rust/crates/ipc-server/src/lib.rs`:
  `google_auth_start`, `google_auth_complete`, `google_account_status`, `google_disconnect`, `google_revoke_access`, `google_select_folder`, `google_validate_folder`, `google_initialize_folder`, `google_sync_status`, `google_sync_now`, `google_sync_history`, `google_resolve_conflict`.
- Add Rust unit tests covering state persistence, cross-account isolation, token rejection, and all 12 RPCs.

## Phase 2: OAuth 2.0 Identity, Environment Config & WSL2-Windows Credential Bridge
- Enhance `interfaces/python/cuprum_api/authentication.py`:
  - Add `OAuthAppConfig` supporting `CUPRUM_GOOGLE_CLIENT_ID`, `CUPRUM_GOOGLE_CLIENT_SECRET`, `CUPRUM_GOOGLE_OAUTH_CLIENT`, `CUPRUM_ENV` (`dev`/`prod` isolated store keys), plus `CUPRUM_GOOGLE_PICKER_API_KEY`.
  - Support PKCE `S256` desktop auth with `access_type=offline`, `prompt=consent`, revocation + clean logout (`revoke_and_clear()`).
  - Add `WslWindowsCredentialBridge` that routes token save/load/delete from Debian WSL2 into Windows DPAPI (`powershell.exe` + `ProtectedData` under `D:\Electronics\secrets\tokens\<env>\<account>.dpapi.bin`), avoiding plaintext storage inside Debian.
  - Ensure `OAuthTokenBundle` carries `account_email`, `environment`, and `picker_granted_folder_ids` safely in DPAPI while redacting all token fields from logs/IPC.

## Phase 3: Google Drive v3 Folder Picker, Validation, Initialization & Sync Repair
- Update `adapters/google-drive/google_drive_v3.py`:
  - Add `get_authenticated_user(token)` via `GET /drive/v3/about?fields=user(emailAddress,displayName,permissionId)`.
  - Check `trashed` in `get_folder_metadata()` and reject trashed folders explicitly.
  - Implement loopback Google Picker server (`LocalGooglePickerFlow`) using `google.picker.DocsView(FOLDERS).setIncludeFolders(true).setSelectFolderEnabled(true)`, `setAppId`, `setOAuthToken`, optional `setDeveloperKey`.
  - Update `StatefulMockDriveBackend` for `get_authenticated_user`, `trashed` folders, `projects`/`simulation_results`, and multi-account access isolation.
- Update `interfaces/python/cuprum_api/drive_adapter.py` & `sync_db.py`:
  - Initialize `Cuprum/` (reusing existing `Cuprum/` or `cuprum/`) with `registry/`, `schemas/`, `configs/`, `backups/`, `projects/`, `simulation_results/`.
  - Add independent `sync_projects: bool` and `sync_results: bool` flags.
  - Add checkpointed/recoverable bidirectional `sync_now()`, conflict resolution (`keep_local`, `keep_remote`, `keep_both`), and non-destructive error reporting.

## Phase 4: Rust–Python Orchestration & CLI UX
- Wire `CuprumClient` (`client.py` / `drive_adapter.py`) so auth, folder selection/validation/init, status, sync, history, conflict resolution, disconnect, and revoke flow through the 12 Rust RPCs.
- Expand `interfaces/python/cli/main.py` with `cuprum drive {auth,picker,connect,status,sync,history,resolve-conflict,disconnect,revoke}`.
- Verify Cuprum works completely offline / locally when no Google account is connected.

## Phase 5: Comprehensive Automated Tests (Unit, Security, WSL2 Bridge, Live Skipped)
- Add/expand deterministic tests in `interfaces/python/tests/` and `tests/integration/` covering all scenarios in Section 11 (OAuth errors/multi-account/revocation, Picker + manual URL/trashed/permission failures, ID-preserving updates/conflicts/interruption/pagination/isolation, Rust IPC 12-RPC + SQLite persistence, WSL2->Windows DPAPI bridge, and honest `SKIPPED` live tests when user credentials are absent).

## Phase 6: Documentation & Verification
- Create all 6 required docs:
  - `docs/google-drive-architecture.md`
  - `docs/google-oauth-setup.md`
  - `docs/google-drive-permissions.md`
  - `docs/google-drive-sync.md`
  - `docs/google-drive-security.md`
  - `docs/google-drive-testing.md`
- Compile Rust workspace and run `cargo test --workspace` + full `pytest` on Windows and Debian 13 WSL2.
