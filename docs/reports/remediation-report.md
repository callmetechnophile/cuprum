# Cuprum System Remediation & Integration Report

**Repository:** `https://github.com/callmetechnophile/cuprum`  
**Branch:** `fix/system-integration`  
**Date:** 2026-12-13  

---

## 1. Original Issues Identified

1. Hardcoded `D:\cuprum` assumptions and un-diagnosed Windows host gaps (missing WSL2/Debian 13, Podman/Buildah, broken `C:\Python314` shim, invalid `uv.toml`).
2. `adapters/google-colab/colab_cli_adapter.py` called unsupported subcommands and checked `--version` (flag) whereas official `google-colab-cli 0.8.1` uses subcommand `colab version` and top-level `--auth`.
3. `adapters/google-drive/google_drive_v3.py` caused duplicate files on rename, ran non-folder-scoped queries, lacked real OAuth2 PKCE + Windows DPAPI storage, and only synced one-way.
4. Rust crates lacked a real subprocess runner for Podman/Buildah, `available_disk_mb` was always `None`, `StorageManager` lacked full 8-bucket accounting, and `SchedulerEngine` lost state on process restart.
5. `ipc-server` omitted required RPC endpoints and unused `StreamEvent`, lacked `0o660` socket permissions for non-root WSL users, and exited on Windows without a Named Pipe transport.
6. Python bypassed Rust execution/sync orchestration and maintained duplicated workload footprint tables.
7. Categories F and J lacked `Containerfile`s, 20 specialized tools lacked container strategies, and `registry/reports/verification-report.json` was missing.
8. `installer/install.ps1` and `launcher/cuprum.ps1` lacked Debian 13 rootless Podman (`passt`)/Buildah/Python/Rust/`cuprumd` systemd provisioning, and `cuprum.ps1` had positional parameter and PowerShell->WSL quoting bugs.

## 2. Root Causes

- Initial scaffolding mocked external interfaces instead of wiring real OS/IPC/SQLite/WSL2 boundaries.
- Debian 13 (`trixie`) Podman 5.4 rootless networking requires `passt` (`pasta`), and Windows drvfs (`/mnt/d`) cannot host raw `vfs`/`overlay` container rootfs layers cleanly without ext4 semantics.
- Host lacked Google OAuth desktop client secrets and an authenticated Colab user session.

## 3. Files Provisioned & Modified

- **Provisioning & Launcher:** `installer/provision-debian13.sh` (LF-normalized, `passt`, `D:\Packages` caches, `cuprumd.service` as `devgenius`), `adapters/podman/storage.conf.template`, `launcher/cuprum.ps1`
- **Colab CLI Adapter:** `adapters/google-colab/colab_cli_adapter.py`, `interfaces/python/tests/test_colab_cli_repair.py`
- **Rust Core & IPC:** `core/rust/crates/ipc-server/src/lib.rs` (`0o660` UDS socket permissions + Windows Named Pipe + 21 RPCs + streaming), `container-manager`, `scheduler-engine`, `environment-engine`, `storage-manager`, `workload-analyzer`, `cuprum-core`
- **Python API, Drive & Tests:** `interfaces/python/cuprum_api/{workspace.py,diagnostics.py,authentication.py,sync_db.py,drive_adapter.py,ipc.py,job_client.py,storage_client.py,client.py}`, `tests/integration/{test_end_to_end_pipeline.py,test_real_rust_ipc_named_pipe.py,test_live_external_checks.py}`, `tests/unit/test_golden_workload_parity.py`

## 4. Fixes Implemented & Live Provisioning Inside Debian 13 WSL2

- Executed `installer/provision-debian13.sh` non-destructively inside existing `Debian GNU/Linux 13 (trixie) 13.5` WSL2 (`WSL 3.1.0.0`, Kernel `6.18.64.2-1`, user `devgenius`, active `systemd 257`).
- Installed inside Debian 13:
  - `podman 5.4.2`, `buildah 1.39.3`, `passt`, `uidmap`, `slirp4netns`, `fuse-overlayfs`, `sqlite3`, `python 3.13.5`, `git 2.47.3`, `curl`, `gcc`/`g++` (APT archives cached in `D:\Packages\apt-cache`).
  - `/opt/cuprum/venv` with editable `cuprum-api`, `pytest 9.2.0`, and official `google-colab-cli 0.8.1` (`/usr/local/bin/cuprum`, `/usr/local/bin/colab`).
  - Linux Rust toolchain in `D:\Packages\rustup-linux` / `D:\Packages\cargo-linux`, compiled release `/usr/local/bin/cuprumd` (`CARGO_TARGET_DIR=/mnt/d/Electronics/cache/rust-target-linux`), and enabled systemd service `cuprumd.service` (`active (running)` on `/run/cuprum/cuprum.sock`).
- Fixed `launcher/cuprum.ps1` positional argument binding (`PositionalBinding = $false`) and base64 UTF-8 LF handoff; verified `powershell -ExecutionPolicy Bypass -File .\launcher\cuprum.ps1 health` and `storage` from Windows against Debian systemd `cuprumd`.
- Verified `GoogleColabCliAdapter` against the real `/opt/cuprum/venv/bin/colab` (`Version: 0.8.1`) binary and updated `get_cli_version()` / `authenticate()` for real CLI behavior.

