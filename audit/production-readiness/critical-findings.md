# Cuprum Production Readiness — Critical Forensic Findings Register

Every finding below was verified directly in source files on `fix/production-readiness` (`0ec3585`).

---

## P0 Findings (Release Blockers)

### PR-001 [P0] Crash on Every `google_drive` IPC Call (`TypeError: account_profile`)
- **Affected:** `adapters/external_adapter.py:248-253`, `interfaces/python/cuprum_api/drive_adapter.py:338-350`
- **Root Cause:** `external_adapter.py:252` instantiates `DriveAdapter(..., account_profile=account_key)` while `DriveAdapter.__init__` accepts `profile`, not `account_profile`. Fallback config path (`:246-247`) also produces `REPO_ROOT/metadata/metadata/drive.yaml` and does not pass `oauth_flow`.
- **Reproduction:** Invoke `cuprum drive connect <url>` or any `google_drive` RPC via `external_adapter.py` -> immediate `TypeError`.
- **Required Fix:** Pass `profile=account_key` and `oauth_flow=...`, fix `ws_dir` path resolution, scope config per `(environment, account_sub)`, and validate config path containment.
- **Acceptance Test:** Live IPC test calling `adapter_external_op` for `google_drive.{validate_folder,initialize_folder,sync_bidirectional,list_files}` succeeds end-to-end.

### PR-002 [P0] Missing Multi-User Identity (`cuprum auth`), No Provider `sub`, Broken `"default"` Fallback
- **Affected:** `interfaces/python/cuprum_api/authentication.py:103-104, 224-233, 328-346, 420-451`, `adapters/external_adapter.py:152, 194-197`, `core/rust/crates/cuprum-core/src/{drive.rs,lib.rs}`, `core/rust/crates/cuprum-cli/src/lib.rs`
- **Root Cause:**
  1. `cuprum auth <login|status|accounts|switch|logout|revoke|configure>` does not exist in `cuprum-cli/src/lib.rs`.
  2. `LoopbackOAuthFlow` omits `openid email profile` scopes and never resolves Google `sub` or `email_verified`, leaving `account_email=None` and saving tokens under `"default"`.
  3. `cuprum-core/src/lib.rs:1433,1457` calls `let _ = self.drive_store.auth_complete(..., "default", ...)` which fails `drive.rs:427` email check and silently discards the error.
  4. `drive_accounts` and `drive_folders` use `(environment, account_email)` without `os_user_id` or `provider_sub`.
- **Reproduction:** Authenticate via `cuprum drive auth` -> SQLite remains `disconnected` while Python writes `default.dpapi.bin`.
- **Required Fix:** Add `cuprum auth` CLI/RPC surface, fetch & verify OIDC `sub` + `email` + `email_verified`, reject `"default"`, key SQLite & credential records by `(environment, os_user_id, provider_sub)`, and propagate SQLite errors.
- **Acceptance Test:** Multi-account auth + switch IPC test with two provider `sub` identities verifying immutable `sub` primary keys, email updates, and account switching.

### PR-003 [P0] Plaintext OAuth Token Fallback on Linux + Insecure Permissions (`chmod` After Write)
- **Affected:** `adapters/external_adapter.py:79-86`, `interfaces/python/cuprum_api/authentication.py:557-570, 693-741`
- **Root Cause:** `_default_credential_store` passes `allow_linux_file_fallback=True` on non-Windows hosts; `WindowsDpapiCredentialStore` silently falls back to `FileCredentialStore` (`linux_0600_file`), writing plaintext `access_token` & `refresh_token` JSON before calling `os.chmod(..., 0o600)`. No Linux Secret Service backend or fail-closed encrypted keystore exists.
- **Reproduction:** Run `google_oauth.authenticate` on native Debian -> unencrypted JSON written to `~/.local/share/cuprum/secrets/tokens/...`.
- **Required Fix:** Implement `LinuxSecretServiceCredentialStore` (`secretstorage` / D-Bus Secret Service) + explicitly opt-in encrypted local store using `os.open(..., 0o600)` atomic temp-file rename; fail closed when no secure backend is available unless explicitly configured.
- **Acceptance Test:** Assert Linux store refuses plaintext writes by default when Secret Service and WSL2 DPAPI are absent; verify encrypted/SecretService roundtrip leaves zero plaintext tokens on disk.

