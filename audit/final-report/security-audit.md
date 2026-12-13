# Cuprum Security Audit Report

**Summary**: `12` verified findings (`0` Critical, `6` High, `5` Medium, `1` Low — noting `D-05` security overlap is integrated under `SEC-06` and Agent 6 `SEC-01..12` are preserved with full Part E fields). Zero hardcoded OAuth secrets or private signing keys were found in Git history or tracked files, and both install scripts fail closed when a release certificate is absent/invalid.

---

## SEC-01 — Unsigned `install.sh` Downloaded and Executed by `install.ps1`
- **Severity**: High
- **Affected component**: Windows Standalone Installer
- **Evidence**: `distribution/windows/install.ps1` fetches `install.sh` directly without verifying `install.sh.sig` when run outside a cloned repo.
- **Affected file and line**: [install.ps1](file:///d:/cuprum/distribution/windows/install.ps1#L179-L197), [install.ps1](file:///d:/cuprum/distribution/windows/install.ps1#L284-L300), [package-release.sh](file:///d:/cuprum/distribution/common/package-release.sh#L100-L124)
- **Reproduction procedure**: Invoke `distribution/windows/install.ps1` standalone with a mock/compromised release host serving a tampered `install.sh` alongside valid `manifest.json.sig`.
- **Impact**: Arbitrary shell and `sudo`/root execution inside WSL2 Debian bypassing signed release manifest guarantees.
- **Preconditions**: Standalone execution (`install.sh` not co-located locally) and compromised release CDN/mirror or MitM proxy.
- **Recommended remediation**: Require `$CertPath` before any download, verify `manifest.json.sig` first, require `install.sh.sig` signed by the same trusted key, and hash-verify `install.sh` before WSL invocation.
- **Regression test**: Extend `test_distribution_installer.py` to abort when `install.sh` fails `.sig` or manifest SHA-256 verification.
- **Verification status**: Confirmed by source inspection.

---

## SEC-02 — Empty `PINNED_RELEASE_CERT_PEM` & Masked CI Unsigned Release Bypass
- **Severity**: High
- **Affected component**: Release Pipeline & Standalone Installers
- **Evidence**: Default embedded cert string is empty (`PINNED_RELEASE_CERT_PEM=""`); `.github/workflows/release.yml:162` uses `gh release create ... *.sig || true`.
- **Affected file and line**: [install.ps1](file:///d:/cuprum/distribution/windows/install.ps1#L32), [install.sh](file:///d:/cuprum/distribution/linux/install.sh#L24), [package-release.sh](file:///d:/cuprum/distribution/common/package-release.sh#L120-L127), [release.yml](file:///d:/cuprum/.github/workflows/release.yml#L118-L162)
- **Reproduction procedure**: Run `./install.sh` without `-CertPath` / `--cert`, or run tagged workflow without signing secret configured.
- **Impact**: Out-of-the-box one-command install fails unless users supply an out-of-band certificate; CI tagged release jobs can fail/mask upload errors with `|| true`.
- **Preconditions**: Missing CI `CUPRUM_SIGNING_KEY` secret or un-pinned default installer template.
- **Recommended remediation**: Fail CI tagged builds if signing keys are missing (remove `|| true`), and inject pinned public certificate PEM into published `install.sh`/`install.ps1` artifacts during `package-release.sh`.
- **Regression test**: Assert `PINNED_RELEASE_CERT_PEM` is non-empty in built release artifacts and assert CI aborts without key secret.
- **Verification status**: Confirmed by source inspection.

---

## SEC-03 — PowerShell-to-WSL `bash -lc` & `cuprum.cmd` Command Injection / Quoting Bugs
- **Severity**: High
- **Affected component**: Windows Bootstrapper & Launcher
- **Evidence**: Unescaped `$DebianWorkspaceRoot`, `$ws`, `$wslScript`, and batch `%*` interpolation inside `bash -lc` / `cmd.exe`.
- **Affected file and line**: [install.ps1](file:///d:/cuprum/distribution/windows/install.ps1#L299-L349), [uninstall.ps1](file:///d:/cuprum/distribution/windows/uninstall.ps1#L37-L44), [cuprum.ps1](file:///d:/cuprum/launcher/cuprum.ps1#L33-L40)
- **Reproduction procedure**: Pass a workspace path or CLI argument containing `'`, `&`, or shell metacharacters (e.g., `D:\Electronics\test'dir`) into `cuprum.cmd` or `install.ps1`.
- **Impact**: Local argument/shell breakout inside `cmd.exe` or WSL `bash -lc`.
- **Preconditions**: User or script passes special shell characters in paths or CLI arguments.
- **Recommended remediation**: Pass arguments cleanly via positional parameters (`wsl.exe ... -- "$var"`) or single-quote escape (`' -> '\''`), and replace `cuprum.cmd` `%*` forwarding with PowerShell/native argument array dispatch.
- **Regression test**: PowerShell Pester / Python subprocess unit test passing metacharacters (`'`, `;`, `&`, `$()`) cleanly without execution.
- **Verification status**: Confirmed by source inspection.

---

## SEC-04 — Predictable `/tmp`/`%TEMP%` Paths, `source` Execution & `rm -rf` Guard Gap
- **Severity**: Medium
- **Affected component**: Installers, Launcher & CI Signing Workflow
- **Evidence**: Hardcoded `/tmp/cuprumd.log`, `%TEMP%\cuprum-uninst.sh`, CI `/tmp/cuprum-signing.key` written pre-`chmod`, `source "$OS_RELEASE_PATH"` in `install.sh`, unguarded `rm -rf` in `uninstall.sh`, unescaped JSON interpolation in `version-check.sh`.
- **Affected file and line**: [install.ps1](file:///d:/cuprum/distribution/windows/install.ps1#L341), [cuprum.ps1](file:///d:/cuprum/launcher/cuprum.ps1#L68), [uninstall.ps1](file:///d:/cuprum/distribution/windows/uninstall.ps1#L40), [release.yml](file:///d:/cuprum/.github/workflows/release.yml#L120-L131), [install.sh](file:///d:/cuprum/distribution/linux/install.sh#L85), [uninstall.sh](file:///d:/cuprum/distribution/linux/uninstall.sh#L90-L93), [version-check.sh](file:///d:/cuprum/distribution/common/version-check.sh#L27-L53)
- **Reproduction procedure**: On multi-user Linux host, pre-create `/tmp/cuprumd.log` symlink before running `cuprum.ps1`, or corrupt `CONFIG_DIR` in `uninstall.sh`.
- **Impact**: Symlink overwrite of user-owned files, shell execution via crafted `OS_RELEASE_PATH`, or destructive deletion on empty variable expansion.
- **Preconditions**: Shared `/tmp` access or malformed environment config.
- **Recommended remediation**: Use `$XDG_STATE_HOME/cuprum/cuprumd.log` (`0700`), `mktemp` with `umask 077` + `trap` cleanup, safe `awk`/`grep` parsing instead of `source`, and strict non-empty non-root checks before `rm -rf`.
- **Regression test**: Static shellcheck + `uninstall.sh` dry-run guard unit test.
- **Verification status**: Confirmed by source inspection.

---

## SEC-05 — IPC Socket/Pipe Permissions, `sudo` `TARGET_USER=root` & Unpinned Root `pip`/`rustup`
- **Severity**: Medium
- **Affected component**: `ipc-server`, Linux Installer & Provisioner
- **Evidence**: Live `/run/cuprum` `drwxrwxr-x` (`0775`) and `/run/cuprum/cuprum.sock` `srw-rw----` (`0660`, chmodded post-`bind()`); Windows Named Pipe lacks `reject_remote_clients(true)` and DACL; `install.sh` defaults `TARGET_USER` via `id -un` even under `sudo`; `provision-debian13.sh` runs unpinned `pip install` as root and `curl | sh` for `rustup`.
- **Affected file and line**: [ipc-server/src/lib.rs](file:///d:/cuprum/core/rust/crates/ipc-server/src/lib.rs#L1428-L1482), [install.sh](file:///d:/cuprum/distribution/linux/install.sh#L338-L354), [provision-debian13.sh](file:///d:/cuprum/installer/provision-debian13.sh#L132-L142), [raw-debian-probe.txt](file:///d:/cuprum/audit/local-environment/raw-debian-probe.txt#L92-L95)
- **Reproduction procedure**: Observed live via `ls -la /run/cuprum` on Debian 13.5.
- **Impact**: Race window on socket creation, overly permissive group/remote pipe exposure, and supply-chain risk during root provisioning.
- **Preconditions**: Multi-user host or Windows SMB/Named Pipe access; running `install.sh` with `sudo`.
- **Recommended remediation**: Set socket parent directory `0750`, apply `umask` before `bind()` and remove unlink-without-liveness check; configure `reject_remote_clients(true)` + owner-SID DACL on Windows pipe; resolve `SUDO_USER` in `install.sh`; install `rustup`/pip via apt or pinned hashes inside unprivileged venv.
- **Regression test**: Assert `0750`/`0600` socket perms on boot and test Named Pipe remote-client rejection.
- **Verification status**: Verified live on Debian 13.5 (Linux socket perms) & source inspection (Windows pipe & scripts).

---

## SEC-06 — Unauthenticated Local IPC: `restore_archive` Bypass/Symlink/OOM, Unchecked `container_build` & Arbitrary Host Paths
- **Severity**: High
- **Affected component**: `backup.rs`, `ipc-server`, `external_adapter.py`
- **Evidence**: `restore_session_backup` allows omitted `expected_sha256`, skips checksum validation on unlisted/duplicate archive entries, follows pre-existing target symlinks (`create_dir_all`/`fs::write`), buffers entire files via `read_to_end`, and extracts SQLite to `metadata/` instead of `registry/`. `container_build` accepts unvalidated `containerfile` / `tag` without proprietary checks; `external_adapter.py` accepts arbitrary paths in `drive.upload_file` / `colab.upload_file`.
- **Affected file and line**: [backup.rs](file:///d:/cuprum/core/rust/crates/cuprum-core/src/backup.rs#L126-L323), [ipc-server/src/lib.rs](file:///d:/cuprum/core/rust/crates/ipc-server/src/lib.rs#L289-L460), [external_adapter.py](file:///d:/cuprum/adapters/external_adapter.py#L251-L347)
- **Reproduction procedure**: Craft a tar containing valid `manifest.json` + an unlisted extra file or symlinked workspace destination and call `restore_session_backup` without `expected_sha256`; or invoke `container_build` on proprietary/arbitrary paths.
- **Impact**: Unverified file writes outside workspace via pre-existing symlinks, daemon OOM on large archive entries, and bypass of proprietary container restrictions.
- **Preconditions**: Local access to IPC socket/pipe or poisoned backup tarball.
- **Recommended remediation**: Require `expected_sha256` (or Ed25519 manifest signature), reject any entry not in `manifest.file_checksums` or duplicate entry names, validate parent `symlink_metadata()` / `canonicalize().starts_with()`, stream checksums (`Read::take`), restrict `container_build` to registered category Containerfiles, and enforce workspace path containment in `external_adapter.py`.
- **Regression test**: Unit tests in `backup.rs` rejecting unlisted/duplicate tar entries, pre-existing target symlinks, and oversized entries.
- **Verification status**: Confirmed by source inspection and live backup/restore probe in sandbox (`part-d-reproductions.txt`).

---

## SEC-07 — Unvalidated `-v` Mount Strings, Unpinned Containerfiles & `git ls-remote` Arg Risk
- **Severity**: Medium
- **Affected component**: `container-manager`, `environments/`, `version-discovery-engine`
- **Evidence**: `plan_podman_run` does not reject `:` inside `project_host_dir`; all 16 Containerfiles use mutable `debian:trixie-slim` / `:latest` without `@sha256:` pins and run as UID 0; `git_ls_remote_tags` lacks `--` before `repo_url` and ignores `timeout_secs`.
- **Affected file and line**: [container-manager/src/lib.rs](file:///d:/cuprum/core/rust/crates/container-manager/src/lib.rs#L146-L277), `environments/*/Containerfile*`, [repository_client.rs](file:///d:/cuprum/core/rust/crates/version-discovery-engine/src/repository_client.rs#L151-L160)
- **Reproduction procedure**: Inspect `git_ls_remote_tags` command args and `plan_podman_run` volume formatting.
- **Impact**: Host mount flag confusion via `:` paths, upstream supply-chain tag drift, and `git ls-remote` hang/flag injection on malformed URLs.
- **Preconditions**: Workspace path containing `:`, or malicious catalog URL entry (`-u...` / `--upload-pack=...`).
- **Recommended remediation**: Reject `:` / `=` in host bind-mount inputs, pin base Containerfiles to `@sha256:` digests with non-root `USER`, enforce `--` and non-`-` URL validation + real timeout in `git_ls_remote_tags`.
- **Regression test**: Unit tests passing `-u...` URLs and `a:b` host dirs expecting explicit rejection.
- **Verification status**: Confirmed by source inspection.

---

## SEC-08 — Silent WSL2 DPAPI Fallback to `0777` DrvFs Plaintext JSON & `PATH`-Hijackable `powershell.exe`
- **Severity**: High
- **Affected component**: Credential Management (`authentication.py`, `external_adapter.py`)
- **Evidence**: `_default_credential_store` enables `allow_linux_file_fallback=True` writing plaintext `.token.json` to `/mnt/d/Electronics/secrets/tokens`, which live WSL2 `stat` confirms has permissions `0777` (`-rwxrwxrwx`) because `/etc/wsl.conf` omits `metadata`. Furthermore `DPAPICredentialStore` locates `powershell.exe` on mutable `PATH`.
- **Affected file and line**: [external_adapter.py](file:///d:/cuprum/adapters/external_adapter.py#L76-L83), [authentication.py](file:///d:/cuprum/interfaces/python/cuprum_api/authentication.py#L538-L709), [live-debian-tests.txt](file:///d:/cuprum/audit/evidence/live-debian-tests.txt#L242-L246)
- **Reproduction procedure**: `stat /mnt/d/Electronics/secrets/tokens /mnt/d/Electronics/secrets/google-oauth-client.json` inside Debian WSL2 shows `-rwxrwxrwx`.
- **Impact**: Any local process or user on the machine can read OAuth refresh/access tokens in plaintext on DrvFs, or hijack `powershell.exe` via modified `PATH`.
- **Preconditions**: WSL2 default DrvFs mount without `[automount] options="metadata"` and fallback token store active.
- **Recommended remediation**: Enforce native Windows DPAPI bridge via full path `/mnt/c/Windows/System32/WindowsPowerShell/v1.0/powershell.exe` (with WinRM/WSL check), or store WSL secrets strictly on Linux ext4 `$XDG_DATA_HOME/cuprum/secrets` (`0700`/`0600`) or `libsecret` keyring — never plaintext on `0777` `/mnt/d/`.
- **Regression test**: Refuse saving credentials to paths whose `stat().st_mode & 0o077 != 0`; resolve `powershell.exe` strictly under System32.
- **Verification status**: Verified live on Debian 13.5 (`/mnt/d/Electronics/secrets` confirmed `0777`).

---

## SEC-09 — Cross-User `"default"` Token Collision & IPC Account/Sync Spoofing
- **Severity**: High
- **Affected component**: Multi-User Drive Isolation (`external_adapter.py`, `ipc-server`, `drive.rs`)
- **Evidence**: `external_adapter.py` reads/writes profile `"default"` when `account_email` is absent; `ipc-server` lets RPC callers override `account_email`; `drive_sync_entries`, `drive_sync_checkpoints`, and conflict tables in `cuprum-core/src/drive.rs` lack `account_email` scoping (`NEW-06`).
- **Affected file and line**: [external_adapter.py](file:///d:/cuprum/adapters/external_adapter.py#L131-L186), [ipc-server/src/lib.rs](file:///d:/cuprum/core/rust/crates/ipc-server/src/lib.rs#L801-L982), [drive.rs](file:///d:/cuprum/core/rust/crates/cuprum-core/src/drive.rs#L267-L991)
- **Reproduction procedure**: Switch connected Google accounts or omit `account_email` in `google_auth_complete` vs `google_sync_now`.
- **Impact**: Token cross-contamination between Google accounts and stale `file_id`/checkpoint collisions across Drive accounts.
- **Preconditions**: Connecting a second Google account or omitting explicit account identity.
- **Recommended remediation**: Key tokens strictly by verified Google account ID / email (`sub` + `email`), fail closed if `"default"` conflicts with connected account, and scope all `drive.rs` sync tables by `account_email`.
- **Regression test**: Multi-account isolation test switching accounts and verifying zero token/checkpoint sharing.
- **Verification status**: Confirmed by source inspection.

---

## SEC-10 — Picker Embedded Token Without `no-store`, `/favicon.ico` DoS & `--allow-public-link` Bypass
- **Severity**: Medium
- **Affected component**: `google_drive_v3.py`, `authentication.py`, `external_adapter.py`
- **Evidence**: `LocalGooglePickerFlow` embeds raw `ACCESS_TOKEN` in HTML served without `Cache-Control: no-store` and reads uncapped POST body before CSRF check; `_CallbackHandler.do_GET` terminates on `/favicon.ico`; `external_adapter.py:217` bypasses Picker permission checks on `--allow-public-link`.
- **Affected file and line**: [google_drive_v3.py](file:///d:/cuprum/adapters/google-drive/google_drive_v3.py#L101-L518), [authentication.py](file:///d:/cuprum/interfaces/python/cuprum_api/authentication.py#L349-L362), [external_adapter.py](file:///d:/cuprum/adapters/external_adapter.py#L144-L217)
- **Reproduction procedure**: Trigger browser GET `/favicon.ico` on localhost OAuth redirect server, or inspect Picker HTML headers.
- **Impact**: OAuth login fails reliably in browsers requesting `/favicon.ico`; access token may persist in browser cache; invalid refresh call (`TypeError`) blocks token renewal.
- **Preconditions**: Standard desktop browser OAuth or Picker session.
- **Recommended remediation**: Filter callback handler path strictly to `/oauth2/callback` (`404` on `/favicon.ico`); send `Cache-Control: no-store` and deliver Picker token via authenticated POST/session endpoint rather than raw inline JS template; cap POST size before reading.
- **Regression test**: Unit test firing GET `/favicon.ico` before `/oauth2/callback?state=...&code=...` and confirming callback succeeds.
- **Verification status**: Confirmed by source inspection.

---

## SEC-11 — Incomplete Secret Redaction (Python Single-Quoted Dicts, Raw Token Formats & Rust Truncation)
- **Severity**: Medium
- **Affected component**: Redaction Filters (`authentication.py`, `security-manager`, `sessions.rs`, `telemetry-engine`)
- **Evidence**: Python redaction misses bare `ya29.*`, `1//*`, `GOCSPX-*`, `AIza*`, `code=`, `code_verifier=`, and single-quoted dict formatting; Rust `redact_secrets` serializes and parses via JSON (`sessions.rs:114-116, 143` slices raw message string potentially cutting JSON/escape sequences).
- **Affected file and line**: [authentication.py](file:///d:/cuprum/interfaces/python/cuprum_api/authentication.py#L57-L61), [security-manager/src/lib.rs](file:///d:/cuprum/core/rust/crates/security-manager/src/lib.rs#L40-L69), [sessions.rs](file:///d:/cuprum/core/rust/crates/cuprum-core/src/sessions.rs#L114-L143), [telemetry-engine/src/lib.rs](file:///d:/cuprum/core/rust/crates/telemetry-engine/src/lib.rs#L33-L47)
- **Reproduction procedure**: Log a Python dict repr (`{'access_token': 'ya29.xxx'}`) or a long error string truncated mid-token in Rust `sessions.rs`.
- **Impact**: Partial token leakage in session logs or stderr diagnostics.
- **Preconditions**: Error logged containing token-bearing repr or >limit message length.
- **Recommended remediation**: Add token-prefix regexes (`ya29\.`, `1//`, `GOCSPX-`, `AIza`, `code_verifier=`) and `ensure_no_secret_fields` coverage for `code_verifier`, `authorization_code`, `api_key`, `picker_api_key`; apply string-safe redaction before character truncation (`chars().take(...)`).
- **Regression test**: Add redaction tests in `tests/security/test_auth_redaction.py` and `security-manager`.
- **Verification status**: Confirmed by source inspection.

---

## SEC-12 — Hardcoded Developer Username & Workspace Path Packaged into Releases
- **Severity**: Low
- **Affected component**: Packaged systemd unit (`cuprum-version-check.service`)
- **Evidence**: `package-release.sh:57` copies `installer/systemd/cuprum-version-check.service`, which hardcodes `User=devgenius` and `Environment=CUPRUM_HOME=/mnt/d/cuprum`.
- **Affected file and line**: [cuprum-version-check.service](file:///d:/cuprum/installer/systemd/cuprum-version-check.service#L9-L11), [package-release.sh](file:///d:/cuprum/distribution/common/package-release.sh#L56-L58)
- **Reproduction procedure**: Inspect extracted release tarball `systemd/cuprum-version-check.service`.
- **Impact**: Packaged unit exposes author local username/path and fails for non-`devgenius` users unless templated by installer.
- **Preconditions**: Installing from generated release archive.
- **Recommended remediation**: Replace static unit file in tarball with parameterized template instantiated dynamically at install time from detected `$TARGET_USER` and `$CUPRUM_WORKSPACE`.
- **Regression test**: Assert built release tarball contains zero occurrences of `devgenius` or `/mnt/d/cuprum`.
- **Verification status**: Confirmed by source inspection.
