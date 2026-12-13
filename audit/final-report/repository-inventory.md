# Cuprum Repository Inventory

- **Repository**: `https://github.com/callmetechnophile/cuprum`
- **Active Branch / HEAD**: `main` @ `34071b2` (`fix/system-integration` verified merged ancestor; 221 Git-tracked files pre-audit)
- **Baseline Tests Verified at `34071b2`**:
  - Windows `cargo test --workspace`: `43` passed, `0` failed across all `18` crates.
  - Debian `cargo test --workspace`: `43` passed, `0` failed across all `18` crates.
  - Windows `pytest tests -rs -v`: `28` passed, `4` skipped (`test_live_linux_installer_sandbox`, `test_wsl_dpapi_bridge`, live Google Drive, live Colab).
  - Debian `pytest /mnt/d/cuprum/tests -rs -v`: `28` passed, `4` skipped (Windows `.NET` signature check, Windows Named Pipe IPC check, live Google Drive, live Colab).

---

## 1. Top-Level Directory Layout

| Directory / File | Role & Ownership | Key Contents |
|---|---|---|
| `core/rust/` | Authoritative Rust core workspace | [Cargo.toml](file:///d:/cuprum/core/rust/Cargo.toml), 18 library/binary crates |
| `adapters/` | Python external-service bridge & Container config templates | `external_adapter.py`, `google-colab/colab_cli_adapter.py`, `google-drive/google_drive_v3.py`, broken `podman/__init__.py`, `podman/storage.conf.template` |
| `interfaces/python/` | Python API client, OAuth2, Drive v3, IPC & Colab helpers | `cuprum_api/{authentication.py, colab_adapter.py, drive_adapter.py, ipc.py, serialization.py}` + 6 unit test files |
| `environments/` | Container build recipes (11 categories) | `aiml`, `documentation`, `embedded`, `fpga`, `icdesign`, `infrastructure_devops`, `instrumentation`, `pcb`, `programming_build`, `rf-dsp`, `tcad` (`Containerfile` + `5` `.optional` variants) |
| `registry/` | Machine-readable tool catalogue & schemas | `catalog/{tools,categories,repositories,dependencies}.json`, `data/*.json`, `schema/*.schema.json`, `reports/*.json`, `validation/*.py` |
| `distribution/` | Cross-platform release packaging & one-command installers | `common/{package-release.sh, version-check.sh, checksum-verify.sh, release-manifest.*.json}`, `linux/*.sh`, `windows/*.ps1` |
| `installer/` | Legacy WSL2 / Debian provisioning scripts & systemd units | [install.ps1](file:///d:/cuprum/installer/install.ps1), [configure-wsl.ps1](file:///d:/cuprum/installer/configure-wsl.ps1), [provision-debian13.sh](file:///d:/cuprum/installer/provision-debian13.sh), [uninstall.ps1](file:///d:/cuprum/installer/uninstall.ps1), `systemd/` |
| `launcher/` | Windows PowerShell WSL2 CLI launcher | [cuprum.ps1](file:///d:/cuprum/launcher/cuprum.ps1) |
| `tests/` | Integration, compatibility, and security tests | `compatibility/`, `integration/`, `security/`, plus orphaned `.pyc` caches under `tests/unit/__pycache__/` |
| `.github/`, `docs/`, `conductor/`, `workloads/` | CI/CD workflows, architecture docs, Conductor tracks, sample YAMLs | `.github/workflows/release.yml`, architecture & OAuth/release guides |

---

## 2. Rust Workspace Crates (`core/rust/Cargo.toml`)

1. `cuprum-core`: Central engine state, SQLite migrations (`migrations.rs`), backup/restore (`backup.rs`), legacy tool installer (`installer.rs`), session & event log (`sessions.rs`), Drive metadata persistence (`drive.rs`), discovery persistence (`discovery_store.rs`), Debian provisioner (`provision.rs`), Python subprocess bridge (`external_adapter.rs`), workspace layout (`config.rs`).
2. `cuprum-cli`: CLI frontend binary (`cuprum`) communicating via UDS / Named Pipe JSON IPC.
3. `ipc-server`: Daemon binary (`cuprumd`) exposing JSON RPCs over Unix Domain Socket (`/run/cuprum/cuprum.sock`) or Windows Named Pipe (`\\.\pipe\cuprum-ipc`).
4. `tool-library`: Tool catalog loader, source registry, 14-day update notification helpers, coarse Containerfile installation resolver.
5. `version-discovery-engine`: GitHub/GitLab/package/vendor/Git tag HTTP & git polling engine (`repository_client.rs`, `release_checker.rs`, `version_resolver.rs`, `scheduler.rs`).
6. `container-manager`: Podman/Buildah subprocess planner, timeout runner, and `storage.conf` template renderer.
7. `environment-engine`: Host/WSL2/Debian discovery, Python/uv diagnostics, NVIDIA GPU probe, and workspace validator.
8. `registry-engine`: Canonical tool JSON manifest parser and dependency metadata queries.
9. `resolver-engine`: Dependency DFS resolver and conflict detector.
10. `workload-analyzer`: Footprint estimator (16 tool profiles).
11. `execution-policy`: Execution environment confirmation validator and silent-fallback guard.
12. `scheduler-engine`: SQLite job queue and active PID tracker.
13. `colab-manager`: Colab runtime metadata descriptors.
14. `transfer-manager`: Staging and transfer byte estimators.
15. `result-manager`: Provenance record assembly and artifact metadata.
16. `storage-manager`: 50 GiB logical cache budget tracker (`podman_cache`, `apt_cache`, `git_build_cache`, `language_package_caches`, `colab_staging`, `simulation_temp`, `installer_staging`).
17. `security-manager`: Secret redaction rules and allowlist policy primitives.
18. `telemetry-engine`: Structured operational log formatting and event redaction.

---

## 3. Distribution, Installer & Test Inventory

- **Distribution Scripts (`distribution/`)**:
  - `common/`: [package-release.sh](file:///d:/cuprum/distribution/common/package-release.sh), [checksum-verify.sh](file:///d:/cuprum/distribution/common/checksum-verify.sh), [version-check.sh](file:///d:/cuprum/distribution/common/version-check.sh), [release-manifest.schema.json](file:///d:/cuprum/distribution/common/release-manifest.schema.json), [release-manifest.template.json](file:///d:/cuprum/distribution/common/release-manifest.template.json)
  - `linux/`: [install.sh](file:///d:/cuprum/distribution/linux/install.sh), [update.sh](file:///d:/cuprum/distribution/linux/update.sh), [uninstall.sh](file:///d:/cuprum/distribution/linux/uninstall.sh)
  - `windows/`: [install.ps1](file:///d:/cuprum/distribution/windows/install.ps1), [update.ps1](file:///d:/cuprum/distribution/windows/update.ps1), [uninstall.ps1](file:///d:/cuprum/distribution/windows/uninstall.ps1)
- **Registry Files (`registry/`)**:
  - `138` canonical tools across `11` categories (`141` category entries deduplicating `verilator`, `iverilog`, `git`; `ANSYS` & `COMSOL` omitted).
  - Generator/validator scripts: `build_registry_data.py`, `export_tool_catalog.py`, `generate_verification_report.py`, `validate_registry.py`.
- **Test Suites**:
  - `tests/`: `9` `.py` files (`32` pytest test functions) + `3` orphaned `.pyc` caches under `tests/unit/__pycache__/` without source `.py` files.
  - `interfaces/python/tests/`: `6` `.py` files (`27` unit test functions).
  - `core/rust/crates/`: `21` test-containing files across all `18` crates (`43` total tests: `32` unit, `11` integration).
