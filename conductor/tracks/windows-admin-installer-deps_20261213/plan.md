# Implementation Plan — Windows Administrator Installer & Complete Tool Dependency Discovery

## Phase Status Overview
- [x] **Phase 1: Repository & Tool Source Audit** (`138` tools audited via live Debian 13 `apt-cache`, PyPI JSON, npm, crates.io, GitHub release redirects)
- [x] **Phase 2 & 7: Centralized Dependency Manifests & Audit Reports** (`dependencies/*.yaml`, `dependencies/python-requirements.lock`, `reports/dependency-audit/*`)
- [x] **Phase 3: Windows PowerShell Administrator Bootstrapper** (`installer/windows/*.ps1`)
- [x] **Phase 4: Common Foundation Installer (APT + Isolated Python Venv)** (`provision.rs`, `installer/provision-debian13.sh`, `PackageInstaller.ps1`, `/opt/cuprum/venv`)
- [x] **Phase 5 & 6: Pod-Specific Dependency Resolution, Container Venv Isolation & Podman/Buildah/Skopeo Verification** (`resolver-engine`, `container-manager`, all `environments/*/Containerfile*`, `/opt/cuprum/pods/<pod>/venv`)
- [x] **Phase 8: `cuprum doctor` & Pod-Specific Preflight (`PASS`/`FAIL`/`WARNING`/`UNVERIFIED`/`NOT CONFIGURED`)** (`cuprum-core`, `ipc-server`, `cuprum-cli`)
- [x] **Phase 9: Verification Tests & Bounded Ralph Loop Sign-Off** (Windows 11 + Debian 13.5 WSL2 full Rust/Pytest/live E2E + independent adversarial review completed)

---

## Detailed Execution Steps (Upon User Plan Confirmation)

### Step 1 — Phase 3: Windows PowerShell Administrator Bootstrapper (`installer/windows/`)
Create modular, argument-safe PowerShell 5.1+ scripts under `installer/windows/`:
1. `InstallationLogger.ps1`: Structured JSON/transcript logger under `D:\Electronics\logs\installer-*.log` capturing package name, version, source, and exit codes (redacting any sensitive env/token strings).
2. `Elevation.ps1`: `Test-IsAdministrator`, `Invoke-ElevatedInstaller` using `Start-Process -FilePath ... -ArgumentList ... -Verb RunAs -PassThru -Wait`; catches UAC cancel (`NativeErrorCode -eq 1223` / `OperationCanceledException`) returning distinct non-zero exit code (`5` / explicit cancellation message) and propagates real elevated child `ExitCode`.
3. `Preflight.ps1`: Verifies Windows 11 OS version, architecture (`AMD64`/`ARM64`), virtualization firmware (`Win32_Processor` / `systeminfo`), free disk space on selected install drive (`D:\Electronics`), and checks `Microsoft-Windows-Subsystem-Linux` & `VirtualMachinePlatform`.
4. `WslProvisioner.ps1`: Idempotently enables missing WSL2 features only when elevated, sets `wsl --set-default-version 2`, detects existing compatible Debian 13 distribution (never overwrites!), installs/imports Debian 13 if missing, configures `/etc/wsl.conf` (`systemd=true`) + `/etc/subuid` & `/etc/subgid` cleanly via base64/single-quoted argv without unsafe shell string interpolation.
5. `DependencyResolver.ps1`: Reads `dependencies/common-packages.yaml`, `language-runtimes.yaml`, `system-packages.yaml`, `python-requirements.lock`, `tool-dependencies.yaml`, and `dependency-conflicts.yaml`; resolves common vs pod transitive closures and checks conflicts cleanly.
6. `PackageInstaller.ps1`: Executes idempotent common foundation APT + `/opt/cuprum/venv` installs inside WSL2 (`--no-install-recommends`, `Dir::Cache::Archives` on `D:\Packages`), checks installed versions before modifying (never downgrades compatible runtimes), and delegates pod-specific installs.
7. `Recovery.ps1`: Checkpoints installer phases, recovers cleanly from interrupted installs, repairs broken symlinks/sockets, and ensures uninstallation removes binaries/caches while preserving user `projects/`, `results/`, `backups/`, and `registry/` data.
8. `Install-Cuprum.ps1`: Main entrypoint wiring Phases 1–14, updating `distribution/windows/install.ps1` wrapper / `installer/install.ps1` interoperability cleanly, and refusing to report ready unless mandatory checks pass.

