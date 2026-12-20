# P1.8 Live Google Drive Qualification Report

- **Branch:** `feature/p1-engineering-qualification`
- **Primary Files:**
  - [cuprum-core/src/drive.rs](file:///d:/cuprum/core/rust/crates/cuprum-core/src/drive.rs)
  - [cuprum-core/src/external_adapter.rs](file:///d:/cuprum/core/rust/crates/cuprum-core/src/external_adapter.rs)
  - [cuprum-core/src/lib.rs](file:///d:/cuprum/core/rust/crates/cuprum-core/src/lib.rs)
  - [adapters/external_adapter.py](file:///d:/cuprum/adapters/external_adapter.py)
  - [interfaces/python/cuprum_api/drive_adapter.py](file:///d:/cuprum/interfaces/python/cuprum_api/drive_adapter.py)
  - [tests/integration/test_live_external_checks.py](file:///d:/cuprum/tests/integration/test_live_external_checks.py)

---

## Defects Fixed in P1.8

1. **Email-Change Identity SQL Bug (`drive.rs`):** `auth_complete_with_identity` previously ran `WHERE os_user_id = ?` against tables without an `os_user_id` column when updating changed emails keyed by stable provider `sub`; repaired schema-accurate queries and verified via `provider_sub_email_change_updates_sync_entries_without_sql_error`.
2. **Admin Config Sync Allowlist (`external_adapter.rs`):** Added `upload_admin_config` and `download_admin_config` to Rust's external-adapter operation allowlist.
3. **Sync Entry Hydration (`cuprum-core/src/lib.rs` + `adapters/external_adapter.py`):** `invoke_external_service` now injects `prior_sync_entries` from Rust SQLite (`drive_store.list_sync_entries*`), and `external_adapter.py` converts them into `SyncMappingRecord` `initial_entries` for `DriveAdapter`, fixing incremental sync state loss across Python subprocess invocations.

---

## Qualification Matrix

| Test Category | Result | Scope & Honest Classification |
|---|---|---|
| Rust `drive::tests` (`3/3`) | **PASS** | `provider_sub_email_change_updates_sync_entries_without_sql_error`, `enforces_secret_rejection_cross_account_isolation_and_conflict_lifecycle`, `migrates_legacy_sync_tables_to_account_scoped_schema` |
| Python Unit & Local HTTP Loopback (`test_google_drive_user_auth_full.py` 6/6, `test_google_drive_v3_http.py` 3/3, `test_drive_bidirectional_and_oauth.py` 5/5, `test_drive_folder_connection.py` 10/10, `test_drive_sync.py` 4/4) | **PASS** | PKCE OAuth, OS account isolation, folder link validation, conflict detection, admin config upload/download, Drive v3 HTTP client protocol |
| **Live Google Drive API (`test_live_google_drive_connection`)** | **BLOCKED (External Credentials)** | Skipped in [test_live_external_checks.py](file:///d:/cuprum/tests/integration/test_live_external_checks.py#L104): `CUPRUM_TEST_DRIVE_ACCESS_TOKEN` and `CUPRUM_TEST_DRIVE_FOLDER` are absent in test runner environment; per no-fabrication policy, live Google Drive cloud calls remain **BLOCKED** |
