# Cuprum Debian 13 & Local Environment Audit

**Scope**: Live inspection of Windows 11 host, WSL2 subsystem, and Debian 13.5 (`trixie`) runtime environment ([raw-debian-probe.txt](file:///d:/cuprum/audit/local-environment/raw-debian-probe.txt), [live-debian-tests.txt](file:///d:/cuprum/audit/evidence/live-debian-tests.txt), [part-d-reproductions.txt](file:///d:/cuprum/audit/evidence/part-d-reproductions.txt)).

---

## 1. Debian Installation & Provisioning Flow

```mermaid
flowchart TD
    Start["Windows User or Debian User"] --> CheckHost{"Host OS?"}
    CheckHost -->|"Windows 11"| WinPS["distribution/windows/install.ps1"]
    CheckHost -->|"Native Debian"| LinSh["distribution/linux/install.sh"]
    WinPS -->|"Detect WSL2 & Debian"| CheckWSL{"Existing Debian 13?"}
    CheckWSL -->|"No"| InstallWSL["wsl --install -d Debian (Prompt Root / Elevation)"]
    CheckWSL -->|"Yes"| ReuseWSL["Reuse Existing Debian Distro"]
    InstallWSL --> FetchInstall["Download install.sh (BUG SEC-01: install.sh.sig unverified)"]
    ReuseWSL --> FetchInstall
    FetchInstall -->|"wsl.exe bash -lc"| LinSh
    LinSh --> VerifyOS{"Verify /etc/os-release == Debian?"}
    VerifyOS -->|"No"| Abort["Stop Safely (Unsupported Distro)"]
    VerifyOS -->|"Yes"| VerifySig["Verify Manifest & Tarball SHA-256 + Cert (SEC-02: PINNED_CERT empty)"]
    VerifySig --> SetupPodman["Configure Rootless Podman & Buildah (ARCH-005: storage.conf drift)"]
    SetupPodman --> StartSvc["Enable cuprumd.service & cuprum-version-check.timer (14d)"]
    StartSvc --> Health["Run cuprum doctor"]
```

---

## 2. Live Host & Hardware Inventory (Measured)

| Component | Live Measured Value | Status & Defect Notes |
|---|---|---|
| **Windows OS** | `Microsoft Windows NT 10.0.29716.0` (`X64`) | Verified via PowerShell probe |
| **WSL Subsystem** | WSL `3.1.0.0`, Kernel `6.18.64.2-1`, WSLg `1.0.79` | Operational |
| **Registered Distros** | `Debian` (WSL2), `docker-desktop` (WSL2) | **Defect**: `Debian` BasePath is on `C:\Users\worka\AppData\Local\wsl\{e5d80012-...}` instead of `D:\Electronics\wsl` |
| **Debian Release** | `Debian GNU/Linux 13 (trixie)`, version `13.5` | Matches required Debian 13 target |
| **Linux Kernel** | `6.18.64.2-microsoft-standard-WSL2 x86_64` | Functional with systemd PID 1 active |
| **CPU** | `AMD Ryzen 7 250 w/ Radeon 780M Graphics` (`8` cores / `16` threads) | Verified via `lscpu` |
| **Memory & Swap** | `11 GiB` RAM (`~10 GiB` free/avail), `3.0 GiB` swap | Adequate for local workflows; headroom constrained for multi-container heavy builds |
| **Storage (`df -h`)** | `/` VHDX `1007G` (`955G` free), `/mnt/d` `353G` (`243G` free) | **Defect**: Podman image store writes to C: VHDX rather than `D:\Electronics` |
| **GPU & CUDA** | `NVIDIA GeForce RTX 5050 Laptop GPU` (`8151 MiB` VRAM), Driver `615.78.05` / KMD `617.42`, `CUDA UMD Version: 13.4` | `/dev/dxg` and `/usr/lib/wsl/lib/libcuda.so*` present; **Defect NEW-01** makes `cuprumd` report `gpu: null` |
| **Toolchain** | `podman 5.4.2`, `buildah 1.39.3`, `skopeo 1.18.0`, `sqlite3 3.46.1`, `git 2.47.3`, `cargo 1.100.1`, `/opt/cuprum/venv/bin/python` (`3.13.5`), `google-colab-cli 0.8.1` | All installed and version-probed inside Debian 13.5 |
| **systemd Units** | `cuprumd.service` active (PID `223`), `cuprum-version-check.timer` (`14d`, `Persistent=true`) active | **Defect**: Cold-boot race (`cuprum.sock` missing immediately after boot) |

---

## 3. Environment & Integration Defects Identified Live

1. **`NEW-01` — Systemd GPU & CUDA Detection Blindness**: `cuprumd.service` runs without `/usr/lib/wsl/lib` on `PATH`, so `environment-engine` fails to find `nvidia-smi` (`"gpu": null`). Even with `/usr/lib/wsl/lib` added to `PATH`, [environment-engine/src/lib.rs](file:///d:/cuprum/core/rust/crates/environment-engine/src/lib.rs#L373-L428) matches `"CUDA Version:"` rather than `"CUDA UMD Version:"`, leaving `"cuda_version": null` despite `CUDA UMD Version: 13.4` ([raw-debian-probe.txt](file:///d:/cuprum/audit/local-environment/raw-debian-probe.txt#L54), [part-d-reproductions.txt](file:///d:/cuprum/audit/evidence/part-d-reproductions.txt#L12)).
2. **WSLg Display Detection False Negative**: Live WSLg exposes both `/mnt/wslg/.X11-unix/X0` and `/run/user/1000/wayland-0`, yet `cuprum env` returned `"gui_display_available": false` because `DISPLAY` / `WAYLAND_DISPLAY` were unset in non-WSLg shell/service environments.
3. **NTFS DrvFs `0777` Secrets Exposure**: `/etc/wsl.conf` contains only `[boot]\nsystemd=true` and omits `[automount]\noptions="metadata"`. Live `stat` on `/mnt/d/Electronics/registry/cuprum_state.sqlite`, `/mnt/d/Electronics/secrets/google-oauth-client.json`, and `/mnt/d/Electronics/secrets/tokens` reported `0777` (`-rwxrwxrwx`).
4. **Podman Graphroot Location Drift (`ARCH-005` + `NEW-07`)**: `/home/devgenius/.config/containers/storage.conf` is absent, so live rootless Podman uses `/home/devgenius/.local/share/containers/storage` (inside the `C:` VHDX) while `environment-engine` checks hardcoded `/mnt/d/Electronics/podman/storage` rather than `podman info --format '{{.Store.GraphRoot}}'`.
5. **`cuprumd.service` Startup Race (`D-07`)**: Early `wsl.exe` user invocations of `cuprum env` after cold boot fail with `os error 2` because `cuprumd` announces readiness before socket creation and lacks systemd socket activation (`cuprumd.socket`) or retry backoff in the CLI.
