# P1.9 Live Google Colab Qualification Report

- **Branch:** `feature/p1-engineering-qualification`
- **Primary Files:**
  - [colab-manager/src/lib.rs](file:///d:/cuprum/core/rust/crates/colab-manager/src/lib.rs)
  - [cuprum-core/src/lib.rs](file:///d:/cuprum/core/rust/crates/cuprum-core/src/lib.rs)
  - [adapters/google-colab/colab_cli_adapter.py](file:///d:/cuprum/adapters/google-colab/colab_cli_adapter.py)
  - [adapters/external_adapter.py](file:///d:/cuprum/adapters/external_adapter.py)
  - [interfaces/python/cuprum_api/colab_adapter.py](file:///d:/cuprum/interfaces/python/cuprum_api/colab_adapter.py)
  - [tests/integration/test_live_external_checks.py](file:///d:/cuprum/tests/integration/test_live_external_checks.py)

---

## Fixes & Hardening in P1.9

1. **`colab 0.8.1` Discovery & Execution (`colab_cli_adapter.py`):**
   - Added `/opt/cuprum/venv/bin/colab` fallback alongside `/usr/local/bin/colab` (`0.8.1`) and added `gpu_vram_mb` field to `ColabRuntimeSpec`.
   - Fixed `_run_checked` to raise `ColabAuthenticationError` fail-closed even when `colab --auth adc sessions` exits `0` with `"No valid default credentials found"` in `stderr`.
   - Persisted per-account `auth_mode` in `<acct_cfg>/cuprum_auth_mode.json` (`0o600`) and propagated `--auth adc` to downstream subcommands (`sessions`, `new`, `exec`, `upload`, `download`, `ls`, `log`, `stop`).
   - Fixed `list_sessions()` and `create_session()` parsing for `google-colab-cli 0.8.1` (`[colab] Creating session '<name>'...`, `[<id>] <endpoint> | Hardware: <hw>`, `[colab] No active sessions found on server.`).
2. **Account-Verified ADC Gating (`cuprum-core/src/lib.rs` + `external_adapter.py`):**
   - Allowed `google_colab.authenticate` (`--mode adc`) to verify Google Cloud ADC directly against `https://www.googleapis.com/oauth2/v3/userinfo` (`email_verified == true`, immutable `provider_sub`), enforce strict account matching against `--account`, and register the verified identity cleanly (`credential_store_backend: "gcloud_adc"`).
   - Preserved fail-closed cross-account blocking on all subsequent `cuprum colab` operations.
3. **`test_live_unix_socket_daemon_integration` Fix:** Resolved `socket` scoping `KeyError` and extended daemon cold socket wait to `45s`.

---

## Live Qualification Matrix (`work.ayush2k6@gmail.com`)

| Test Category | Result | Observed Evidence |
|---|---|---|
| Official `google-colab-cli` Binary & `gcloud` ADC | **PASS** | `/usr/local/bin/colab -> /opt/cuprum/venv/bin/colab` (`0.8.1`), `Google Cloud SDK 596.0.1`, verified ADC identity `work.ayush2k6@gmail.com` (`email_verified: true`) |
| Single-Account Enforcement (`--account` lock) | **PASS** | Both `cuprum colab auth --mode adc --account other@example.com` and post-auth `cuprum colab sessions --account other@example.com` failed closed with `AUTH_ERROR` / `DRIVE_CONTROL_ERROR` |
| End-to-End `cuprum` CLI Live Colab Lifecycle | **PASS** | `cuprum colab auth --mode adc --account work.ayush2k6@gmail.com` -> `new --name cuprum-live` -> `sessions` -> `exec colab_probe.py` (`exit_code: 0`, `stdout: "CUPRUM_COLAB_LIVE_OK x86_64\n"`) -> `stop` -> `sessions: []` |
| Live Pytest (`test_live_google_colab_integration` + `test_live_unix_socket_daemon_integration` + Podman) | **PASS** | `pytest -ra tests/integration/test_live_external_checks.py`: `3 passed, 1 skipped` (only `test_live_google_drive_integration` skipped without `CUPRUM_TEST_DRIVE_*`) |
| Unit & Repair Suites (`colab-manager` `1/1`, `test_colab_cli_repair.py` `7/7`, `test_colab_and_routing.py` `3/3`) | **PASS** | All mock, fail-closed, Rich/0.8.1 format, and isolated-account tests pass |