### Step 2 — Phase 4, 5 & 6: Rust Resolver/Installer, Isolated Container Venvs & Common Foundation Provisioning
*(Query Context7 for up-to-date `serde_yaml` / `rusqlite` / Podman/Buildah docs before editing Rust/Containerfiles.)*
1. Update `core/rust/crates/cuprum-core/src/provision.rs` & `installer/provision-debian13.sh` to use `dependencies/common-packages.yaml` & `dependencies/python-requirements.lock` (`python3`, `python3-venv`, `python3-pip`, `podman`, `buildah`, `skopeo`, `uidmap`, `passt`, `slirp4netns`, `fuse-overlayfs`, `sqlite3`, `git`, `curl`, `ca-certificates`) inside `/opt/cuprum/venv`.
2. Extend `core/rust/crates/resolver-engine` & `tool-library` to parse `dependencies/tool-dependencies.yaml` and `dependencies/dependency-conflicts.yaml`, calculate transitive dependency closures per pod or selected tool subset, reject incompatible constraints, and verify per-tool binaries (never marking a tool `installed` solely because its category image exists).
3. Update `environments/*/Containerfile*` to replace global `pip install --break-system-packages` with isolated per-pod `/opt/cuprum/pods/<pod>/venv` environments + locked Python requirements (`dependencies/python-requirements.lock`), ensuring zero system Python mutation and documenting optional/source layers cleanly (`CONFLICT-01`, `CONFLICT-04`, `CONFLICT-05`).
4. Add rootless Podman verification (`unshare id`, UID map, `fuse-overlayfs` storage, `--network=none` + bridge networking, `buildah`, `skopeo`, mount permissions, CPU/memory cgroup limits) inside `container-manager`.

### Step 3 — Phase 8: `cuprum doctor` & Pod Preflight Validation
1. Expand `cuprum doctor` and add `cuprum preflight <pod|tool>` across `cuprum-core`, `ipc-server`, and `cuprum-cli` returning explicit `PASS`, `FAIL`, `WARNING`, `UNVERIFIED`, and `NOT CONFIGURED` statuses covering:
   - Common Debian runtime & isolated `/opt/cuprum/venv` integrity (`import jsonschema, yaml, google.auth`)
   - Transitive dependency graph resolution & conflict check
   - Container image digest + per-tool executable `--version` check
   - Rootless Podman userns, storage, mounts, and config validity
   - Non-blocking optional status for GPU / Google Drive / Google Colab.

### Step 4 — Phase 9: Comprehensive Testing & Bounded Ralph Loop
1. Add PowerShell unit/integration tests (`tests/integration/test_windows_admin_installer.py` / Pester-style PS assertions for AST syntax, UAC elevation/cancel handling, preflight checks, recovery, uninstall preservation).
2. Add Rust + pytest tests covering common vs pod closure resolution, conflict detection, isolated Python venvs in containers, rootless Podman/Buildah/Skopeo live verification, `cuprum doctor` & `cuprum preflight` states, and live Debian end-to-end containerized workload execution & output preservation.
3. Run bounded Ralph Loop verification on both Windows 11 and Debian 13.5 WSL2 plus independent review before finalizing.

## Handoff Summary (Model Routing & Modular Context)
- **Authoritative Discovery State Already Committed/Saved:** `dependencies/*` (6 files) & `reports/dependency-audit/*` (5 files) capture live Debian 13 `apt-cache` + PyPI JSON + crates/npm/GitHub findings for all 138 tools.
- **Modular Implementation Split:** Track A (`installer/windows/*.ps1`), Track B (`resolver-engine` + `provision.rs` + `container-manager` + `ipc-server` preflight), Track C (`environments/*/Containerfile` venv isolation), Track D (cross-platform tests & live E2E). Each track can be reviewed or handed off independently against `dependencies/tool-dependencies.yaml` & `spec.md`.
