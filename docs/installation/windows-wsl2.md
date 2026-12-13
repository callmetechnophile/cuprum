# Cuprum Installation & WSL2 Configuration

## Storage Layout

- **Installation Root**: `D:\Electronics`
  - `D:\Electronics\projects\` — User electronics engineering projects (protected from automated cleanup)
  - `D:\Electronics\results\` — Simulation outputs and provenance manifests (protected from automated cleanup)
  - `D:\Electronics\podman\storage\` — Podman OCI graphroot
  - `D:\Electronics\registry\` — Validated registry schemas and JSON data
  - `D:\Electronics\cache\` — Staging and temporary cache (governed by 50 GB logical budget)
- **Packages & Caches Root**: `D:\Packages`
  - `CARGO_HOME=D:\Packages\cargo`
  - `PIP_CACHE_DIR=D:\Packages\pip`
  - `UV_CACHE_DIR=D:\Packages\uv`

## Installer Scripts

1. **Preview (`-WhatIf`)**:
   ```powershell
   .\installer\install.ps1 -WhatIf
   ```
2. **Provisioning**:
   - `installer\configure-wsl.ps1` inspects `HKCU:\Software\Microsoft\Windows\CurrentVersion\Lxss` for an existing WSL2 Debian distribution and reuses it without overwriting.
   - If importing a fresh Debian 13 Minimal rootfs tarball, pass `-DebianTarballPath <path-to-debian13.tar.xz>`.
3. **Building Container Category Images (inside Debian WSL2)**:
   ```bash
   buildah bud -f environments/tcad/Containerfile -t localhost/cuprum-tcad:latest environments/tcad
   ```
4. **Starting the Rust Core Daemon (inside Debian WSL2)**:
   ```bash
   cd /mnt/d/cuprum/core/rust
   CARGO_HOME=/mnt/d/Packages/cargo cargo run -p ipc-server --bin cuprumd
   ```
5. **Uninstalling Safely**:
   `.\installer\uninstall.ps1` removes `bin\` and `cache\` under `D:\Electronics` while preserving `projects\` and `results\`.
