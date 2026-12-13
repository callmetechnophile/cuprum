# Google Drive Integration Testing & Verification

## Automated Deterministic Suite (Mocks + Real Local Rust Daemon)

Run on Windows 11 host or Debian 13 WSL2 without requiring live cloud credentials:

- **Rust `cargo test --workspace`:** Tests SQLite `DriveControlStore` (`cuprum-core`), secret-field IPC rejection, cross-account folder isolation, and all 12 `google_*` RPC endpoints (`ipc-server`).
- **Python `pytest tests/integration/test_google_drive_user_auth_full.py interfaces/python/tests/test_drive_bidirectional_and_oauth.py interfaces/python/tests/test_drive_folder_connection.py`:**
  - `dev`/`prod` app config loading, DPAPI encryption check, invalid OAuth `state` and `invalid_grant` errors, refresh/revocation.
  - Real localhost `LocalGooglePickerFlow` HTTP server GET/CSRF POST round-trip.
  - Trashed folder rejection, read-only permission error, existing `Cuprum` folder reuse, all 6 subfolder creation, and opt-in `projects/`/`simulation_results/` toggles.
  - Preserved file IDs on update, pagination, simultaneous-conflict preserve-both + `google_resolve_conflict`, cross-user isolation over a real spawned `cuprumd` daemon, and WSL2→Windows DPAPI bridge encryption when run inside WSL2.

## Live External Google Drive Tests (`SKIPPED` Without Account Credentials)

Live tests in `tests/integration/test_live_external_checks.py` (`test_live_google_drive_integration`) never fabricate passes; they explicitly skip as `BLOCKED` until a real builder test account is configured:

```powershell
$env:CUPRUM_GOOGLE_OAUTH_CLIENT = "D:\Electronics\secrets\google-oauth-client.json"
$env:CUPRUM_TEST_DRIVE_FOLDER = "https://drive.google.com/drive/folders/<YOUR_TEST_FOLDER_ID>"
cuprum drive auth
pytest tests/integration/test_live_external_checks.py -k drive -v
```
