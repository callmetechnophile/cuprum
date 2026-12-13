# Google Drive Bidirectional Synchronization Engine

## File Identity & Zero-Duplicate Updates

Google Drive allows multiple files with the same filename inside a single folder. Creating temporary files and renaming them produces duplicates. Cuprum avoids this by tracking **Drive file IDs** as primary keys in SQLite (`drive_sync_entries` inside `sync_db.py`) and updating existing files via:

1. `PATCH https://www.googleapis.com/upload/drive/v3/files/{fileId}?uploadType=media`
2. `PATCH https://www.googleapis.com/drive/v3/files/{fileId}` (updates `appProperties`: `sha256`, `version`, `cuprum_managed`)
3. Local SHA-256 verification after every download and upload.

All queries are strictly folder-scoped (`'{folder_id}' in parents and trashed = false`) with `nextPageToken` pagination.

## Reconciliation & Preserve-Both Conflict Policy

`DriveAdapter.sync_bidirectional()` (and `CuprumClient.google_sync_now()`) compares `(local_sha256, remote_sha256, last_synced_base_sha256)`:

- **Local-only or local-changed:** uploads in place via existing `drive_file_id` (or single create if absent).
- **Remote-only or remote-changed:** downloads atomically to temp file, verifies SHA-256, then replaces local target.
- **Simultaneous modification conflict:** **never overwrites either version**. Saves the remote copy as `<stem>.remote_conflict.<UTC_TS><suffix>`, records the conflict in both local SQLite (`drive_conflicts`) and Rust `DriveControlStore` (`cuprum_drive.sqlite`), and lets the builder resolve via:
  ```powershell
  cuprum drive resolve-conflict <CONFLICT_ID> keep_local|keep_remote|keep_both
  ```

Interrupted transfers record per-file checkpoints in `drive_sync_checkpoints` so subsequent sync runs resume cleanly. Registry/schema/config sync remains independent of optional `projects/` and `simulation_results/` flags (`--sync-projects`, `--sync-results`).
