# Specification: Cuprum Google Drive User Authentication & Folder Integration

**Track ID:** `google-drive-user-auth_20261213`  
**Status:** Proposed (Awaiting User Approval)

## Goal
Enable every independent Cuprum desktop user ("builder") to connect their own personal Google account via OAuth 2.0 (PKCE + loopback redirect), choose or supply their own Google Drive folder (Google Picker or manual URL validation), initialize the `Cuprum/` folder layout, and perform Rust-governed bidirectional synchronization without any shared tokens, service accounts, or embedded client secrets in Git.

## Requirements
1. **Desktop OAuth 2.0 (`CUPRUM_GOOGLE_CLIENT_ID`, PKCE, Loopback, Identity & Logout):**
   - Browser-based authorization code flow with `S256` PKCE, cryptographic `state`, loopback callback `http://127.0.0.1:<port>`, `access_type=offline`, `prompt=consent`.
   - Load external client config (`CUPRUM_GOOGLE_CLIENT_ID` + optional `CUPRUM_GOOGLE_CLIENT_SECRET` / `CUPRUM_GOOGLE_OAUTH_CLIENT` JSON, separated by `dev` / `prod` environment); never hardcode secrets in Git.
   - Fetch authenticated account identity via Google Drive v3 `/drive/v3/about?fields=user(emailAddress,displayName,permissionId)` using `drive.file` scope alone (no Gmail scopes).
   - Support token refresh, revocation (`oauth2.googleapis.com/revoke`), account disconnect, and multi-account profile isolation (`profile` keyed by account email / `account_id`).

2. **OS-Backed Credential Storage & WSL2 Bridge:**
   - Windows host: Windows DPAPI / Windows Credential Manager encrypted storage (`WindowsDpapiCredentialStore`) keyed per `(environment, account_email)` plus explicit folder grants.
   - WSL2 Debian: Bridge credential storage/retrieval/deletion securely to Windows DPAPI (`powershell.exe` / Windows Credential Manager helper invoked from WSL2 when available) instead of silently saving plaintext JSON inside Debian; never expose tokens over Rust IPC, logs, JSON registry, or YAML config.

3. **Folder Selection & `Cuprum/` Initialization (`drive.file` First):**
   - **Option A (Google Picker):** Localhost HTTP Picker flow (`http://127.0.0.1:<port>/picker`) using `google.picker.DocsView(FOLDERS).setIncludeFolders(true).setSelectFolderEnabled(true)`, `setAppId`, `setOAuthToken`, optional `setDeveloperKey` (`CUPRUM_GOOGLE_PICKER_API_KEY`), returning selected `folder_id` back to Python/Rust.
   - **Option B (Manual Folder URL):** Parse & validate `folder_id`, verify non-trashed folder (`trashed == false`), read/create/update permissions, and clearly diagnose `drive.file` folder-visibility limits with fallback guidance to Option A.
   - Initialize `Cuprum/` (reusing existing `Cuprum/` or legacy `cuprum/` root without duplicates) with `registry/` (`electronics-tools.json`, `verification-report.json`), `schemas/`, `configs/`, `backups/`, `projects/`, `simulation_results/`, keeping `sync_projects` / `sync_results` opt-in and independent of registry/config sync.

4. **Sync Repair & Conflict Resolution:**
   - Preserve file IDs via `PATCH uploadType=media` (no temp-file rename duplicates), folder-scoped paginated queries (`trashed = false`), SHA-256 verification.
   - Unify `sync_now()` and `sync_bidirectional()` to perform full two-way reconciliation, track `pending` / `interrupted` sync recovery checkpoints in SQLite, and support `resolve_conflict` (`keep_local`, `keep_remote`, `keep_both`) without deleting unrelated Drive files.

5. **Rust Authoritative Control Plane (`12` New IPC RPCs):**
   - Persist Drive account metadata (never tokens!), folder bindings, sync history, pending counts, and unresolved conflicts in Rust SQLite (`cuprum_drive.sqlite`).
   - Enforce policy & cross-account isolation in Rust and expose: `google_auth_start`, `google_auth_complete`, `google_account_status`, `google_disconnect`, `google_revoke_access`, `google_select_folder`, `google_validate_folder`, `google_initialize_folder`, `google_sync_status`, `google_sync_now`, `google_sync_history`, `google_resolve_conflict`.

6. **CLI UX, Testing, and 6 Docs:**
   - Complete `cuprum drive` CLI status/auth/picker/connect/sync/history/resolve-conflict/disconnect/revoke experience (functioning locally when disconnected).
   - Unit, security, multi-account isolation, WSL2 bridge, and live-skipped integration tests.
   - Six documentation guides under `docs/`.
