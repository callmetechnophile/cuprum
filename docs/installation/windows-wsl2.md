# Cuprum Installation & WSL2 Configuration

## Storage Layout

- **Installation Root**: `D:\Electronics`
  - `D:\Electronics\projects\` — User electronics engineering projects (protected from automated cleanup)
  - `D:\Electronics\results\` — Simulation outputs and provenance manifests (protected from automated cleanup)
  - `D:\Electronics\podman\storage\` — Podman OCI cache / staging
  - `D:\Electronics\registry\` — Validated registry schemas, SQLite stores, and JSON data
  - `D:\Electronics\cache\` — Staging and temporary cache (governed by 50 GB logical budget)
- **Packages & Caches Root**: `D:\Packages`
  - `CARGO_HOME=D:\Packages\cargo`
  - `PIP_CACHE_DIR=D:\Packages\pip`
  - `UV_CACHE_DIR=D:\Packages\uv`

## Canonical Windows Administrator Installer

`installer\windows\Install-Cuprum.ps1` is the canonical Windows bootstrapper (`installer\install.ps1` delegates directly to it; `distribution\windows\install.ps1` provides standalone signed GitHub Release download & cryptographic verification before delegating inside Debian):

1. **Dry-Run Preview (`-DryRun`)**:
   ```powershell
   .\installer\windows\Install-Cuprum.ps1 -DryRun -InstallRoot D:\Electronics
   ```
2. **Full Provisioning (Admin UAC Elevation)**:
   - Reuses an existing compatible WSL2 Debian distribution without overwriting user data (`WslProvisioner.ps1`).
   - Validates `dependencies\python-requirements.lock` strictly and delegates pod dependency resolution to `cuprum resolve-pod --offline` (`DependencyResolver.ps1`).
   - Installs common Debian 13 APT packages and isolated PEP 668 `/opt/cuprum/venv` cleanly inside Debian.
3. **Standalone Signed Release Packaging & CycloneDX SBOM**:
   - `distribution\common\package-release.sh` builds reproducible archives including `dependencies/` and generates `sbom.cdx.json` + signed `manifest.json` validated by `release-manifest.schema.json`.
   - `.\installer\windows\Install-Cuprum.ps1 -VerifyOnly` (via `distribution\windows\install.ps1`) verifies RSA-SHA256 signatures and SHA-256 digests fail-closed before execution.
4. **Health & Diagnostics**:
   - Run `cuprum doctor`, `cuprum diagnostics`, and `cuprum resolve-pod <pod> --offline` at any time.
5. **Uninstalling Safely**:
   - `.\installer\uninstall.ps1` delegates to `Install-Cuprum.ps1 -Uninstall`, removing `bin\` and `cache\` while preserving `projects\`, `results\`, `backups\`, and `registry\`.