### PR-004 [P0] Missing IPC Peer Identity Check (`SO_PEERCRED` / Named Pipe Auth) & Cross-Account Substitution Bypass
- **Affected:** `core/rust/crates/ipc-server/src/lib.rs:2365-2445`, `core/rust/crates/cuprum-core/src/lib.rs:1396-1430`, `adapters/external_adapter.py:152, 244`, `interfaces/python/cuprum_api/authentication.py:453-483`
- **Root Cause:**
  1. `serve_unix_socket` (`ipc-server/src/lib.rs:2365-2415`) never calls `SO_PEERCRED` (`peer_cred()`) to verify client `uid` matches daemon `uid`/root, nor verifies Windows Named Pipe client token/SID match.
  2. `invoke_external_service` does not verify `adapter_payload.account_email` / `account_sub` against `drive_store.require_active_account`, allowing cross-account token usage over IPC.
  3. Windows DPAPI `CryptProtectData` omits account-scoped `pOptionalEntropy`, and token load/refresh does not verify matching `sub`.
- **Reproduction:** Send `adapter_external_op(google_drive.list_files, account_email="alice@...")` while `bob@...` is active -> bypasses active-account check.
- **Required Fix:** Enforce Unix `peer_cred()` UID matching (and Windows Pipe creator-only DACL / impersonation check), validate active OS user & account in `invoke_external_service`, and bind DPAPI entropy + bundle metadata to `(environment, os_user_id, provider_sub)`.
- **Acceptance Test:** Adversarial tests: UID/account spoofing rejected (`UNAUTHORIZED` / `POLICY_REJECTED`), cross-account token file swap rejected.

### PR-005 [P0] Broken `python-requirements.lock` Newline Corruption Treated as Package Specs
- **Affected:** `dependencies/python-requirements.lock:30-49`, `installer/windows/DependencyResolver.ps1:175-204`
- **Root Cause:** Multi-line PyPI `license` strings in comments (`west`, `openhtf`, `pyvisa`, `pyvisa-py`) broke across lines (`Copyright (c) 2`), creating uncommented non-comment lines parsed by `DependencyResolver.ps1` and split on whitespace in `PackageInstaller.ps1` into invalid pip tokens (`Copyright`, `(c)`, `2`).
- **Reproduction:** `Resolve-CuprumPodDependencies -PodOrCategory cuprum-instrumentation` includes `"Copyright (c) 2"` in `PythonLockSpecs`.
- **Required Fix:** Sanitize all license comments to single-line in `dependencies/python-requirements.lock` and validate strict PEP 508 spec format (`^[A-Za-z0-9_.-]+==[A-Za-z0-9.+_-]+$`) during parsing.
- **Acceptance Test:** Parser + `Resolve-CuprumPodDependencies` assertions across all 11 pods confirming zero non-spec lines and clean `pip install` for `cuprum-instrumentation` & `cuprum-embedded`.

---

## P1 Findings (High-Severity Security, Reliability & Architecture Defects)

### PR-006 [P1] Plaintext PKCE `code_verifier`, Exposed `/picker` Token & Incomplete IPC Redaction
- **Affected:** `adapters/external_adapter.py:100-104, 169-193`, `adapters/google-drive/google_drive_v3.py:429, 479-520`, `core/rust/crates/ipc-server/src/lib.rs:2303`, `core/rust/crates/security-manager/src/lib.rs:44-58`
- **Root Cause:** Unfinished `build_auth_url` writes plaintext `code_verifier` to `~/.local/state/cuprum/pkce/`; `LocalGooglePickerFlow` serves `ACCESS_TOKEN` on `GET /picker` without a one-time CSRF/fetch nonce; `map_core_error` does not sanitize error messages with `redact_secrets`, and `redact_secrets` misses `code=` parameters.
- **Required Fix:** Store pending PKCE verifiers in the secure credential store or short-lived daemon memory; gate `GET /picker` with a one-time cryptographic token returning `403` on replay; redact all IPC error strings via hardened `redact_secrets`.
- **Acceptance Test:** Verify `GET /picker` rejects missing/reused nonce, IPC errors strip `Bearer`/`code=` tokens, and zero plaintext `code_verifier` files remain.

