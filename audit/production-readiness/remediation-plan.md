# Cuprum Production Readiness — Dependency-Ordered Remediation Plan

## 1. Implementation Classification

| Category | Features / Subsystems |
|---|---|
| **BUILD FOR REAL** | Multi-user local identity + OIDC `sub` + `email_verified` binding; `cuprum auth` CLI & RPC suite; Linux Secret Service + encrypted fallback + DPAPI AAD binding; IPC `SO_PEERCRED` + Named Pipe ACL/peer checks + redaction; Rust-authoritative pod/tool dependency resolver reading YAML/JSON schemas; real container lifecycle (`QUEUED -> VALIDATING -> PREPARING -> RUNNING -> FINALIZING -> COMPLETED`), `--network=none`, guaranteed cleanup on cancel/timeout/disconnect; 50 GB disk-measured storage accounting + cleanup preview/confirm; backup `0o600` + atomic staging restore; redacted diagnostic bundle; canonical `Install-Cuprum.ps1` + delegating entrypoints; CI/CD & SBOM + 12 adversarial tests. |
| **MOCK / INTEGRATE** | Google OAuth 2.0 / OIDC endpoints, Google Drive API v3 (`drive.file`), Google Picker API, official `google-colab-cli` (`0.8.1`), Rootless Podman (`5.4.2`), Buildah (`1.39.3`), Skopeo (`1.18.0`), SQLite (`rusqlite`), Windows Credential Manager / DPAPI, Linux `secretstorage` D-Bus Secret Service, GitHub Actions (`release.yml` / `ci.yml`). |
| **CUT ENTIRELY** | Silent Linux plaintext `.token.json` fallback by default; PowerShell independent regex/graph dependency resolver duplicating Rust; `"default"` anonymous auth fallback; blind `update_colab_capabilities` IPC spoofing; synthetic job progress `%`; silent `let _ =` SQLite error swallowing; `--break-system-packages`; competing unlinked Windows installers; bundling ANSYS/COMSOL/Saleae/OVITO/VS Code Server; any central auth/telemetry dependency. |

---

## 2. Dependency-Ordered Remediation Phases (Bounded Ralph Loop, Max 10 Iterations)

### Phase A — Multi-User Identity, Credential Store & Drive/Colab Repair (`PR-001`, `PR-002`, `PR-003`, `PR-006`, `PR-007`, `PR-008`)
1. **Python Auth & Secure Credential Stores (`interfaces/python/cuprum_api/authentication.py`, `adapters/external_adapter.py`):**
   - Update `LoopbackOAuthFlow` to request `openid email profile` alongside `drive.file`, verify `id_token` / fetch OIDC `userinfo` (`sub`, `email`, `email_verified`), enforce `email_verified == true`, reject `"default"`.
   - Implement `LinuxSecretServiceCredentialStore` + opt-in AES-GCM/Fernet-or-PBKDF2 encrypted local store (`allow_encrypted_file_fallback`) using atomic `O_CREAT|O_WRONLY` `0o600` writes (`fail closed` when no OS secret store exists).
   - Add `pOptionalEntropy` binding `(environment, os_user, provider_sub)` to Windows DPAPI (`CryptProtectData`/`CryptUnprotectData`), and enforce `sub` equality on load/refresh.
   - Move PKCE pending `code_verifier` out of plaintext files into secure memory/encrypted TTL store, and gate `LocalGooglePickerFlow` `GET /picker` with a one-time cryptographic nonce.
2. **Drive Adapter & Colab Fix (`adapters/external_adapter.py`, `adapters/google-drive/google_drive_v3.py`, `interfaces/python/cuprum_api/drive_adapter.py`):**
   - Fix `DriveAdapter(..., profile=...)` `TypeError`, eliminate double `metadata/`, pass `oauth_flow`, scope `drive_<sub_hash>.yaml` per account, and add `_check_owner` checks in `StatefulMockDriveBackend`.
   - Scope Colab CLI config/env isolation (`XDG_CONFIG_HOME` / profile dir) per `(os_user, account_sub)` cleanly.
