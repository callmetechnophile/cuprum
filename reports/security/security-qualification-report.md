# Security Qualification Report — P0.3 Cross-System Security Hardening

- **Branch:** `hardening/p0-release-security`
- **Verification Date:** `2026-12-20`
- **Verification Environment:** Debian GNU/Linux 13 (trixie) inside WSL2 (`x86_64`)

## 1. Workspace Quality & Vulnerability Audit
- `cargo fmt --manifest-path core/rust/Cargo.toml --all -- --check`: **PASS**
- `cargo clippy --locked --manifest-path core/rust/Cargo.toml --workspace --all-targets --all-features -- -D warnings`: **PASS** (`0` warnings/errors)
- `cargo audit --file core/rust/Cargo.lock`: **PASS** (`161` crate dependencies scanned against `1663` RustSec advisories; exit code `0`, `0` vulnerabilities)
- `cargo test --locked --manifest-path core/rust/Cargo.toml --workspace --all-features`: **PASS** across all workspace crates (`1` ignored live Podman/Buildah test `p0_live_staged_buildah_verification_rollback_and_backup_preservation`, requires cached `alpine:3.20` rootless image).

## 2. Hardened Controls & Observed Adversarial Verification

| Control Area | Implemented Hardening | Verified Evidence |
|---|---|---|
| IPC Concurrency & Slowloris | `MAX_ACTIVE_IPC_CONNECTIONS = 64` semaphore (`TOO_MANY_CONNECTIONS`), `IPC_READ_TIMEOUT_MS = 15_000` (`IPC_READ_TIMEOUT`), operation-scoped timeout bounds (`<= 60s` for control RPCs), `SO_PEERCRED` UID enforcement, `0o600` socket creation | `ipc_server` (`12 passed; 0 failed`), including `p0_3_read_timeout_rejects_stalled_ipc_client_and_clamps_control_ops` and `adversarial_ipc_frame_size_spoofing_redaction_and_cleanup_guards` |
| Child Process & Container Boundaries | Sensitive host env removal (`GITHUB_TOKEN`, `GH_TOKEN`, `CUPRUM_SIGNING_*`, `CUPRUM_GOOGLE_*`, `GOOGLE_OAUTH_*`, cloud/LLM tokens, `LD_PRELOAD`, `LD_AUDIT`), system mount root blocks (`/etc`, `/proc`, `/sys`, `/dev`, `/boot`, `/root`, `/var/run`, etc. + canonical symlink check), container `LD_PRELOAD`/`LD_AUDIT`/`BASH_ENV`/`ENV` rejection | `container_manager` (`18 passed; 0 failed`), including `p0_3_sanitizes_host_env_and_blocks_sensitive_mounts` and `p1_5_plan_podman_run_blocks_proprietary_tool_and_splits_port_tags` |
| Upstream Repository Transport | `validate_safe_upstream_url` (`https://`-only, rejects `http://`, `file://`, `ext::`, `ssh://`, embedded creds, loopback/RFC1918/metadata `169.254.169.254`), `.redirects(0)` on `ureq`, `GIT_ALLOW_PROTOCOL=https`, `MAX_UPSTREAM_RESPONSE_BYTES` (`4 MiB`) cap | `version_discovery_engine` (`5` unit + `6` integration passed; `0 failed`), including `p0_3_rejects_untrusted_http_git_ext_and_ssrf_targets` |
| Release Verification & Installers | Signature verified before manifest JSON parsing; OIDC issuer & repository identity enforcement; SHA-256 + byte-size + arch + version matching; explicit `--allow-unsigned-dev` / `-AllowUnsignedDev` dev-only separation | `cuprum_cli` (`9` unit + `11` activation + `5` terminal passed), `test_distribution_installer.py` + `test_windows_admin_installer.py` (`11 passed, 5 skipped` on Linux), and Windows `install.ps1 -VerifyOnly` + AST checks |
| Filesystem, Backup, SQLite & Secrets | Tar traversal/symlink/hardlink/size/credential guards (`O_NOFOLLOW`, `VACUUM INTO` + `PRAGMA integrity_check`), AES-256-GCM + OS keystore master keys, secret redaction, `127.0.0.1:5204` CSRF/Host/Origin/TTL/rate-limit checks | `cuprum_core` (`22` unit + `1` e2e passed), `security_manager` (`6 passed`), `registry_engine` (`2 passed`), `registration_server` (`4 passed`) |