### PR-007 [P1] Silent SQLite Errors, Unscoped `drive` Queries, & Local-vs-Disk Desync on `revoke`
- **Affected:** `core/rust/crates/cuprum-core/src/lib.rs:1446-1576`, `core/rust/crates/cuprum-core/src/drive.rs:908-925, 958-967, 1118-1128`, `core/rust/crates/cuprum-cli/src/lib.rs:671-672`
- **Root Cause:** `let _ =` discards errors in `auth_complete`, `validate_folder`, `initialize_folder`, `record_sync_run`, and `revoke_access`; `sync_status`/`sync_history`/`list_conflicts` omit active account filter; `cuprum drive disconnect|revoke` never revokes/deletes tokens via Python.
- **Required Fix:** Propagate all SQLite errors, filter `sync_status`/`sync_history`/`list_conflicts` by `(environment, os_user_id, active_sub)`, and wire `revoke` / `logout` to delete local tokens cleanly after provider revocation.
- **Acceptance Test:** Multi-account sync/conflict isolation test + end-to-end `logout`/`revoke` verifying disk store cleared and SQLite updated atomically.

### PR-008 [P1] Colab State Trust Bypass, Missing Subcommands & Shared `~/.config/colab-cli`
- **Affected:** `core/rust/crates/ipc-server/src/lib.rs:1385-1400`, `core/rust/crates/cuprum-core/src/lib.rs:206, 344-350, 1430-1576`, `core/rust/crates/cuprum-cli/src/lib.rs:733-757`, `adapters/google-colab/colab_cli_adapter.py:201-226`
- **Root Cause:** Any IPC client can send `update_colab_capabilities(authenticated: true)` blindly without adapter verification; `invoke_external_service` never updates `colab_caps` from verified `google_colab` responses; `cuprum colab` lacks `auth`, `capabilities`, `new`, `exec`, `upload`, `download`, `ls`, `logs`, `stop`; Colab shares one `~/.config/colab-cli` directory across accounts.
- **Required Fix:** Restrict `colab_caps` mutation to verified `google_colab` adapter outcomes (reject/remove arbitrary `update_colab_capabilities` spoof or require verified adapter token/probe), expose complete `cuprum colab` & `cuprum drive picker` subcommands, and isolate Colab CLI config dir per `(os_user, account_sub)` (`XDG_CONFIG_HOME` / `HOME` isolation).
- **Acceptance Test:** Verify `cuprum colab` subcommands over IPC and confirm Drive account A cannot spoof or reuse Colab auth from account B.

### PR-009 [P1] Incomplete Execution Lifecycle (`Validating`/`Finalizing`), Orphaned Containers on Cancel/Disconnect & GPU Policy Bypass
- **Affected:** `core/rust/crates/scheduler-engine/src/lib.rs:26-39, 399-445`, `core/rust/crates/cuprum-core/src/lib.rs:815-920, 1140-1200`, `core/rust/crates/ipc-server/src/lib.rs:433-620`, `core/rust/crates/execution-policy/src/lib.rs:160-192`
- **Root Cause:**
  1. `prepare_local_podman_job` transitions `Queued -> Preparing -> Running` (`scheduler-engine` skips `Validating` and `Finalizing` -> still maps `Collecting` instead of `Finalizing`, and hardcodes synthetic `percentage: 10`).
  2. When a streaming IPC client drops or `start_job` times out/fails, background `podman run --name cuprum-<job_id>` cleanup is only invoked on explicit `cancel_job`, not universally on timeout/stream-abort/shutdown; `user_id` is absent from `ScheduledJob` and `PersistentExecutionProvenance`.
  3. `execution-policy::evaluate_local` ignores `gpu_requested=true` when `tool.hardware_requirements.gpu_required=false` and ignores low disk space.
  4. Container invocations omit explicit `--network=none` by default and `--user` mapping checks.
  5. IPC stream line parsing checks total buffer (`MAX_IPC_LINE_BYTES`) rather than strict per-line bounds (`read_until` could consume 2 MB on one malformed frame).
- **Required Fix:** Enforce explicit `QUEUED -> VALIDATING -> PREPARING -> RUNNING -> FINALIZING -> COMPLETED` transitions (zero hardcoded fake `%`), scope jobs/provenance by `os_user_id` + `account_id`, enforce `--network=none` by default unless manifest explicitly allows networking, trigger guaranteed container termination + `podman rm -f` on timeout/disconnect/cancel, and honor `gpu_requested` + disk capacity in `execution-policy`.
- **Acceptance Test:** Spawn real sleeping/trapped container job over IPC, kill/cancel mid-run and drop client -> assert container stopped & removed (`podman ps -a`), job marked `cancelled`, and `Validating -> Preparing -> Running -> Finalizing` recorded.

