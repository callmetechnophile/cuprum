# Cuprum One-Command Installation & Distribution Guide

Cuprum provides standalone terminal installers for **Windows 11 (PowerShell + WSL2 Debian)** and **native Debian Linux (`curl`)**. All Cuprum runtime binaries, SQLite databases, rootless Podman/Buildah containers, and engineering toolchains execute solely inside Debian.

---

## 1. Windows 11 PowerShell Bootstrap

Users do **not** need Git, Rust, Python, or C/C++ compilers on Windows.

```powershell
irm https://github.com/callmetechnophile/cuprum/releases/latest/download/install.ps1 -OutFile install.ps1
.\install.ps1
```

> [!IMPORTANT]
> Remote HTTPS installation becomes active once a tagged `v*` GitHub Release is published in `https://github.com/callmetechnophile/cuprum/releases` with a trusted pinned signing certificate (`CUPRUM_PINNED_RELEASE_CERT_PEM` / `-CertPath`). Both `install.ps1` and `install.sh` **fail closed** if a release manifest lacks a valid cryptographic signature.

What `distribution/windows/install.ps1` performs:
1. Detects Windows OS build and CPU architecture (`amd64` / `arm64`).
2. Inspects WSL2 availability and existing registered distributions (`HKCU:\...\Lxss`).
3. Reuses an existing compatible Debian WSL2 distribution without overwriting user environments.
4. Requests explicit Administrator elevation **only if** WSL2 itself needs to be installed (`wsl --install --no-distribution`), and never silently elevates.
5. Prompts for your Debian WSL storage location and Debian workspace path (e.g. `/mnt/d/Electronics` or `~/Cuprum`).
6. Downloads `manifest.json`, `manifest.json.sig`, and `cuprum-linux-<arch>.tar.gz` over HTTPS TLS 1.2+.
7. Verifies the detached RSA-SHA256 signature on `manifest.json` against the pinned trusted certificate via `.NET X509Certificate2` **before** reading SHA-256 digests, then verifies archive SHA-256.
8. Installs `cuprum`, `cuprumd`, registry schemas/catalogs, rootless Podman/Buildah, and systemd services inside Debian.
9. Generates `<workspace>/config/installation.yaml` and installs a thin `cuprum.cmd` / `cuprum.ps1` launcher into `%LOCALAPPDATA%\Cuprum\bin`.

---

## 2. Native Debian Linux Terminal Installation (`curl`)

Only **Debian (12 Bookworm / 13 Trixie)** is supported; other Linux distributions are rejected cleanly via `/etc/os-release` without altering the system.

```bash
curl -fsSL https://github.com/callmetechnophile/cuprum/releases/latest/download/install.sh -o install.sh
less install.sh
chmod +x install.sh
./install.sh
```

The installer runs as an ordinary user and invokes `sudo` only for:
- Installing required Debian runtime packages (`podman`, `buildah`, `skopeo`, `uidmap`, `passt`, `slirp4netns`, `fuse-overlayfs`, `sqlite3`, `curl`, `ca-certificates`, `openssl`).
- Installing `/usr/local/bin/cuprum` and `/usr/local/bin/cuprumd`.
- Installing `/etc/systemd/system/cuprumd.service` and `/etc/systemd/system/cuprum-version-check.{service,timer}`.

---

## 3. CLI Usage & Update Policy Separation

```bash
cuprum            # Launch workstation status & pending notification summary
cuprum status     # Workspace, container engine & update schedule overview
cuprum doctor     # Verify host, Debian, Podman/Buildah, SQLite schema v4 & daemon
cuprum version    # Application release version & policy separation
cuprum update     # Compare app release updates vs 14-day engineering tool discovery
cuprum uninstall  # Guidance & safe uninstall preserving projects, registry, metadata & backups
```

- **Application updates** (`distribution/windows/update.ps1`, `distribution/linux/update.sh`): Check GitHub Releases and ask explicit user authorization before replacing Cuprum binaries.
- **Engineering tool updates** (`cuprum update check`, `cuprum-version-check.timer`): Refresh upstream release metadata every 14 days without modifying installed tools until authorized (`cuprum update <tool> --yes` or `cuprum update all --yes`).

---

## 4. Safe Uninstallation

Both `distribution/windows/uninstall.ps1` and `distribution/linux/uninstall.sh` remove binaries, caches, and systemd units while **preserving** `projects/`, `registry/`, `metadata/`, `backups/`, and `results/` by default unless `--purge-data --yes` / `-PurgeData -Yes` is explicitly supplied.

---

## 5. Offline / Airgapped Bundle Verification (Developer Workflow)

Build a signed local release bundle from compiled Linux binaries:

```bash
openssl req -x509 -newkey rsa:2048 -keyout /tmp/dev-signing.key -out /tmp/dev-signing.crt -days 365 -nodes -subj "/CN=Cuprum Dev Release"
bash distribution/common/package-release.sh \
  --version 0.1.0 \
  --amd64-bin-dir /mnt/d/Electronics/cache/rust-target-linux/release \
  --out-dir distribution/release \
  --signing-key /tmp/dev-signing.key
```

Then install locally from the verified bundle without network access:

```bash
bash distribution/linux/install.sh --workspace /tmp/cuprum-ws --release-dir distribution/release --cert /tmp/dev-signing.crt --non-interactive
```
