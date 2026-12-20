# Specification — Automatic `CUPRUM` Workspace Folder Creation (Google Drive & Google Colab)

## 1. Objective
Eliminate the manual Google Picker requirement for default Drive setup under `https://www.googleapis.com/auth/drive.file` by having Cuprum automatically create/reuse and initialize a top-level `CUPRUM` folder in the user's Google Drive, and automatically create `/content/CUPRUM` workspace directories in Google Colab sessions.

## 2. Google Drive Behavior (`drive.file` Least-Privilege Preserved)
- `GoogleDriveV3Backend.ensure_root_cuprum_folder(token, name="CUPRUM")` searches `'root' in parents` (which under `drive.file` returns only Cuprum-accessible folders) for an existing non-trashed folder matching `CUPRUM` (case-insensitive), or creates `"CUPRUM"` in My Drive root via `POST /drive/v3/files`.
- Because Cuprum's own OAuth client creates `"CUPRUM"`, Google Drive API immediately grants `drive.file` full read/create/update/delete access to `"CUPRUM"` and all Cuprum-managed children without requiring broad `drive` scopes or manual Google Picker selection.
- `DriveAdapter.ensure_cuprum_workspace()` authorizes the created/found folder ID in the user's `OAuthTokenBundle` (persisted to `CredentialStore`), runs `connect_folder(..., verify_write=True, require_picker_grant=False)`, and initializes Cuprum's standard subfolders (`registry`, `schemas`, `configs`, `manifests`, `projects`, `results`, `backups`).
- Rust `cuprum-core` records `"selection_method": "app_created"`, folder validation, and initialized subfolders in `cuprum_drive.sqlite` (`drive_folders`).
- `cuprum auth login` automatically ensures Drive's `CUPRUM` folder right after authentication completes (unless `--no-auto-folder` or `--print-url-only` is passed), and `cuprum drive ensure` exposes idempotent on-demand creation/connection.

## 3. Google Colab Behavior
- `GoogleColabCliAdapter.ensure_workspace_folder(remote_dir="/content/CUPRUM", session=...)` idempotently creates `/content/CUPRUM` and `/content/CUPRUM/{projects,manifests,results}` inside a Colab runtime via `colab exec`.
- `google_colab.create_session` (`cuprum colab new`) automatically creates `/content/CUPRUM` in the newly launched Colab runtime when `exec` is supported (unless `--no-workspace` is specified), without spawning unrequested Colab VMs during Drive-only setup.
- New operation `google_colab.ensure_workspace` and CLI command `cuprum colab ensure-workspace` allow explicit verification/creation on any active Colab session.

## 4. Security & Privacy
- Zero personal email addresses, subject IDs, OAuth secrets, API keys, or bearer tokens committed to Git.
- Cross-account isolation, secret redaction, non-binary Drive upload policy, and workspace path containment remain enforced.
