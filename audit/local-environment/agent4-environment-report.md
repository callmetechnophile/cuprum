# Agent 4: Debian 13 WSL2 & Windows Host Live Environment Audit Report

All metrics below are directly measured on the live host and Debian 13 WSL2 instance.

## 1. Host & WSL2 Platform
- **Windows Host**: `Microsoft Windows NT 10.0.29716.0`, Architecture `X64` (`amd64`).
- **WSL Versions**: WSL `3.1.0.0`, Kernel `6.18.64.2-1`, WSLg `1.0.79`.
- **Registered WSL Distributions (`HKCU:\Software\Microsoft\Windows\CurrentVersion\Lxss`)**:
  - `Debian` (WSL2): stored at `C:\Users\worka\AppData\Local\wsl\{e5d80012-e12a-476f-8c57-b6f5e359de31}` (still on `C:` rather than `D:\Electronics\wsl`).
  - `docker-desktop` (WSL2): `\\?\C:\Users\worka\AppData\Local\Docker\wsl\main`.
- **Linux Environment (`/etc/os-release`, `uname -a`)**:
  - `Debian GNU/Linux 13 (trixie)`, version `13.5`, kernel `6.18.64.2-microsoft-standard-WSL2 x86_64 GNU/Linux`.
  - `/etc/wsl.conf`: `[boot]\nsystemd=true` (omits `[automount]\noptions="metadata"`, causing `/mnt/d` NTFS DrvFs files to expose `0777` permissions).

## 2. Hardware, Memory, Storage & GPU
- **CPU**: `AMD Ryzen 7 250 w/ Radeon 780M Graphics`, `8` physical cores / `16` logical threads (`x86_64`).
- **Memory**: `11 GiB` RAM (`~10 GiB` available), `3.0 GiB` swap.
- **Storage (`df -h`)**:
  - `/` (`/dev/sdd` VHDX): `1007G` total, `1.6G` used, `955G` available.
  - `/mnt/d` (`D:\`): `353G` total, `110G` used, `243G` available.
- **GPU & CUDA (WSL2 Passthrough)**:
  - `nvidia-smi` **present and functional**: `NVIDIA GeForce RTX 5050` (`8151 MiB` VRAM, `NVIDIA-SMI 615.78.05`, `CUDA UMD Version 13.4`).
  - `/dev/dxg` (`crw-rw-rw-`) and `/usr/lib/wsl/lib/libcuda.so*` present.

## 3. Runtime Toolchain & Services
- **Podman**: `podman version 5.4.2`, rootless = `true`, `driver=overlay`. **Defect**: `~/.config/containers/storage.conf` is absent; rootless Podman uses `/home/devgenius/.local/share/containers/storage` (inside `C:` VHDX) rather than `D:\Electronics`, while `/etc/containers/storage.conf` sets `graphroot = "/var/lib/containers/storage"`.
- **Buildah / Skopeo**: `buildah version 1.39.3`, `skopeo version 1.18.0` (verified live image pull + container execution + Buildah build of `alpine:3.20` inside `/tmp/cuprum-audit-ws`).
- **SQLite / Git / Cargo / Python / Colab CLI**:
  - `sqlite3 3.46.1`, `git 2.47.3`, `cargo 1.100.1`, `/opt/cuprum/venv/bin/python` (`Python 3.13.5`).
  - `google-colab-cli 0.8.1` installed; `colab --version` does not exist (`colab version` is a subcommand), and `colab --help` has no `auth` subcommand (`--auth` is a top-level flag).
- **Systemd Services & Cold-Start Race**:
  - `cuprumd.service` and `cuprum-version-check.timer` (`14d`, `Persistent=true`) are enabled and active.
  - **Defect Observed**: On WSL2 cold boot, `wsl.exe` user commands execute before `cuprumd.service` finishes binding `/run/cuprum/cuprum.sock`, causing initial `cuprum env` calls to fail with `os error 2` (`cuprum.sock: No such file or directory`).
- **File Permissions Defect (`stat`)**:
  - `/run/cuprum` is `drwxrwxr-x`, `/run/cuprum/cuprum.sock` is `srw-rw----`.
  - `/mnt/d/Electronics/registry/cuprum_state.sqlite`, `/mnt/d/Electronics/secrets/google-oauth-client.json`, and `/mnt/d/Electronics/secrets/tokens` all report `0777` (`-rwxrwxrwx`) due to NTFS DrvFs mount without `metadata`.