### PR-010 [P1] Divergent Windows/Linux Installers, PowerShell Competing Regex Dependency Resolver & Unpinned Supply Chain
- **Affected:** `installer/install.ps1`, `distribution/windows/install.ps1`, `installer/windows/{Install-Cuprum.ps1,DependencyResolver.ps1,PackageInstaller.ps1}`, `environments/*/Containerfile*`, `distribution/common/package-release.sh`
- **Root Cause:**
  1. Three separate Windows installer scripts (`installer/install.ps1`, `distribution/windows/install.ps1`, `installer/windows/Install-Cuprum.ps1`) and two uninstallers exist with conflicting paths and flags (`distribution/windows/install.ps1` uses GitHub signed releases while `installer/windows/Install-Cuprum.ps1` checks workspace binaries).
  2. `DependencyResolver.ps1` independently duplicates dependency closure & regex-parses YAML instead of delegating to authoritative Rust `cuprum resolve` / JSON schema exports (violating Prompt Sec 5: "PowerShell must not independently implement a competing dependency graph").
  3. APT installs omit exact version constraints from `common-packages.yaml` / `system-packages.yaml`; Containerfile `FROM docker.io/library/debian:trixie-slim` is unpinned (no `@sha256:`); `environments/tcad/Containerfile.optional` leaves `gpaw` unpinned.
  4. `package-release.sh` omits `dependencies/*` & `tool-dependency-matrix.json` and emits no SBOM.
- **Required Fix:** Make `installer/windows/Install-Cuprum.ps1` the single canonical Windows bootstrapper and have `installer/install.ps1` and `distribution/windows/install.ps1` delegate cleanly to it (preserving signed GitHub Release download+verify); replace PowerShell regex/graph resolution with JSON manifest/Rust CLI delegation; honor APT version pins where validated cleanly; pin `debian:trixie-slim@sha256:...` & `gpaw==...`; bundle `dependencies/*` and generate CycloneDX SBOM in `package-release.sh`.
- **Acceptance Test:** Verify all 3 entrypoints route through canonical workflow cleanly, standalone tarball passes `cuprum preflight` without Git clone, and SBOM + checksums validate.

### PR-011 [P1] Missing PR/Branch CI/CD Workflows, Windows/Debian Test Runners, & Vulnerability/SBOM Gates
- **Affected:** `.github/workflows/release.yml`, missing `.github/workflows/ci.yml`
- **Root Cause:** No CI workflow runs on pull requests or branch pushes; `release.yml` omits Windows runner tests (`installer/windows/*.ps1`, Windows Rust tests), omits Debian 13 container/Podman tests, omits `cargo fmt --check`, `cargo clippy -- -D warnings`, Python lint, `cargo-audit`/`pip-audit`, schema checks, and SBOM generation, and skips `interfaces/python/tests`.
- **Required Fix:** Add `.github/workflows/ci.yml` with Windows (`windows-latest`), Ubuntu + Debian 13 container jobs running Rust fmt/clippy/test, Python pytest (excluding credential-gated live tests cleanly), PowerShell AST/unit tests, schema/manifest validation, Podman container build test, and dependency/license audit; update `release.yml` with SBOM + vulnerability gates + artifact verification.
- **Acceptance Test:** Validate workflow YAML syntax + act/local execution of every CI script step on both Windows 11 and Debian 13.5 WSL2.

---

## P2 / P3 Findings (Defense-in-Depth, Storage, Observability & Coverage)

### PR-012 [P2] Workspace Path Traversal, In-Place Active SQLite Overwrite & Missing File Mode Hardening on Backups
- **Affected:** `core/rust/crates/cuprum-core/src/{config.rs,backup.rs}`
- **Root Cause:** `WorkspaceLayoutConfig::validate` (`config.rs:81-96`) checks only `.is_empty()`, not `..` / path canonicalization or reserved system roots; `create_session_backup` creates `.tar.gz` with default umask instead of `0o600` (and omits an explicit exclusion check verifying no credential files live inside backup inputs); `restore_session_backup` performs check-then-write (`ensure_no_symlink_components` + `std::fs::write`) rather than `O_NOFOLLOW` / atomic tempfile swap, and writes over active DB files when `conn` is open.
- **Required Fix:** Validate normalized workspace paths in `config.rs`, create backup archives with `0o600`, guard against symlinks atomically via staging dir + `O_NOFOLLOW` where supported, and prevent credential/secret path inclusion.
- **Acceptance Test:** Adversarial tests for `..` workspace config rejection, symlink race rejection, backup `0o600` perms, and credential exclusion.

