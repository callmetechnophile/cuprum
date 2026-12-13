# Implementation Plan — Cuprum Production Readiness Remediation

## Phase Status Overview
- [x] **Phase 1: Forensic Repository Audit & Track Planning** (`audit/production-readiness/{baseline.md,architecture-map.md,critical-findings.md,remediation-plan.md}`, `conductor/tracks/production-readiness_20261214/`)
- [x] **Phase A: Multi-User Identity, OS-Backed Credentials, Drive & Colab Repair** (`PR-001`, `PR-002`, `PR-003`, `PR-006`, `PR-007`, `PR-008`)
- [x] **Phase B: IPC, Redaction, Workspace & Backup Security Hardening** (`PR-004`, `PR-006`, `PR-012`)
- [x] **Phase C: Real Execution Lifecycle, Container Cleanup, Storage Accounting & Diagnostics** (`PR-009`, `PR-013`, `PR-014`)
- [x] **Phase D: Lockfile Repair, Rust-Authoritative Resolver, Installer Consolidation & SBOM** (`PR-005`, `PR-010`, `PR-016`)
- [x] **Phase E: CI/CD Workflows, 12 Adversarial Tests, Documentation & Ralph Loop Sign-Off** (`PR-011`, `PR-015`, Deliverables)

---

## Detailed Execution Plan (Pending User Confirmation)