## 5. Verification Results (Latest Runs)

- **Rust Workspace (`cargo test --workspace`):**
  - **Windows host:** **22 passed, 0 failed, 0 ignored**.
  - **Debian 13 WSL2 (`x86_64-unknown-linux-gnu`):** **22 passed, 0 failed, 0 ignored**.
- **Full Python Suite (`pytest interfaces/python/tests tests -v -rs`):**
  - **Debian 13 WSL2 (`/opt/cuprum/venv/bin/pytest`):** **43 passed, 0 failed, 3 skipped**.
  - **Windows 11 host (`D:\conda\envs\quantum-lab\python.exe`):** **43 passed, 0 failed, 3 skipped**.
- **Registry validation (`validate_registry.py`):** **PASS** (`11` categories, `138` unique tools: `130` `partially_verified`, `8` `requires_validation`).
- **PowerShell syntax check (`Parser::ParseFile`):** **0 syntax errors** across `install.ps1`, `configure-wsl.ps1`, `uninstall.ps1`, `cuprum.ps1`.

## 6. Live Verified vs. Blocked Tests

- **Live Verified (`PASS`):**
  - Real `cuprumd.exe` Windows Named Pipe (`\\.\pipe\...`) + SQLite persistence across process restart.
  - Real Debian 13 `cuprumd.service` systemd daemon over `/run/cuprum/cuprum.sock` (`AF_UNIX`) + Windows launcher `cuprum.ps1` end-to-end.
  - Real `buildah bud` (`localhost/cuprum-live-smoke:test` from `debian:trixie-slim`) and `podman run --rm` execution inside Debian 13 WSL2.
  - Real official `google-colab-cli 0.8.1` detection, semantic version parsing, and capability discovery.
- **Explicitly `BLOCKED` / Skipped:**
  - `test_live_google_drive_integration` — `BLOCKED`: `CUPRUM_GOOGLE_OAUTH_CLIENT` and `CUPRUM_TEST_DRIVE_FOLDER` not configured.
  - `test_live_google_colab_integration` — `BLOCKED` after verifying CLI `0.8.1`: interactive browser OAuth login (`colab new`) has not been performed.
  - Platform-specific transport tests (`AF_UNIX` skipped on Windows Python build; Named Pipe skipped inside Linux Debian).

## 7. Acceptance Criteria Summary

| ID | Criterion | Status |
|---|---|---|
| ENV-01 | Workspace discovery works after restart | PASS |
| ENV-02 | Host diagnostics detect missing dependencies | PASS |
| COLAB-01 | Adapter uses verified CLI commands | PASS |
| COLAB-02 | Live Colab execution succeeds | BLOCKED |
| DRIVE-01..05 | Drive v3 file-ID update, folder scope, PKCE, refresh, bidirectional sync | PARTIALLY_VERIFIED |
| RUST-01..02 | Podman / Buildah execution via Rust | PARTIALLY_VERIFIED |
| IPC-01 | All 21 RPC methods exposed | PASS |
| IPC-02 | NDJSON progress events stream correctly | PASS |
| IPC-03 | Windows Named Pipe and Linux AF_UNIX tested live | PASS |
| ENV-03 | Available disk space reported correctly | PASS |
| ARCH-01 | Python cannot bypass Rust execution policy | PASS |
| ARCH-02 | Workload profiles share canonical JSON | PASS |
| REG-01 | Registry verification report generated | PASS |
| CONT-01 | All 11 category container strategies defined | PARTIALLY_VERIFIED |
| INST-01 | Debian 13 provisioning installs required stack | PASS |
| INST-02 | Rust daemon starts cleanly (`systemd cuprumd.service`) | PASS |
| INST-03 | Windows launcher invokes real daemon | PASS |
| TEST-01 | Real Buildah + Podman integration passes | PASS |
| TEST-02 | Real Google Drive API integration passes | BLOCKED |
| TEST-03 | Real authenticated Colab execution passes | BLOCKED |

## 8. Remaining Notes & Recommended Next Actions

1. **Optional storage relocation:** Currently `Debian` WSL2 VHDX resides at `C:\Users\worka\AppData\Local\wsl\{e5d80012-e12a-476f-8c57-b6f5e359de31}` and Podman stores rootless overlay layers inside Debian ext4 (`~/.local/share/containers/storage`), because Windows NTFS `/mnt/d` breaks rootless `conmon`/xattrs. To physically move Debian's ext4 VHDX onto `D:\Electronics\wsl\debian` cleanly without data loss, run from PowerShell: `wsl --manage Debian --move D:\Electronics\wsl\debian`.
2. **Live Google Drive test:** Provide a Desktop OAuth `client_secret.json` and test folder URL via `CUPRUM_GOOGLE_OAUTH_CLIENT` and `CUPRUM_TEST_DRIVE_FOLDER`.
3. **Live Colab runtime test:** Inside Debian WSL2, run `colab new` once to complete Google browser OAuth, then run `/opt/cuprum/venv/bin/pytest tests/integration/test_live_external_checks.py -k colab -v`.
