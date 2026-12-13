# Specification — Cuprum One-Command Installer & Distribution

## Objective
Provide production-grade terminal installation, upgrade, repair, and safe uninstallation for Cuprum across Windows 11 (PowerShell -> WSL2 Debian) and native Debian Linux (`curl`), with zero requirement for users to clone the repository or install Rust/compilers locally.

## Key Requirements & Invariants
1. **Execution Boundary**: All Cuprum runtime components (`cuprumd`, `cuprum`, SQLite, Podman, Buildah, tool containers) execute solely inside Debian (`Debian 12/13`). Windows acts only as bootstrap/WSL2 orchestrator and thin CLI launcher.
2. **Cryptographic Integrity (Fail-Closed)**:
   - HTTPS-only release downloads from `https://github.com/callmetechnophile/cuprum/releases`.
   - `install.ps1` / `install.sh` / `checksum-verify.sh` verify the detached cryptographic signature on `manifest.json` against a pinned trusted release verification certificate before reading SHA-256 checksums, then verify artifact SHA-256 digests before extracting or executing any binary.
   - Zero hardcoded secrets, zero silent elevation, and explicit failure on tampered or unsigned remote manifests.
3. **Installation Modes**: Support fresh installation, existing compatible Debian reuse, existing Cuprum upgrade, repair/interrupted-install recovery via checkpoint state, and safe uninstallation preserving `projects/`, `registry/`, `metadata/`, `backups/`, and `results/` by default.
4. **Configuration**: Generate dynamic YAML installation config (`installation.yaml`) recording version, platform, architecture, workspace paths, rootless Podman/Buildah runtime, `updates.application_updates: notify_only`, `tool_version_discovery_days: 14`, and `tool_updates: user_authorized`.
5. **CLI & Launcher**: `cuprum` (default summary), `cuprum doctor`, `cuprum version`, `cuprum status`, `cuprum update` (separating Cuprum app release checks from 14-day engineering tool updates), and `cuprum uninstall` must ensure `cuprumd` is running inside Debian.
6. **Release Automation**: `.github/workflows/release.yml` + `distribution/common/package-release.sh` run tests before building Linux `amd64` and `arm64` release archives, signed manifests, and checksums without committing generated binaries or secrets into Git.
