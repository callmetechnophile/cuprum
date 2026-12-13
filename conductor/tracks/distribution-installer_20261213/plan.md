# Implementation Plan — Cuprum One-Command Installer & Distribution (`distribution-installer_20261213`)

## Phase 1: Distribution Layout, Signed Manifest Spec & Packaging Scripts
- Create `distribution/common/release-manifest.schema.json`, `distribution/common/release-manifest.template.json`, `distribution/common/version-check.sh`, `distribution/common/checksum-verify.sh`, and `distribution/common/package-release.sh`.
- Add `distribution/release/.gitkeep` and ignore generated `.tar.gz`, `cuprum-linux-*`, `.sig`, `.pem` artifacts in `.gitignore` so binaries and signing private keys are never committed to Git.

## Phase 2: Linux Debian Terminal Install / Update / Uninstall (`distribution/linux/`)
- `distribution/linux/install.sh`: Verify Debian via `/etc/os-release` (reject non-Debian distros safely), inspect Debian version & architecture (`amd64`/`arm64`), detect existing Cuprum installations and checkpoint state, prompt/accept workspace path, check disk capacity, fetch & cryptographically verify signed release manifest + tarball, install runtime dependencies with scoped `sudo`, configure rootless Podman/Buildah, initialize registry & systemd units (`cuprumd.service` + `cuprum-version-check.timer`), generate `<workspace>/config/installation.yaml`, and run `cuprum doctor`.
- `distribution/linux/update.sh`: Check GitHub Releases independently of tool discovery, show release notes/versions, require explicit user confirmation before upgrading binaries while preserving workspace/SQLite data.
- `distribution/linux/uninstall.sh`: Stop services, remove binaries/cache, and preserve `projects/`, `registry/`, `metadata/`, `backups/`, and `results/` unless `--purge-data` is explicitly confirmed.

## Phase 3: Windows PowerShell Bootstrap & Thin Launcher (`distribution/windows/` & `launcher/`)
- `distribution/windows/install.ps1`: Detect Windows build/arch, inspect WSL2 & existing Debian distributions (`HKCU:\...\Lxss` + `/etc/os-release`), reuse compatible Debian without overwriting, prompt for explicit elevation ONLY if WSL setup is needed, ask user for WSL storage directory and Debian workspace path (supporting non-interactive flags for automation), fetch & verify signed release manifest via .NET RSA-SHA256 / X.509 + SHA-256 without installing Rust/Python on Windows, install inside Debian, run `cuprum doctor`, generate `installation.yaml`, and install the thin `cuprum` Windows launcher (`cuprum.cmd` + `cuprum.ps1`).
- `distribution/windows/update.ps1` & `distribution/windows/uninstall.ps1`: Authorized Cuprum app upgrades & safe uninstallation preserving user data by default.
- Update `launcher/cuprum.ps1` so standalone installed launches (even without a Git clone) resolve `$WorkspaceRoot` / Debian binary `/usr/local/bin/cuprum`, auto-start `cuprumd`, and forward `cuprum`, `cuprum doctor`, `cuprum version`, `cuprum status`, `cuprum update`, and `cuprum uninstall`.

## Phase 4: CLI & Core Alignment (`core/rust/crates/cuprum-cli`, `cuprum-core`, `ipc-server`)
- Update `cuprum-cli` to cleanly support `cuprum` (no-arg status/welcome + non-blocking startup notification check), `cuprum version`, `cuprum status` (combining daemon health, workspace/installation config, and app vs tool update separation), `cuprum update app` vs `cuprum update ...` (tools), and `cuprum uninstall`.
- Ensure `cuprumd` health checks and `cuprum doctor` validate `installation.yaml` and systemd unit readiness cleanly.

## Phase 5: Reproducible GitHub Actions Release Pipeline & Documentation
- Add `.github/workflows/release.yml` (test gate -> Linux `amd64` + `arm64` builds -> signed `manifest.json` & `checksums.txt` -> GitHub Release upload).
- Author `docs/installation/one-command-installer.md` (and update `docs/installation/windows-wsl2.md`), explicitly documenting GitHub Releases verification setup and remaining release signing key configuration needed before public announcement.

## Phase 6: Automated Tests & Live Cross-Platform Verification
- Add `tests/integration/test_distribution_installer.py` verifying:
  - Bash & PowerShell syntax parsing across all `distribution/` and `launcher/` scripts.
  - Real cryptographic signing/tampering tests (valid signature/hash succeeds; tampered manifest, wrong key, unsigned manifest, and tampered tarball fail closed).
  - Non-Debian Linux rejection logic.
  - Fresh install, interrupted-install checkpoint recovery, upgrade, and data-preserving uninstall in isolated sandboxes.
  - `cuprum`, `cuprum version`, `cuprum status`, `cuprum doctor`, `cuprum update` against compiled `cuprum` / `cuprumd`.
- Run Windows + Debian 13 WSL2 `cargo test --workspace` and full `pytest` suites, verify live `cuprum status` / `cuprum version` / `cuprum doctor` in Debian WSL2, and commit/push cleanly to `origin/main`.