3. **Rust Auth/Account Store & CLI (`core/rust/crates/cuprum-core/src/{drive.rs,lib.rs}`, `ipc-server`, `cuprum-cli`):**
   - Add `os_user_id` & `provider_sub` columns + migration to SQLite account/folder/sync/conflict/job/provenance tables.
   - Implement `cuprum auth <login|status|accounts|switch|logout|revoke|configure>`, `cuprum drive <picker|initialize|list|conflicts>`, and complete `cuprum colab <auth|capabilities|new|exec|upload|download|ls|logs|stop>` forwarding verified outcomes (zero `let _ =` suppression, remove unverified `update_colab_capabilities` spoof, revoke Python tokens on `logout`/`revoke`).

### Phase B — Security Hardening (`PR-004`, `PR-006`, `PR-012`)
1. **IPC Security (`core/rust/crates/ipc-server/src/lib.rs`, `security-manager/src/lib.rs`):**
   - Enforce Unix `SO_PEERCRED` (`stream.peer_cred()`) UID validation matching daemon owner/root and Windows Named Pipe owner-only DACL / impersonation check.
   - Add strict per-line framing limit (`MAX_IPC_LINE_BYTES` per NDJSON line, not broken mid-connection), redact all error strings with `security_manager::redact_secrets`, and expand redaction patterns (`code=`, multi-key JSON).
   - Verify active OS user & account in `invoke_external_service` before any `google_oauth`/`google_drive`/`google_colab` dispatch.
2. **Backup & Filesystem Hardening (`core/rust/crates/cuprum-core/src/{config.rs,backup.rs}`):**
   - Reject `..`, non-normalized components, and empty roots in `WorkspaceLayoutConfig::validate`.
   - Enforce `0o600` archive permissions on `create_session_backup`, reject credential files from backups, and perform atomic staging extraction (`canonicalize` + symlink guards) during `restore_session_backup`.

### Phase C — Execution Lifecycle, Container Security & Storage (`PR-009`, `PR-013`, `PR-014`)
1. **Execution & Container Runtime (`scheduler-engine`, `container-manager`, `execution-policy`, `cuprum-core`, `ipc-server`):**
   - Enforce `QUEUED -> VALIDATING -> PREPARING -> RUNNING -> FINALIZING -> COMPLETED` (mapping `Finalizing` cleanly, replacing `percentage: 10` mock constant with explicit stage metadata).
   - Default to `--network=none` in `plan_podman_run` (unless tool manifest explicitly needs network), enforce `gpu_requested` + disk headroom checks in `execution-policy`, add guaranteed container `rm -f` & PGID kill on timeout/client-disconnect/shutdown, and record `os_user_id` on `ScheduledJob` & `PersistentExecutionProvenance`.
2. **Storage, Telemetry & Diagnostics (`storage-manager`, `telemetry-engine`, `cuprum-core`, `cuprum-cli`):**
   - Measure real workspace cache directory bytes + physical WSL `ext4.vhdx` size, persist staging reservations in SQLite, add `cuprum storage cleanup [--bucket ...] [--confirm]` (refusing `projects`/`results`/`backups`).
   - Add opt-in telemetry setting (`default: false`), `cuprum diagnostics` redacted bundle command, and bounded daemon socket startup wait in `cuprum-cli`.

### Phase D — Installer Consolidation, Resolver Authority & Supply Chain (`PR-005`, `PR-010`, `PR-016`)
1. **Fix `python-requirements.lock` & Manifests (`dependencies/*`, `environments/*`):**
   - Clean single-line comments in `python-requirements.lock` (fix `west`/`openhtf`/`pyvisa`/`pyvisa-py` multiline license break!).
   - Pin `debian:trixie-slim` `@sha256` digest across `Containerfile`s and pin `gpaw` in `tcad/Containerfile.optional` after live PyPI check.
