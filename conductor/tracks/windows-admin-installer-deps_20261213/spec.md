# Specification — Windows Administrator Installer & Complete Tool Dependency Discovery

## 1. Scope & Non-Negotiable Constraints
- **Active Scope:** Windows 11 PowerShell Administrator bootstrapper (`installer/windows/*.ps1`), Debian 13 WSL2 provisioning & systemd configuration, centralized dependency discovery/manifests (`dependencies/*`), dependency audit reporting (`reports/dependency-audit/*`), common foundation idempotent installation (`apt` + isolated `/opt/cuprum/venv`), pod-specific dependency closure & conflict isolation, rootless Podman/Buildah/Skopeo validation, and `cuprum doctor` + pod preflight validation (`PASS`, `FAIL`, `WARNING`, `UNVERIFIED`, `NOT CONFIGURED`).
- **Deferred Scope:** Native non-WSL Debian APT distribution, APT repository hosting, independent Linux desktop installer.
- **Architectural Ownership:** Windows PowerShell handles host elevation and WSL2 provisioning only. Debian 13 inside WSL2 is the sole execution target. Rust owns local system state, resolver/conflict validation, Podman/Buildah/Skopeo execution, SQLite tracking, and CLI preflight. Rootless user execution is mandatory for `cuprumd` and all ordinary containers.

## 2. Phase 1 & 2 Completed Discovery Baseline
- **138 Registered Tools Audited:** `VERIFIED=103`, `PARTIALLY VERIFIED=32`, `LICENSE RESTRICTED=3` (`saleae_logic`, `vscode_server`, commercial `ovito` Pro).
- **Authoritative Sources Verified:** Live Debian 13 (`trixie-slim`) `apt-cache policy`/`show` across 105 APT packages (`104` present, `openems` absent from Trixie main alongside `elmerfem-csc` and `magic`), PyPI JSON metadata across 48 Python packages, crates.io (`probe-rs-tools 0.32.0`, `typst-cli 0.15.1`), npm (`@mermaid-js/mermaid-cli 12.2.0`), and GitHub release tags.
- **Verified Key Conflicts (`dependencies/dependency-conflicts.yaml`):**
  1. `CONFLICT-01`: `@mermaid-js/mermaid-cli 12.2.0` requires `node >= 22.13.0`, whereas Debian 13 APT ships `nodejs 20.19.2`.
  2. `CONFLICT-02`: Existing `environments/*/Containerfile*` invoke `pip install --break-system-packages` globally instead of isolated virtual environments.
  3. `CONFLICT-03`: Modern PyPI stack (`ansible-core 2.22.1 >=3.13`, `numpy 2.5.5 / scipy 1.18.1 / jax 0.12.1 >=3.12`) mandates Debian 13 Python `3.13.5` (incompatible with Debian 12 Python `3.11`).
  4. `CONFLICT-04`: `elmer_fem`, `magic_vlsi`, and `openems` have `Candidate: (none)` in Debian 13 main APT and require isolated upstream source layers.
  5. `CONFLICT-05` / `CONFLICT-06`: Legacy EDA packages (`pcb-tools 0.1.6`, `flatcam`) conflict with NumPy `2.x` (`scipy`/`ovito`), and `openhtf` vs `onnxruntime` declare differing `protobuf` floors -> mandate per-pod venv/container isolation.

## 3. Target Functional Requirements (Phases 3–9)
1. **`installer/windows/` PowerShell Modules:**
   - `Elevation.ps1`: Detect Windows Administrator token; relaunch via `Start-Process -Verb RunAs` preserving original script path & arguments; wait and return actual exit code; return distinct explicit cancellation error if UAC is declined (`Win32Exception` `1223`).
   - `Preflight.ps1`: Detect Windows 11 build/version, CPU arch (`AMD64`/`ARM64`), Hyper-V/hardware virtualization firmware support, free disk space on selected drive (`D:\Electronics`), and optional Windows features (`Microsoft-Windows-Subsystem-Linux`, `VirtualMachinePlatform`).
   - `WslProvisioner.ps1`: Detect/enable WSL2, reuse existing compatible Debian 13 distro (never overwrite existing distros), or import verified Debian rootfs archive; configure `/etc/wsl.conf` (`systemd=true`) cleanly without unsafe shell interpolation.
   - `DependencyResolver.ps1` & `PackageInstaller.ps1`: Parse `dependencies/*.yaml` & `dependencies/python-requirements.lock`; resolve common vs pod closures; check already installed compatible APT/venv versions cleanly (never silently downgrade); install common APT packages + isolated `/opt/cuprum/venv` cleanly via validated WSL argument arrays.
   - `InstallationLogger.ps1` & `Recovery.ps1`: Structured installation logging (versions, package sources, checksums) and idempotent retry/checkpoint recovery without corrupting user projects/configs.
   - `Install-Cuprum.ps1`: Entrypoint orchestrating Steps 1–14, reporting Ready ONLY when all mandatory checks & acceptance gates pass.
2. **Pod-Specific Dependency Closure, Container Isolation & Tool Readiness:**
   - Upgrade `resolver-engine` / `tool-library` / `cuprum-core` / `container-manager` to consume `dependencies/tool-dependencies.yaml` & `dependencies/dependency-conflicts.yaml`, calculate transitive dependency closures per pod/workload, verify missing deps & conflicts before modification, use isolated per-pod Python venvs (`/opt/cuprum/pods/<pod>/venv`) in `environments/*/Containerfile*` (eliminating global `--break-system-packages`), wire optional layers (`Containerfile.optional`) where authorized, and require individual tool verification before marking a tool `installed`.
3. **Preflight & `cuprum doctor` Enhancement:**
   - Upgrade `cuprum doctor` and add pod-specific preflight command (`cuprum preflight <pod|tool>`) returning deterministic `PASS`, `FAIL`, `WARNING`, `UNVERIFIED`, and `NOT CONFIGURED` statuses across common runtime, dependency graph resolution, shared libraries, binary version check, Podman rootless namespaces (`subuid`/`subgid`, storage driver, container networking, Buildah, Skopeo), mount permissions, and runtime config while keeping optional GPU/Drive/Colab non-blocking.
4. **Testing & Acceptance Gates (Bounded Ralph Loop, Max 10 Iterations):**
   - Full Pester / PowerShell AST + elevation/UAC mocks + Debian WSL2 idempotent common/pod installation, conflict detection, isolated venv verification, rootless Podman/Buildah/Skopeo live tests, upgrade/recovery/uninstall data-preservation tests, and real end-to-end containerized workload proof.