> **Context7 Live Documentation Checkpoint (Global Rule #2):** Before editing Python OAuth/SecretStorage, Rust `rusqlite`/`tokio`/`interprocess` or PowerShell/GitHub Actions code in Phases A–E, query Context7 or official installed package docs to confirm current APIs and security flags.

### Step 1 — Phase A: Multi-User Identity, Secure Credential Store & Drive/Colab Repair
1. **Python Auth & Secure Stores (`interfaces/python/cuprum_api/authentication.py`, `adapters/external_adapter.py`):**
   - Request `openid email profile` alongside `drive.file` in `LoopbackOAuthFlow`, verify `id_token` / OIDC `userinfo` (`sub`, `email`, `email_verified`), fail if `email_verified != true`, and reject `"default"` account identifiers.
   - Add `LinuxSecretServiceCredentialStore` (`secretstorage` / D-Bus Secret Service) + opt-in encrypted local store (`allow_encrypted_file_fallback`, AES-GCM/Fernet/PBKDF2) using atomic `os.open(..., 0o600)` tempfile renames; fail closed on native Linux when neither Secret Service nor explicit encrypted fallback is configured.
   - Add `pOptionalEntropy` binding `(environment, os_user_id, provider_sub)` to Windows DPAPI `CryptProtectData`/`CryptUnprotectData` and enforce `sub` equality on load/refresh.
   - Move pending PKCE `code_verifier` storage out of plaintext files into secure memory/encrypted TTL store, and gate `LocalGooglePickerFlow` `GET /picker` behind a single-use cryptographic nonce.
2. **Drive Adapter & Colab Isolation (`adapters/external_adapter.py`, `adapters/google-drive/google_drive_v3.py`, `interfaces/python/cuprum_api/drive_adapter.py`, `adapters/google-colab/colab_cli_adapter.py`):**
   - Fix `DriveAdapter(..., profile=...)` `TypeError`, remove duplicate `metadata/`, pass `oauth_flow`, scope `drive_<sub_hash>.yaml` per `(os_user, provider_sub)`, and add `_check_owner` checks in `StatefulMockDriveBackend`.
   - Scope Colab CLI config/env (`XDG_CONFIG_HOME` / profile dir) per `(os_user, provider_sub)` cleanly.
3. **Rust Auth Store, RPCs & CLI (`core/rust/crates/cuprum-core/src/{drive.rs,lib.rs}`, `ipc-server`, `cuprum-cli`):**
   - Migrate SQLite account/folder/sync/conflict/job/provenance schemas to include `os_user_id` & `provider_sub` primary bindings.
   - Implement `cuprum auth <login|status|accounts|switch|logout|revoke|configure>`, `cuprum drive picker`, and complete `cuprum colab <auth|capabilities|new|exec|upload|download|ls|logs|stop>`; propagate all SQLite errors (`0` `let _ =` suppression), enforce active-account matching in `invoke_external_service`, wire `logout`/`revoke` to revoke/delete Python disk tokens cleanly, and remove blind `update_colab_capabilities` trust bypass.

### Step 2 — Phase B: IPC, Error Redaction, Workspace & Backup Security Hardening
1. **IPC Security (`core/rust/crates/ipc-server/src/lib.rs`, `security-manager/src/lib.rs`):**
   - Enforce Unix `SO_PEERCRED` (`stream.peer_cred()`) UID matching (`peer_uid == daemon_uid || peer_uid == 0`) and Windows Named Pipe owner-only security descriptor / impersonation UID/SID check.
   - Enforce strict per-line `MAX_IPC_LINE_BYTES` NDJSON framing without blocking multi-request streams; expand `redact_secrets` (`code=`, multi-key JSON) and apply across `map_core_error`.
2. **Workspace & Backup Hardening (`core/rust/crates/cuprum-core/src/{config.rs,backup.rs}`):**
   - Reject `..`, non-normalized components, and reserved system paths in `WorkspaceLayoutConfig::validate`.
   - Enforce `0o600` archive file creation in `create_session_backup`, reject credential paths from backup inputs, and extract via temporary staging + `O_NOFOLLOW`/atomic rename during `restore_session_backup` while refusing overwrite of open DB handles.

### Step 3 — Phase C: Execution Lifecycle, Container Security, Storage & Diagnostics
1. **Scheduler, Container & Execution Policy (`scheduler-engine`, `container-manager`, `execution-policy`, `cuprum-core`, `ipc-server`):**
   - Enforce `QUEUED -> VALIDATING -> PREPARING -> RUNNING -> FINALIZING -> COMPLETED` (rename/map `Finalizing`, remove hardcoded synthetic `percentage: 10`), and track `os_user_id` on `ScheduledJob` & `PersistentExecutionProvenance`.
   - Default to `--network=none` in `plan_podman_run` unless tool manifest explicitly requires networking; guarantee container `podman rm -f cuprum-<job_id>` + PGID kill on cancel, timeout, client disconnect, and daemon shutdown.
   - Enforce `gpu_requested` unavailability checks and low-disk checks in `execution-policy::evaluate_local`.
2. **50 GB Disk Accounting, Telemetry Opt-In & Diagnostics (`storage-manager`, `telemetry-engine`, `cuprum-core`, `cuprum-cli`):**
   - Measure actual directory usage across storage buckets plus physical WSL2 `ext4.vhdx` size separately; persist staging reservations in SQLite; implement `cuprum storage cleanup [--bucket ...] [--confirm]` refusing protected buckets (`projects`, `results`, `backups`).
   - Add explicit `telemetry.enabled: false` default configuration, `cuprum diagnostics` redacted bundle output, and bounded socket readiness retry in `cuprum-cli`.

### Step 4 — Phase D: Lockfile Repair, Authoritative Resolver, Installer Consolidation & SBOM
1. **Lockfile & Containerfiles (`dependencies/python-requirements.lock`, `environments/*/Containerfile*`):**
   - Convert multiline PyPI `license` comments (`west`, `openhtf`, `pyvisa`, `pyvisa-py`) into clean single-line comments and assert strict PEP 508 spec format across the lockfile.
   - Pin `debian:trixie-slim@sha256:...` base images and `gpaw==...` in `environments/tcad/Containerfile.optional`.
2. **Rust Resolver & Pod Verification (`resolver-engine`, `cuprum-core/src/installer.rs`):**
   - Parse `dependencies/dependency-conflicts.yaml`, `python-requirements.lock`, and `tool-dependencies.yaml` directly in Rust (`resolver-engine`), replacing hardcoded conflict arrays; require non-empty `image_digest` for `reused` readiness.
3. **Windows Installer Consolidation & Release Packaging (`installer/`, `distribution/`):**
   - Make `installer/windows/Install-Cuprum.ps1` the single canonical Windows installer; make `installer/install.ps1` and `distribution/windows/install.ps1` thin verified wrappers/delegates preserving signed GitHub Release verification.
   - Remove PowerShell regex/graph resolution from `DependencyResolver.ps1` in favor of Rust CLI (`cuprum resolve-pod`) or schema-validated JSON artifacts, and validate strict PEP 508 regex on lockfile parsing.
   - Include `dependencies/*`, `reports/dependency-audit/tool-dependency-matrix.json`, and CycloneDX SBOM (`sbom.cdx.json`) in `distribution/common/package-release.sh`.

### Step 5 — Phase E: CI/CD, Adversarial Tests, Documentation & Bounded Ralph Loop
1. **CI/CD Hardening (`.github/workflows/ci.yml`, `.github/workflows/release.yml`):**
   - Add `.github/workflows/ci.yml` covering `windows-latest`, `ubuntu-24.04`, and `debian:trixie` (`fmt`, `clippy`, `cargo test --workspace`, Python `pytest -ra tests interfaces/python/tests`, PowerShell AST/Pester checks, schema/lockfile check, Podman smoke, `cargo-audit`/`pip-audit`, SBOM verify).
   - Harden `.github/workflows/release.yml` to enforce SBOM, vulnerability scans, Windows checks, and artifact manifest verification before publishing.
2. **Test Suite Repair & 12 Mandatory Adversarial Tests (`tests/`):**
   - Fix `tests/integration/test_live_external_checks.py`, add loopback HTTP tests for `GoogleDriveV3Backend`, and implement all **12 mandatory adversarial tests** (`tests/security/test_adversarial_readiness.py` + Rust integration tests).
3. **Docs, Verification & Final Reports:**
   - Update architecture, auth/isolation, threat model (`docs/architecture/security-model.md`), compatibility matrix, installer/recovery, execution lifecycle, and CI/release docs; generate `audit/production-readiness/{final-report.md,remaining-blockers.md}`.
   - Execute full bounded Ralph Loop verification across Windows 11 + Debian 13.5 WSL2 + independent adversarial review after final edits.

---

## Handoff Summary (Model Routing & Modular Context)
- **Baseline & Audit Artifacts Complete:** `audit/production-readiness/{baseline.md,architecture-map.md,critical-findings.md,remediation-plan.md}` (`PR-001`..`PR-016`).
- **Modular Workstreams for Execution / Handoff:**
  - *Workstream A (Identity & Cloud):* `authentication.py`, `external_adapter.py`, `drive_adapter.py`, `google_drive_v3.py`, `colab_cli_adapter.py`, `drive.rs`, `cuprum-cli` auth/colab.
  - *Workstream B & C (Rust Core / Security / Execution / Storage):* `ipc-server`, `security-manager`, `scheduler-engine`, `container-manager`, `execution-policy`, `storage-manager`, `telemetry-engine`, `cuprum-core/{lib,backup,config}.rs`.
  - *Workstream D (Installer & Supply Chain):* `dependencies/python-requirements.lock`, `resolver-engine`, `cuprum-core/src/installer.rs`, `environments/*/Containerfile*`, `installer/**`, `distribution/**`.
  - *Workstream E (CI, Adversarial Suite & Docs):* `.github/workflows/*`, `tests/security/*`, `tests/integration/*`, `docs/**`, `audit/production-readiness/{final-report,remaining-blockers}.md`.
