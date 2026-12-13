# Cuprum Production Readiness — Forensic Baseline Audit

- **Audit Date:** 2026-12-14
- **Baseline Branch:** `fix/full-system-remediation` (`0ec3585`)
- **Active Remediation Branch:** `fix/production-readiness` (`0ec3585`, branched cleanly from `fix/full-system-remediation`)
- **Comparison Branch (`main`):** `abab33c` (`origin/main`)
- **Delta Summary (`main..fix/full-system-remediation`):** 96 files changed (`+14,581 / -914`), adding `installer/windows/*.ps1`, `dependencies/*`, `reports/dependency-audit/*`, updated Rust core (`resolver-engine`, `provision.rs`, `cuprum-core`, `ipc-server`, `cuprum-cli`), isolated container venvs (`environments/*/Containerfile*`), and `tests/integration/test_windows_admin_installer.py`.
- **Tags / Releases / PRs:** No Git tags (`git tag -l` empty), no GitHub Releases or PRs inspected locally (`gh` CLI unavailable on Windows host).

---

## 1. Branch Inventory

| Branch | Commit SHA | Role |
|---|---|---|
| `main` (`origin/main`) | `abab33c` | Protected primary branch (`fix: complete multi-agent audit remediation...`) |
| `fix/audit-remediation` | `abab33c` | Merged into `main` |
| `fix/system-integration` | `17f6d4c` | Prior WSL2/Podman remediation snapshot |
| `fix/full-system-remediation` | `0ec3585` | Latest development baseline (pushed to `origin`) |
| `fix/production-readiness` | `0ec3585` | Current active audit/remediation branch (HEAD clean) |

---

## 2. Subsystem & Entrypoint Inventory

| Subsystem | Location | Key Modules / Files |
|---|---|---|
| **Rust Workspace (`18` crates)** | `core/rust/crates/` | `colab-manager`, `container-manager`, `cuprum-cli`, `cuprum-core`, `environment-engine`, `execution-policy`, `ipc-server`, `registry-engine`, `resolver-engine`, `result-manager`, `scheduler-engine`, `security-manager`, `storage-manager`, `telemetry-engine`, `tool-library`, `transfer-manager`, `version-discovery-engine`, `workload-analyzer` |
| **Python External Adapters** | `adapters/`, `interfaces/python/` | `adapters/external_adapter.py`, `adapters/google-drive/google_drive_v3.py`, `adapters/google-colab/colab_cli_adapter.py`, `interfaces/python/cuprum_api/{authentication,drive_adapter,colab_adapter,ipc,client,workload_analyzer,routing}.py` |
| **Windows Installers (Divergent)** | `installer/`, `distribution/windows/`, `launcher/` | **3 conflicting entrypoints:** `installer/windows/Install-Cuprum.ps1` (newest 8-module Admin bootstrapper), `distribution/windows/install.ps1` (signed GitHub Release downloader), `installer/install.ps1` (legacy wrapper -> `configure-wsl.ps1`); **2 uninstallers:** `installer/uninstall.ps1`, `distribution/windows/uninstall.ps1` + `Recovery.ps1`; `launcher/cuprum.ps1` |
| **Linux Provisioners (Divergent)** | `installer/`, `distribution/linux/` | `installer/provision-debian13.sh`, `distribution/linux/{install.sh,uninstall.sh,update.sh}` |
| **Dependency Manifests & Audit** | `dependencies/`, `reports/dependency-audit/` | `common-packages.yaml`, `language-runtimes.yaml`, `system-packages.yaml`, `python-requirements.lock`, `tool-dependencies.yaml`, `dependency-conflicts.yaml`; `tool-dependency-matrix.{csv,json}`, `common-dependency-report.md`, `conflict-report.md`, `unverified-tools.md` |
| **Containers & Profiles** | `environments/`, `workloads/` | `11` category base `Containerfile`s + `5` `.optional` variants; `workloads/profiles/tool_profiles.json` (138 tools) |
| **CI/CD & Packaging** | `.github/workflows/`, `distribution/common/` | Only `.github/workflows/release.yml` exists (tags `v*` + `workflow_dispatch`); `package-release.sh`, `checksum-verify.sh`, `version-check.sh`, `release-manifest.schema.json` |

---

