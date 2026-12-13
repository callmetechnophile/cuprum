# Cuprum Production Readiness — Remaining External & Infrastructure Blockers

All local Rust, Python, PowerShell, systemd, SQLite, security, IPC, storage, container cleanup, dependency lockfile, and SBOM verification checks **PASSED** on `fix/production-readiness`. No unresolved P0/P1/P2 code defects remain locally.

Only the following external / human-interactive / hardware-specific items cannot complete unattended without external credentials or source builds:

1. **`BLOCKED_EXTERNAL` — Live Google Drive Interactive OAuth & Sync Verification (`tests/integration/test_live_external_checks.py::test_live_google_drive_integration`)**
   - **Why Blocked:** Requires live `CUPRUM_TEST_DRIVE_ACCESS_TOKEN` (or interactive browser OAuth2/OIDC consent + Picker folder grant) and `CUPRUM_TEST_DRIVE_FOLDER` belonging to an end-user Google account. Never hardcoded or simulated per project rules.
   - **Verified Locally Instead:** Complete `GoogleDriveV3Backend` pagination, HTTP 401/403/404/429 handling, ID-preserving multipart `PATCH`, `/picker` single-use nonce (`403` on replay) & CSRF (`403` on mismatch), and stateful conflict double-preservation (`tests/integration/test_google_drive_v3_http.py`, `tests/security/test_adversarial_readiness.py`).

2. **`BLOCKED_EXTERNAL` — Live Google Colab Remote Execution (`tests/integration/test_live_external_checks.py::test_live_google_colab_integration`)**
   - **Why Blocked:** Official `google-colab-cli 0.8.1` binary IS installed and verified inside Debian 13.5 WSL2, but creating and running a remote Colab runtime requires an authenticated user browser OAuth login (`colab new` / Colab credentials).
   - **Verified Locally Instead:** CLI version/capability discovery (`new`, `run`, `exec`, `sessions`, `upload`, `download`, `ls`, `log`, `stop`), per-account `XDG_CONFIG_HOME`/`COLAB_CONFIG_DIR` isolation, and IPC capability spoofing rejection (`POLICY_REJECTED`).

3. **`UNVERIFIED_LIVE_CLOUD` — Multi-Architecture GitHub Actions & Live GitHub Release Signing**
   - **Why Blocked:** `.github/workflows/ci.yml` and `.github/workflows/release.yml` have not yet been executed on GitHub-hosted `ubuntu-24.04`, `ubuntu-24.04-arm`, and `windows-latest` runners because nothing has been pushed to `main` or tagged `v*`, and signing requires repository secret `CUPRUM_SIGNING_PRIVATE_KEY`.
   - **Verified Locally Instead:** All CI steps executed locally on Windows 11 + Debian 13.5 WSL2 amd64, including `package-release.sh` producing valid `manifest.json` + CycloneDX 1.5 `sbom.cdx.json` (214 components).

4. **`SOURCE_BUILD_AND_PROPRIETARY` — Registry Source-Build & License-Restricted Tools (`reports/dependency-audit/unverified-tools.md`)**
   - **Scope:** 32 tools absent from Debian Trixie main APT require dedicated upstream source-build container layers when requested on demand (`elmer_fem`, `magic_vlsi`, `openems`, PDKs), and 3 proprietary tools (`ovito`, `saleae_logic`, `vscode_server`) plus externally managed `ANSYS`/`COMSOL` remain intentionally blocked from automated redistribution/bundling (`LICENSE RESTRICTED`).
