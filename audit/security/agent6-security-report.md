# Agent 6 (Security Auditor) Report

- **Total Findings:** 12 (5 High, 6 Medium, 1 Low)
- **Clean Positives Verified:**
  - `distribution/linux/install.sh` and `distribution/windows/install.ps1` fail closed when a release certificate is absent or signature invalid.
  - `backup.rs` blocks tar symlinks, hardlinks, `..` traversal, and absolute archive paths.
  - Rust `Command::new` and Python `subprocess.run` use argument arrays without shell string interpolation.
  - `ensure_no_secret_fields` blocks secret keys crossing Rust IPC; zero real secrets/OAuth client_secrets/tokens/private keys exist in tracked files or Git history.

## Detailed Security Findings

### SEC-01 (High): Windows `install.ps1` downloads & executes standalone `install.sh` without verifying `install.sh.sig`
- **Component**: Windows Standalone Installer (`distribution/windows/install.ps1:179-197, 284-300`; `package-release.sh:100-124`)
- **Preconditions**: Standalone Windows execution (`install.sh` missing locally); compromised release asset.
- **Impact**: Arbitrary shell/root execution inside WSL2 Debian bypassing manifest signing.
- **Remediation**: Verify `$CertPath` before downloads, verify `manifest.json.sig` before tarball download, and verify `install.sh` against `install.sh.sig` before running in WSL2.

### SEC-02 (High): `PINNED_RELEASE_CERT_PEM` empty by default; CI permits unsigned releases (`*.sig || true`)
- **Component**: Release Pipeline & Standalone Installers (`install.ps1:32`, `install.sh:24`, `package-release.sh:120-127`, `.github/workflows/release.yml:118-162`)
- **Impact**: Out-of-the-box one-command install fails unless out-of-band `--cert` is supplied; CI can publish unsigned releases on missing secret.
- **Remediation**: Fail CI tagged releases when signing key absent (remove `|| true`); embed/pin public signing cert inside released `install.ps1` and `install.sh`.

### SEC-03 (High): Shell injection & quoting bugs in PowerShell-to-WSL `bash -lc` & `cuprum.cmd`
- **Component**: `distribution/windows/install.ps1:299-300, 339-349`, `distribution/windows/uninstall.ps1:37, 44`, `launcher/cuprum.ps1:33, 40`
- **Impact**: Single-quote breakout in `$DebianWorkspaceRoot`/`$ws`/`$wslScript` or `cmd.exe` `%*` metacharacter execution.
- **Remediation**: Pass inputs via env/positional args or base64 fixed scripts; single-quote escape (`' -> '\''`); replace `%*` `.cmd` shell forwarding.

### SEC-04 (Medium): Predictable `/tmp`/`%TEMP%` paths, `source` execution, `rm -rf` root risk & unescaped JSON
- **Component**: `install.ps1:341`, `launcher/cuprum.ps1:68` (`/tmp/cuprumd.log`), `uninstall.ps1:40` (`%TEMP%\cuprum-uninst.sh`), `.github/workflows/release.yml:120-131` (`/tmp/cuprum-signing.key` pre-chmod), `install.sh:85` (`source "${OS_RELEASE_PATH}"`), `uninstall.sh:90-93` (`rm -rf` without `/` guard), `version-check.sh:27, 39, 53`.
- **Remediation**: Use `$XDG_STATE_HOME/cuprum/cuprumd.log`, `mktemp`/`umask 077` with `trap`, key-value parsing without `source`, and `/` guards in `uninstall.sh`.

### SEC-05 (Medium): Overly permissive IPC socket/pipe permissions, `sudo` `TARGET_USER=root` & unpinned root `pip`/`rustup`
- **Component**: `ipc-server/src/lib.rs:1428-1438, 1468-1482`, `install.sh:338, 352-354`, `installer/provision-debian13.sh:132-133, 142`
- **Evidence**: Live `/run/cuprum` `0775` and `/run/cuprum/cuprum.sock` `0660` (`chmod` post-bind); Windows Named Pipe missing `reject_remote_clients(true)` and user SID DACL; `install.sh` uses `$(id -un)` (`root` under `sudo`); `provision-debian13.sh` runs unpinned `pip` as root and `curl | sh` for `rustup`.

### SEC-06 (High): Unauthenticated local IPC (`restore_archive` OOM/symlink follow/optional SHA-256, `container_build`, host paths)
- **Component**: `backup.rs:225-308`, `ipc-server/src/lib.rs:289-324, 360-393, 446-460`, `container-manager/src/lib.rs:404`, `adapters/external_adapter.py:251, 320, 329, 340, 347`
- **Remediation**: Enforce `expected_sha256`, bounded streaming read (`Read::take`), ancestor `symlink_metadata` check, category allowlist in `container_build`, and workspace path containment in `external_adapter.py`.

### SEC-07 (Medium): Unvalidated `-v` `project_host_dir`, unpinned Containerfiles, `git ls-remote` `--`/timeout
- **Component**: `container-manager/src/lib.rs:146-150, 222-223, 276-277`, `environments/*/Containerfile*`, `repository_client.rs:151-160`

### SEC-08 (High): Silent WSL2 DPAPI fallback to `0777` DrvFs plaintext JSON & `PATH`-hijackable `powershell.exe`
- **Component**: `adapters/external_adapter.py:76-83`, `authentication.py:538-545, 597-643, 661-709`
- **Evidence**: Live WSL2 `/mnt/d/Electronics/secrets/tokens` and `cuprum_state.sqlite` verified at mode `0777` (`-rwxrwxrwx`).

### SEC-09 (High): Cross-user `"default"` token collision in `external_adapter.py` & IPC account/sync spoofing
- **Component**: `adapters/external_adapter.py:131, 158-186`, `ipc-server/src/lib.rs:801-836, 964-982`, `cuprum-core/src/drive.rs:697-705`

### SEC-10 (Medium): Picker embeds `access_token` without `no-store`; `/favicon.ico` DoS; broken `refresh` & `--allow-public-link` bypass
- **Component**: `google_drive_v3.py:101-106, 428, 478-518`, `authentication.py:349-362, 436`, `external_adapter.py:144-157, 171, 217`

### SEC-11 (Medium): Secret redaction misses single-quoted dicts, `id_token`/`code_verifier`/`AIza`, and Rust JSON truncation
- **Component**: `authentication.py:57-61, 452, 471`, `security-manager/src/lib.rs:40-69`, `sessions.rs:114-116, 143`, `telemetry-engine/src/lib.rs:33-47`

### SEC-12 (Low): Hardcoded `User=devgenius` & `/mnt/d/cuprum` packaged in `installer/systemd/cuprum-version-check.service`
- **Component**: `installer/systemd/cuprum-version-check.service:9-11`, `package-release.sh:56-58`, `docs/reports/remediation-report.md:28, 35, 93`