## 3. Baseline Test Matrix Classification (Observed Prior to Code Changes)

| Suite / File | Classification | Scope & Honest Gap Assessment |
|---|---|---|
| **Rust workspace (`cargo test --workspace`)** | Unit + Local IPC/Process Integration | Passes locally on Windows 11 & Debian 13.5 WSL2; Drive/Colab/External bridges use `FlakyExternalBridge` mocks (`cuprum-core/src/lib.rs`). |
| `tests/compatibility/test_registry_schema.py` | Local Static + Schema | Validates JSON registry Draft 2020-12 schema & 138 tools. |
| `tests/security/test_auth_redaction.py` | Mocked (`LeakyDriveBackend`, `FileCredentialStore`) | Does **not** test Linux Secret Service, Rust `ipc-server` error redaction, `SO_PEERCRED`, symlink extraction races, or cross-user OS credential isolation. |
| `tests/integration/test_drive_*.py` & `test_google_drive_user_auth_full.py` | Mocked REST/OAuth + Local Loopback HTTP + Rust SQLite/IPC | Uses `StatefulMockDriveBackend` & `_ScenarioOAuthHttp` with `allow_linux_file_fallback=True`; **`GoogleDriveV3Backend` real HTTP class has 0 tests**; **`external_adapter.py` `google_drive` path never tested (crashes on `account_profile` `TypeError`)**. |
| `tests/integration/test_colab_*.py` | Mocked CLI (`OfficialColabMockRunner`) + Real Rust IPC | Injects `update_colab_capabilities` manually via IPC rather than reading verified adapter state. |
| `tests/integration/test_live_external_checks.py` | Live Podman + Live `colab version` + **Unconditional Skip / Bug** | Live Podman Buildah smoke & `colab version` (`0.8.1`) ran in Debian; `test_live_google_drive_integration` unconditionally skips even when env vars exist; `test_live_google_colab_integration` passes `sess.session_id` instead of `script_path` (`AttributeError` if authenticated). |
| `tests/integration/test_windows_admin_installer.py` | Local Windows PowerShell AST / Resolver / DryRun + Debian Rootless Podman | Runs local PowerShell unit/DryRun checks + Debian `podman unshare` / `cuprum-fpga`; interactive UAC prompt and blank-Windows WSL2 install untested without interactive desktop. |
| **Mandatory Adversarial Suite (Prompt Sec 10)** | **Mostly Missing (`9 / 12` missing)** | Only archive traversal (`backup.rs`), invalid rootfs `.iso`, and secret-field rejection (`drive.rs`) exist; cross-OS-user credential read, token-swap/substitution, symlink TOCTOU race, malformed/oversized streaming line DoS, container disk exhaustion, mid-install/mid-exec kill & zombie container orphan check, expired token mid-execution, and active-job account switch tests are **missing**. |

---

## 4. Verification Status of Prior Audit Claims (`audit/remediation/*.md`)

Cross-checking `audit/remediation/final-verification.md` & `issue-register.md` against actual code revealed concrete discrepancies:
- **`DRIVE-01` claimed "Closed & Verified":** Partially false — `adapters/external_adapter.py:248-253` crashes with `TypeError: unexpected keyword argument 'account_profile'` for every `google_drive` IPC call; `cuprum-core/src/lib.rs:1457-1576` silences Drive SQLite errors with `let _ =`; `sync_status`/`sync_history`/`list_conflicts` leak across accounts (`drive.rs:908,958,1118`).
- **`COLAB-01` claimed "Closed & Verified":** Partially false — `cuprum colab` only exposes `detect` and `sessions` in `cuprum-cli/src/lib.rs:733-757`, while Rust `colab_caps` accepts blind `update_colab_capabilities` overrides (`ipc-server/src/lib.rs:1385`) and ignores adapter responses.
- **`PACK-01` claimed standalone distribution complete:** Partial — `distribution/common/package-release.sh` omits `dependencies/*` and `reports/dependency-audit/tool-dependency-matrix.json` needed by `resolver-engine::resolve_pod_dependencies`, and emits no SBOM.

**Current Readiness Classification:** **`INTERNAL ALPHA`** (Not Production Ready — P0 authentication, credential storage, Drive IPC crash, IPC peer auth, and container/execution isolation blockers remain open).
