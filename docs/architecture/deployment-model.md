# Linux & WSL2 Deployment Model

Cuprum operates as a **distribution-agnostic Linux control plane** executing isolated per-tool rootless OCI containers (`podman`, `buildah`, `skopeo`) with user-owned storage paths. **Debian 13 (Trixie, `amd64`)** is Cuprum's **Tier 1 (Tested)** reference platform — not a mandatory host OS exclusivity constraint. Windows 11 is strictly a thin WSL2 launcher and DPAPI secret host; native Linux hosts skip WSL2 provisioning completely.

## Storage Locations

- **Packages & Caches**: Stored under `D:\Packages` (mapped to `/mnt/d/Packages` inside WSL2) or `/var/cache/cuprum` / user cache on native Linux (`cargo-linux`, `rustup-linux`, `apt-cache`, `pip`, `uv`, `downloads`).
- **Configurable Workstation Paths**:
  - `workspace_root` (default `/mnt/d/Electronics` in WSL2, `$HOME/Cuprum` on native Linux)
  - `projects_root` (`<workspace_root>/projects` or custom user path)
  - `results_root` (`<workspace_root>/results` or custom user path)
  - `wsl_storage_root` (optional custom directory for WSL2 rootfs storage)

## Non-Destructive Provisioning Rules

1. Never overwrite an existing compatible Linux WSL2 distribution (`Debian`, `Ubuntu`, `Fedora`, `RockyLinux`, `AlmaLinux`, `Arch`, `openSUSE`, `Alpine`).
2. Never import a `.iso` directly into WSL2; validate rootfs archives (`.tar`, `.tar.gz`, `.tar.xz`, `.wsl`).
3. Detect native Linux (`/proc/version` lacking `microsoft` and empty `WSL_DISTRO_NAME`) to skip `/etc/wsl.conf` edits and PowerShell bridges.
4. Detect host OS & package manager via `/etc/os-release` and `HostPlatform` (`apt`, `dnf`/`dnf5`/`microdnf`, `pacman`, `zypper`, `apk`, `xbps`, `emerge`, `nix`) and install shared host runtime prerequisites (`podman`, `buildah`, `skopeo`, `uidmap`/`shadow`, `slirp4netns`, `fuse-overlayfs`, `sqlite3`, `python3` venv + optional `cuprumd.service`) cleanly.
5. Treat systemd as optional when PID 1 is `openrc`, `runit`, `s6`, `sysvinit`, or a minimal container/WSL init.

## 3. Linux & WSL2 Bootstrap Flow

```mermaid
flowchart TD
    Start["Start Installer"] --> HostOS{"Host OS?"}
    HostOS -->|"Native Linux (Tier 1/2)"| SkipWSL["Skip WSL2 Checks & /etc/wsl.conf"]
    HostOS -->|"Windows 11"| CheckWSL["Inspect HKCU Lxss for compatible WSL2 Linux distro"]
    CheckWSL -->|"Exists (version 2)"| ReuseWSL["Reuse existing WSL2 distro cleanly"]
    CheckWSL -->|"Absent"| CheckAuth{"AuthorizeDebianInstall & Rootfs Tarball?"}
    CheckAuth -->|"ISO rejected / unauthorized"| Stop["Stop safely with explicit guidance"]
    CheckAuth -->|"Verified rootfs archive"| ImportWSL["wsl --import into WslStorageRoot"]
    SkipWSL --> Provision["Run installer/provision-linux.sh (auto PM + cap check)"]
    ReuseWSL --> Provision
    ImportWSL --> Provision
    Provision --> Services["Install podman, buildah, skopeo, /opt/cuprum/venv, optional cuprumd.service"]
```
