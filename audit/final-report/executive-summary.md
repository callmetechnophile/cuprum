# Cuprum Audit Executive Summary

- **Audit Date**: `2026-12-13`
- **Audited Commit**: `34071b2` (`main`, `origin/main`, `fix/system-integration` fully merged)
- **Audit Scope**: Full source inspection (18 Rust crates, Python adapters/SDK, 138-tool registry, 16 Containerfiles, installers, CI workflows, 32 pytest + 43 Rust tests) + live probing inside Windows 11 & Debian 13.5 WSL2.
- **Production-Readiness Verdict**: **NOT PRODUCTION-READY (BLOCKED)** — 6 Critical and 13 High findings prevent end-to-end execution, standalone installation, and live cloud integration.

---

## 1. Actual Repository State
Cuprum has an extensive Rust workspace (`core/rust/Cargo.toml`, 18 crates compiling cleanly), a decoupled external Python adapter layer (`adapters/external_adapter.py`, `cuprum-api`), a 138-tool / 11-category machine-readable engineering registry (`registry/`), 11 base + 5 optional Containerfiles (`environments/`), one-command Windows/Linux bootstrap scripts (`distribution/`), and a test suite passing on local dev hosts (43/43 Rust tests passing; 28 passed, 4 skipped on both Windows & Debian `pytest`). However, several core runtime paths remain disconnected or incomplete underneath passing unit/IPC smoke tests.

## 2. Architecture Correctness Assessment
- **Core DAG**: Acyclic 18-crate Rust dependency graph (`version-discovery-engine` strictly isolated from container/installer crates).
- **Critical Architectural Breaks**:
  1. Standalone releases built by `distribution/common/package-release.sh` exclude `core/rust/Cargo.toml`, `adapters/`, `interfaces/python/`, and `environments/*/Containerfile`, breaking `cuprum doctor`, `container_build`, `tool install --execute`, `drive`, and `colab` in non-git installations (`ARCH-001`).
  2. Job execution (`start_job`) and progress streaming (`process_request_stream`) are stubbed in `ipc-server` / `cuprum-core`; `CuprumEngine::run_local_podman_job` has **0 callers** (`D-03`).
  3. Dual competing tool installation paths (`cuprum-core/src/installer.rs` vs `tool-library/src/installation_resolver.rs`) update different SQLite tables (`installed_tools` vs `tool_installations`), causing split-brain status (`ARCH-002`).

## 3. Rust / Python Boundary Compliance
- **Verified Clean**: Python contains **zero** `sqlite3` imports, Podman/Buildah process calls, OS/WSL diagnostics, or workload footprint math.
- **Residual Boundary Defects**:
  - `interfaces/python/cuprum_api/drive_adapter.py` still contains local `drive.yaml` / JSON snapshot / `.remote_conflict.*` disk writes and `BackgroundDriveSync` thread scheduling (`PY-BND-002`).
  - `adapters/podman/__init__.py` is a broken leftover importing deleted `.podman_adapter` (`PY-BND-001`), and `cuprum_api/__pycache__/` + `tests/unit/__pycache__/` hold orphaned `.pyc` bytecode.
  - `adapters/external_adapter.py:191` strips local persistence (`config_path=None`) without receiving Rust SQLite state, breaking `google_drive.sync_bidirectional` (`PY-DRV-001`).

