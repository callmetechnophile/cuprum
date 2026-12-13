# Agent 7 (Test & Reliability Auditor) Report

## 1. Inventory Summary
- **Python tests under `tests/`**: 9 `.py` files, 32 test functions (+ 3 orphaned `.pyc` caches in `tests/unit/__pycache__/` whose `.py` sources are absent).
- **Python tests under `interfaces/python/tests/`**: 6 `.py` files, 27 test functions (mocked unit suites).
- **Rust tests under `core/rust/crates/`**: 21 files across all 18 crates, 43 tests (32 unit tests + 11 integration tests).

## 2. Genuine Real-Binary / Real-OS Tests vs. Mocked / Skipped Gaps
- **Genuine Real IPC & CLI (`cuprumd` + `cuprum`)**: Verified in `test_real_rust_ipc_named_pipe.py`, `test_architecture_redesign.py`, `test_tool_library.py`, `test_distribution_installer.py`, `test_google_drive_user_auth_full.py` (Rust 12-RPC layer), and `cuprum-cli/src/lib.rs:723-857`.
- **Mocked / Unverified Critical Gaps**:
  1. `test_live_podman_and_buildah_integration` runs `podman` & `buildah` directly via Python/WSL2 on a 2-line smoke `Containerfile` (`debian:trixie-slim`); Rust `ContainerManager::build_image_with_buildah`, `ContainerManager::execute_podman_plan`, `CuprumEngine::run_local_podman_job`, and all 11 engineering `environments/*/Containerfile` builds are untested end-to-end.
  2. `test_end_to_end_pipeline.py` runs text assertions on the 11 `Containerfile`s, skips `start_job`/container execution, and uses `MockDriveBackend`.
  3. `test_live_google_drive_integration` (`test_live_external_checks.py:95-103`) and `test_live_google_colab_integration` (`L106-160`) skip (`BLOCKED` due to missing interactive OAuth client/credentials).
  4. `distribution/windows/install.ps1` full WSL2 provisioning path (`L204-372`), `update.ps1`, `uninstall.ps1`, `version-check.sh`, and `installer/*.{ps1,sh}` have zero runtime execution tests. `install.sh` tests pass `--skip-packages --skip-systemd --skip-doctor` and fake `CUPRUM_OS_RELEASE_PATH`.
  5. `ContainerManager::enforce_hardware_access`, `probe_nvidia_smi`/`probe_cuda_version`, and USB/JTAG/GPU passthrough have zero verification tests.

## 3. Flakiness & Reliability Hazards
- **Startup Bind Race**: `ipc-server/src/main.rs:73-74,84-85` prints `"cuprumd listening on ..."` BEFORE calling `serve_unix_socket`/`serve_windows_named_pipe`. `test_end_to_end_pipeline.py:85`, `test_real_rust_ipc_named_pipe.py:36`, `test_google_drive_user_auth_full.py:245,272` immediately connect with no readiness poll.
- **Hardcoded `/tmp` & Global State Coupling**: `test_live_external_checks.py:74-78,163-191` (`/tmp/cuprum_pytest_podman`, global `/run/cuprum/cuprum.sock`); `test_google_drive_user_auth_full.py:498` writes to `/mnt/d/Electronics/secrets/tokens`.
- **Manual Temp Dir Cleanup**: Manual `remove_dir_all` without RAII guards across Rust tests leaks temp folders on panic; `environment-engine/src/lib.rs:863` uses PID-based temp naming.
