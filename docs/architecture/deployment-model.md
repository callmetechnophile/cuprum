# Debian Deployment Model

Cuprum standardizes execution on Debian 13 (Trixie) with rootless containers and user-owned storage paths. Windows 11 is strictly a thin WSL2 launcher and DPAPI secret host; native Debian skips WSL installation completely.

## Storage Locations

- **Packages & Caches**: Stored under `D:\Packages` (mapped to `/mnt/d/Packages` inside WSL2) or `/var/cache/cuprum` / user cache on native Debian (`cargo-linux`, `rustup-linux`, `apt-cache`, `pip`, `uv`, `downloads`).
- **Configurable Workstation Paths**:
  - `workspace_root` (default `/mnt/d/Electronics` in WSL2, `$HOME/Cuprum` on native Debian)
  - `projects_root` (`<workspace_root>/projects` or custom user path)
  - `results_root` (`<workspace_root>/results` or custom user path)
  - `wsl_storage_root` (optional custom directory for WSL2 rootfs storage)

## Non-Destructive Provisioning Rules

1. Never overwrite an existing compatible `Debian` WSL2 distribution.
2. Never import a `.iso` directly into WSL2; validate rootfs archives (`.tar`, `.tar.gz`, `.tar.xz`, `.wsl`).
3. Detect native Debian (`/proc/version` lacking `microsoft` and empty `WSL_DISTRO_NAME`) to skip `/etc/wsl.conf` edits and PowerShell bridges.
4. Install `podman`, `buildah`, `skopeo`, `passt`, `uidmap`, `sqlite3`, and Python `venv` + `cuprumd.service` cleanly.

## 3. Debian Bootstrap Flow

```mermaid
flowchart TD
    Start["Start Installer"] --> HostOS{"Host OS?"}
    HostOS -->|"Native Debian 13"| SkipWSL["Skip WSL2 Checks & /etc/wsl.conf"]
    HostOS -->|"Windows 11"| CheckWSL["Inspect HKCU Lxss for existing Debian WSL2"]
    CheckWSL -->|"Exists (version 2)"| ReuseWSL["Reuse existing Debian distro cleanly"]
    CheckWSL -->|"Absent"| CheckAuth{"AuthorizeDebianInstall & Rootfs Tarball?"}
    CheckAuth -->|"ISO rejected / unauthorized"| Stop["Stop safely with explicit guidance"]
    CheckAuth -->|"Verified rootfs archive"| ImportWSL["wsl --import into WslStorageRoot"]
    SkipWSL --> Provision["Run installer/provision-debian13.sh"]
    ReuseWSL --> Provision
    ImportWSL --> Provision
    Provision --> Services["Install podman, buildah, skopeo, /opt/cuprum/venv, cuprumd.service"]
```