## 4. Debian Environment Health (Live Observed)
- **Healthy**: Debian GNU/Linux 13.5 (trixie), WSL2 kernel `6.18.64.2`, systemd active PID 1, `AMD Ryzen 7 250` (16 logical cores), `11 GiB` RAM, `243 GiB` free on `D:\`, `Podman 5.4.2`, `Buildah 1.39.3`, `Skopeo 1.18.0`, `SQLite 3.46.1`, `Cargo 1.100.1`, `Python 3.13.5` (`.venv`), live Alpine rootless pull/run and Buildah build succeeded.
- **Defects Observed Live**:
  - `Debian` WSL2 VHDX resides on `C:` rather than `D:\Electronics\wsl`, and rootless Podman fills `/home/devgenius/.local/share/containers/storage` (C: VHDX) rather than `D:\Electronics` (`ARCH-005`, `NEW-07`).
  - `NVIDIA GeForce RTX 5050` (`8151 MiB`, `CUDA UMD Version: 13.4`) is present via `/dev/dxg`, yet `cuprumd.service` reports `"gpu": null` (missing `/usr/lib/wsl/lib` in systemd PATH) and `"cuda_version": null` (`"CUDA Version:"` parser mismatch, `NEW-01`).
  - `/mnt/d/Electronics/secrets/*` and `*.sqlite` expose `0777` permissions (`-rwxrwxrwx`) because `/etc/wsl.conf` lacks `[automount] options="metadata"` (`SEC-08`).
  - Cold-start race between WSL boot and `cuprumd.service` socket bind caused `cuprum env` failure (`os error 2`).

## 5. Container Execution Reliability
- Container command runners suffer a **pipe deadlock** when child stdout/stderr exceeds ~4–64 KB (`D-01`), blocking synchronous `buildah bud` builds inside Tokio's `Mutex<CuprumEngine>` (`D-02`).
- `cancel_job` never terminates child processes (`active_pids` never populated, `D-04`).
- Base Containerfiles (`environments/*/Containerfile`) lack `@sha256:` digest pins and `USER` directives (`SEC-07`), and `plan_podman_run` omits `--pids-limit`, `--cap-drop=ALL`, `--security-opt=no-new-privileges`, `--network=none`, and `enforce_hardware_access` (`D-08`).

## 6. Tool Library Completeness
- Registry schema/deduplication (`138` unique tools, `11` categories, `ANSYS`/`COMSOL` excluded) and metadata-only `14d` `version-discovery-engine` separation are structurally sound.
- However, `all 138` tools lack `latest_available_version`, `installed_version`, and size estimates (`verification-report.json`); installing any tool before `update check` records `"debian-trixie"`, breaking future SemVer comparisons (`NEW-03`); `cuprum tool install --execute` builds coarse category images rather than individual tools, marks `22+` absent tools installed, omits `verification_command` inside Podman, and drops `proprietary_restrictions` from `CatalogToolRecord` (`Agent 5`); `5` tools fail discovery adapter mapping (`NEW-02/Agent 5`); and full unauthenticated GitHub discovery (`116` tools) exceeds GitHub's `60 req/hr` limit.

## 7. Google Drive Security & Integration Status
- **Status: Non-functional end-to-end via Rust daemon; live tests blocked (no configured OAuth client creds)**.
- `external_adapter.py` crashes on `google_oauth.refresh` (`TypeError`, `PY-OAUTH-001`), discards PKCE verifier/state in `build_auth_url` (`PY-OAUTH-003`), fails `sync_bidirectional` via stateless `DriveAdapter` (`PY-DRV-001`), hardcodes `"default"` profile causing cross-user collisions (`SEC-09`), and falls back to `0777` DrvFs plaintext tokens when `powershell.exe` is off PATH (`SEC-08`). `drive.rs` tables lack `account_email` scoping (`NEW-06`).

## 8. Google Colab Integration Status
- **Status: Non-functional for auth/execution via Rust daemon; live execution blocked (no interactive Colab OAuth login)**.
- `google-colab-cli 0.8.1` is installed cleanly in Debian WSL2, but `colab_cli_adapter.py` runs non-existent `colab auth` (`--auth` flag regex false-positive, `PY-COLAB-001`), `execute_script` drops `--timeout`, `list_sessions` misparses Rich borders, `external_adapter.py` bypasses `GoogleColabCliAdapter` via static-False `ColabAdapter`, and Rust's allowlist rejects `google_colab.authenticate` (`part-d-reproductions.txt:18`).

## 9. Local Test Results (Exact Measured Counts)
- **Windows Rust (`cargo test --workspace`)**: 43/43 tests passed (0 failed).
- **Windows `pytest`**: `28 passed, 4 skipped` (skipped: Linux-only installer test, WSL2 DPAPI bridge test, live Google Drive OAuth, live Colab execution).
- **Debian 13 WSL2 Rust (`cargo test --workspace`)**: 43/43 tests passed (0 failed).
- **Debian 13 WSL2 `pytest`**: `28 passed, 4 skipped` (skipped: Windows `.NET` verify test, Windows Named Pipe test, live Google Drive OAuth, live Colab execution).
- **Critical Testing Caveat**: Podman/Buildah `container_manager` runtime execution of the 11 engineering Containerfiles, Windows `install.ps1` full WSL provisioning, `update.ps1`/`uninstall.ps1`, `version-check.sh`, and hardware passthrough are **untested**. Linux CI `.github/workflows/release.yml` will fail `test_live_unix_socket_daemon_integration` (`NEW-02`).

## 10. Security Findings Summary by Severity
- **Critical**: `0` standalone pure-exploit CVEs after Agent 8 scoping (operational security defects ranked High/Medium in security register; `PY-OAUTH-001/002/003`, `D-01/D-02/D-03`, `ARCH-001` are Critical reliability/correctness blockers).
- **High (7 Security)**: `SEC-01` (`install.ps1` unverified `install.sh`), `SEC-02` (empty `PINNED_RELEASE_CERT_PEM` & CI unsigned release mask), `SEC-03` (PowerShell-to-WSL quoting & `.cmd` `%*`), `SEC-06` (`backup.rs` optional SHA-256 / OOM / symlink follow + `external_adapter.py` path containment), `SEC-08` (WSL2 DPAPI `0777` DrvFs plaintext fallback + `PATH` hijack), `SEC-09` (cross-user `"default"` profile collision + IPC spoofing), plus `D-07`/`SEC-05` socket/pipe ACLs.
- **Medium (7 Security)**: `SEC-04`, `SEC-05`, `SEC-07`, `SEC-10`, `SEC-11`, `NEW-06` (`drive.rs` cross-account keys & secret filter), `D-08` (`-v` mount validation).
- **Low (1 Security)**: `SEC-12` (hardcoded `devgenius` / `/mnt/d/cuprum` packaged in `installer/systemd/cuprum-version-check.service`; **zero real secrets or tokens found in Git history**).

## 11. Critical Architectural Risks
1. `D-03`: Unwired simulation execution (`start_job` stub + unwired `run_local_podman_job`) + `D-01` pipe deadlock + `D-02` Tokio Mutex starvation.
2. `ARCH-001`: Standalone release tarballs cannot pass `cuprum doctor`, invoke `external_adapter.py`, or build Containerfiles.
3. `Agent 5`: Coarse category builds misreporting 22+ absent tools as installed while bypassing proprietary restrictions and verification commands.
4. `PY-OAUTH/DRV/COLAB`: Live OAuth refresh `TypeError`, stateless Drive sync errors, non-existent `colab auth`, and DrvFs `0777` token fallback.

## 12. Prioritized Remediation Backlog (High-Level)
1. **P0 (Execution & Concurrency)**: Fix subprocess pipe draining (`D-01`), move blocking work off `Mutex<CuprumEngine>` (`spawn_blocking`, `D-02`), wire `start_job`/`cancel_job`/`stream` to real process-group-managed Podman execution (`D-03`, `D-04`).
2. **P0 (Security & Integrity)**: Fix `backup.rs` integrity/symlinks/SQLite path (`D-05`, `SEC-06`), enforce `install.sh.sig` verification + PowerShell quoting (`SEC-01`, `SEC-03`), disallow `0777` DrvFs plaintext token fallback (`SEC-08`), add Windows Named Pipe DACL (`SEC-05`).
3. **P1 (Packaging, Env & CI)**: Ship portable runtime assets in `package-release.sh` & fix `environment-engine` standalone discovery (`ARCH-001`), add `/usr/lib/wsl/lib` + `"CUDA UMD Version:"` (`NEW-01`), fix CI test gate & release signing (`SEC-02`, `NEW-02`), unify `installer/` + `distribution/` (`ARCH-005`).
4. **P1 (Tool Library & Drive/Colab)**: Unify `installer.rs` + `tool-library` (`ARCH-002`), enforce `proprietary_restrictions` + in-container `verification_command` + fix `"debian-trixie"` version (`NEW-03`), repair `external_adapter.py` (`refresh_access_token`, stateful Drive SQLite sync, `account_email` isolation, `google-colab-cli 0.8.1` flags).

## 13. Components Safe to Retain
- Rust DAG crates: `registry-engine`, `resolver-engine`, `execution-policy`, `storage-manager`, `result-manager`, `telemetry-engine`, `transfer-manager`, `colab-manager`, and the `version-discovery-engine` metadata-only design (with timeout/tag fixes).
- Registry schemas (`registry/schema/*.schema.json`), `138`-tool canonical deduplication & `ANSYS`/`COMSOL` exclusion, and `.gitignore` credential hygiene.

## 14. Components Requiring Redesign / Consolidation
- `ipc-server` concurrency & execution lifecycle + `cuprum-core` (`installer.rs`, `backup.rs`, `drive.rs`, `external_adapter.rs`).
- `tool-library` per-tool provisioning & verification model (moving beyond coarse category `:latest` tagging).
- `distribution/` vs `installer/` unified packaging & signing pipeline (`.github/workflows/release.yml`, `package-release.sh`, `install.ps1`, `install.sh`).
- `interfaces/python/cuprum_api/drive_adapter.py` + `adapters/external_adapter.py` + `adapters/google-colab/colab_cli_adapter.py`.

## 15. Components Currently Missing
- Per-tool layer/verification build mechanism inside containers and verified runtime image digests for all 11 categories.
- Real-time log/progress streaming pump for running Podman containers.
- Signed/pinned production release certificate in GitHub Secrets + published `v*` GitHub Release.
- Automated tests for `ContainerManager` against real category Containerfiles, Windows `install.ps1` WSL flow, and GPU/USB hardware passthrough.

## 16. Production-Readiness Assessment
**Blocked / Alpha Developer Preview Only.** Not safe for independent engineering users until P0 and P1 defects above are remediated and re-verified on clean Debian 13 and Windows 11 machines without mocks.