2. **Authoritative Rust Resolver & Pod Verification (`resolver-engine`, `cuprum-core/src/installer.rs`):**
   - Parse `dependencies/dependency-conflicts.yaml` & `dependencies/python-requirements.lock` & `tool-dependencies.yaml` cleanly in Rust (`resolver-engine`), eliminating hardcoded conflict lists.
   - Require non-empty `image_digest` in `installer.rs` `inspect_tool_readiness`.
3. **Windows Installer Consolidation (`installer/windows/*.ps1`, `installer/install.ps1`, `distribution/windows/install.ps1`, `distribution/common/package-release.sh`):**
   - Make `installer/windows/Install-Cuprum.ps1` canonical, delegating `installer/install.ps1` and `distribution/windows/install.ps1` cleanly to it (retaining signed GitHub release download+verify mode).
   - Remove PowerShell regex YAML/graph resolution in `DependencyResolver.ps1` by delegating dependency closure calculation to Rust (`cuprum resolve-pod` / validated JSON output) and strictly validating lockfile regexes (`^[A-Za-z0-9_.-]+==...$`).
   - Bundle `dependencies/*`, `reports/dependency-audit/tool-dependency-matrix.json`, and CycloneDX SBOM (`sbom.cdx.json`) in `package-release.sh`.

### Phase E — CI/CD, Adversarial Suite & Documentation (`PR-011`, `PR-015`, Deliverables)
1. **CI/CD Workflows (`.github/workflows/ci.yml`, `.github/workflows/release.yml`):**
   - Create multi-OS `.github/workflows/ci.yml` (`windows-latest` + `ubuntu-24.04` / `debian:trixie` container) executing Rust `fmt`/`clippy`/`test`, Python `pytest -ra tests interfaces/python/tests`, PowerShell AST + Pester/integration checks, schema/manifest validation, Podman container smoke test, `cargo audit` / license check, and SBOM verification.
2. **Testing & All 12 Mandatory Adversarial Tests (`tests/security/test_adversarial_readiness.py`, `tests/integration/test_live_external_checks.py`):**
   - Fix bugs in `test_live_external_checks.py`, add loopback HTTP tests for `GoogleDriveV3Backend`, and implement all **12 adversarial attack/fault tests**.
3. **Documentation & Final Sign-Off Reports:**
   - Update architecture, auth/isolation, threat model (`docs/architecture/security-model.md`), dependency compatibility matrix, installer/recovery, execution lifecycle, CI/SBOM release docs, plus `audit/production-readiness/final-report.md` and `audit/production-readiness/remaining-blockers.md`.

---

## 3. Agent Ownership Boundaries

| Agent Scope | Owned Files |
|---|---|
| Identity / Auth / Drive / Colab | `authentication.py`, `external_adapter.py`, `google_drive_v3.py`, `drive_adapter.py`, `colab_cli_adapter.py`, `drive.rs` |
| Rust Core / IPC / Execution / Security / Storage | `ipc-server`, `security-manager`, `scheduler-engine`, `container-manager`, `execution-policy`, `storage-manager`, `telemetry-engine`, `cuprum-core/{lib,backup,config,installer}.rs`, `cuprum-cli` |
| Resolver / Installers / Supply Chain | `resolver-engine`, `dependencies/*`, `environments/*`, `installer/*`, `distribution/*` |
| CI/CD / Tests / Docs | `.github/workflows/*`, `tests/*`, `docs/*`, `audit/production-readiness/*` |

---

## 4. Production Readiness Gates

Sign-off requires passing every achievable gate on both **Windows 11** and **Debian 13.5 WSL2** after final edits, explicitly separating `PASS`, `FAIL`, and `BLOCKED_EXTERNAL` (live Google browser OAuth / live Colab runtime if credentials unavailable) inside `audit/production-readiness/final-report.md`.
