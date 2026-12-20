# Implementation Plan — Automatic `CUPRUM` Folder (Google Drive & Google Colab)

## Phase 1 — Drive Backend, Auth Token & Adapter
- [x] 1. Add `ensure_root_cuprum_folder()` to `GoogleDriveV3Backend` and `StatefulMockDriveBackend` in `adapters/google-drive/google_drive_v3.py`.
- [x] 2. Add `DriveAdapter.ensure_cuprum_workspace()` in `interfaces/python/cuprum_api/drive_adapter.py` (reusing `ensure_root_cuprum_folder` + `connect_folder`, persisting the app-created folder grant on `OAuthTokenBundle`).
- [x] 3. Add `google_drive.ensure_cuprum_folder` operation to `adapters/external_adapter.py`.

## Phase 2 — Colab Workspace & Rust Core / CLI Integration
- [x] 4. Add `ensure_workspace_folder()` to `GoogleColabCliAdapter` (`adapters/google-colab/colab_cli_adapter.py`) and wire `google_colab.ensure_workspace` + automatic `/content/CUPRUM` creation inside `google_colab.create_session` in `adapters/external_adapter.py`.
- [x] 5. Update `core/rust/crates/cuprum-core/src/lib.rs` to persist `ensure_cuprum_folder` folder binding/subfolders (`selection_method = "app_created"`) in SQLite `drive_folders`.
- [x] 6. Update `core/rust/crates/cuprum-cli/src/lib.rs` to add `cuprum drive ensure`, `cuprum colab ensure-workspace`, and automatic Drive `CUPRUM` folder provisioning at the end of `cuprum auth login` (unless `--print-url-only` / `--no-auto-folder`).

## Phase 3 — Verification & Local Sync
- [x] 7. Add Python and Rust regression tests (Drive idempotent `CUPRUM` folder creation/reuse under `drive.file`, Colab `/content/CUPRUM` auto-creation on `create_session`, Rust SQLite persistence, CLI command routing).
- [x] 8. Run `cargo fmt --all -- --check`, `cargo clippy`, `cargo test`, `pytest`, and secret/email hygiene scan (`git grep`).
- [x] 9. Rebuild/install local `cuprum`/`cuprumd` binaries, sync adapters to `/mnt/d/Electronics/`, restart `cuprumd.service`, and verify live `CUPRUM` folder creation in both Google Drive and Google Colab.