### PR-013 [P2] Storage Budget Uses Default `StorageUsage::default()` (Zeros) & Missing VHDX / Cleanup Preview Controls
- **Affected:** `core/rust/crates/cuprum-core/src/lib.rs`, `core/rust/crates/storage-manager/src/lib.rs`, `core/rust/crates/cuprum-cli/src/lib.rs`
- **Root Cause:** `cuprum-core` initializes `StorageUsage::default()` without scanning actual Podman/APT/pip/build/colab/tmp/installer cache directories or physical WSL2 `ext4.vhdx` size (`C:\Users\...\AppData\Local\wsl\...`), staging reservations are in-memory only (lost across daemon restart), and there is no `cleanup_preview` / confirmation-gated cleanup command.
- **Required Fix:** Measure real directory sizes on disk into the 7 buckets + physical `ext4.vhdx` bytes separately, persist staging reservations in SQLite, and implement `cuprum storage cleanup [--bucket ...] [--confirm]` refusing protected `projects`/`results`/`backups`.
- **Acceptance Test:** Verify real disk usage calculation, crash-restart reservation persistence, cleanup preview accuracy, and refusal to delete `projects`/`results`.

### PR-014 [P2] Cold-Boot `cuprumd.service` Readiness Race, Telemetry Opt-In Config & Diagnostic Bundle Redaction
- **Affected:** `core/rust/crates/cuprum-cli/src/lib.rs`, `core/rust/crates/telemetry-engine/src/lib.rs`, `installer/provision-debian13.sh`
- **Root Cause:** Cold WSL2 boot takes ~2s for `cuprumd.service` to bind `/run/cuprum/cuprum.sock` causing immediate CLI invocations to fail over to offline mode; telemetry lacks explicit opt-in configuration setting and exportable diagnostic support bundle (`cuprum diagnostics bundle`) with redaction.
- **Required Fix:** Add bounded daemon socket wait/systemd socket activation retry in `cuprum-cli` (`CUPRUM_IPC_WAIT_MS` or brief retry), explicit opt-in telemetry setting in `config.rs`/YAML, and `cuprum diagnostics` redacted bundle generator.
- **Acceptance Test:** Verify redacted diagnostic bundle contains zero secrets, opt-in defaults to `false`, and retry handles brief daemon bind delay.

### PR-015 [P2] Test Suite Gaps & Broken `test_live_external_checks.py`
- **Affected:** `tests/integration/test_live_external_checks.py:95-158`, missing `tests/security/test_adversarial_readiness.py`, zero unit tests on `GoogleDriveV3Backend`
- **Root Cause:** `GoogleDriveV3Backend` REST client has zero tests (even with mock `urllib`/loopback HTTP server); `test_live_google_drive_integration` always skips unconditionally; `test_live_google_colab_integration` passes `sess.session_id` instead of `script_path` (`:151`) and `sess.session_name` (`:153`); 9 of 12 prompt-mandated adversarial tests are absent.
- **Required Fix:** Add loopback HTTP tests for `GoogleDriveV3Backend`, fix `test_live_external_checks.py` bugs while preserving honest `BLOCKED` skips when live tokens are absent, and implement all 12 mandatory adversarial tests in dedicated suites.
- **Acceptance Test:** All 12 adversarial test cases implemented, passing reproducibly with zero synthetic skips/mocks on local controls.

### PR-016 [P3] Incomplete Image Verification Digests & `35` Partially Verified / Restricted Registry Tools
- **Affected:** `core/rust/crates/cuprum-core/src/installer.rs:150-216`, `reports/dependency-audit/unverified-tools.md`, `environments/icdesign/Containerfile`
- **Root Cause:** `inspect_tool_readiness` treats missing image digests cautiously in some paths (`unwrap_or`) or records `"latest"` without always enforcing digest comparison when local image lacks digest metadata; 32 tools require live upstream source container builds (`elmer_fem`, `magic_vlsi`, `openems`, PDKs, etc.) and 3 proprietary tools (`ovito`, `saleae_logic`, `vscode_server`) are `LICENSE RESTRICTED`.
- **Required Fix:** Require non-empty `image_digest` for `reused` state in `installer.rs`, document 32 source-build & 3 license-restricted tools accurately in the compatibility matrix & docs without fake verified claims.
- **Acceptance Test:** Unit test confirming local image with `digest: None` triggers verification instead of blind digest reuse.
