# Specification — P0.2 Production Release Engineering & P0.3 Security Hardening

## 1. Objective
Complete Cuprum's two remaining P0 production gates across the existing repository (`main` baseline `50be24a`) on branch `hardening/p0-release-security`:
- **P0.2:** Reproducible, pinned, cryptographically signed, SBOM-backed, provenance-attested, fail-closed release engineering and CLI/installer verification.
- **P0.3:** Cross-system security hardening across CLI, daemon (`cuprumd`), IPC (`UnixListener` / `SO_PEERCRED`), filesystem/backup tar restore, tool installation & upstream HTTP/Git discovery, container execution & environment hygiene, credential storage & secret redaction, SQLite integrity, and resource/concurrency bounds.

This specification preserves Cuprum's frozen Linux-only core control plane (Rust core on Linux/WSL2 Debian, rootless Podman + Buildah, SQLite state, Python limited to external Google Drive/Colab adapters, Windows `install.ps1`/`update.ps1` WSL2 host bootstrapper only).

---

## 2. Baseline Findings (Observed)

### 2.1 P0.2 Release Pipeline Gaps
1. **Unpinned Toolchain (`core/rust/`, `.github/workflows/release.yml`):** No `rust-toolchain.toml` exists; `release.yml` uses mutable `dtolnay/rust-toolchain@stable`. Inside Debian WSL2, `rustup` failed with `no default is configured` because no toolchain file is present.
2. **Incomplete Reproducibility Configuration (`core/rust/Cargo.toml`, `.cargo/config.toml`, `release.yml`):** `Cargo.toml` has no `[profile.release]` determinism settings (`codegen-units = 1`, `panic = "abort"`, debug stripping/path remapping), no `.cargo/config.toml` `--remap-path-prefix` baseline, and `release.yml` performs only a single build per architecture without an independent double-clean-build SHA-256 equivalence check.
3. **Manifest & Artifact Matrix Gaps (`distribution/common/release-manifest.schema.json`, `package-release.sh`):** Artifact entries record only `filename`, `architecture`, `size_bytes`, and `sha256`—omitting `target_triple`, `os`, `libc`, `rust_toolchain`, `commit`, and provenance/SBOM references. `release.yml` omits `.tar.gz` detached signatures and `checksums.txt` from `gh release create`, and lacks a dirty-tree/commit-tag gate and duplicate-release guard.
4. **SBOM Deficiencies (`distribution/common/package-release.sh`):** Currently regex-parses `Cargo.lock`, which mixes dev/test-only crates into runtime components, omits SPDX-2.3 JSON, omits license expressions, and omits the dependency relationship graph (`dependencies`).
5. **Signing, Identity, & Provenance Gaps (`release.yml`, `checksum-verify.sh`, `install.sh`, `install.ps1`, `cuprum-cli`):**
   - `release.yml` uses only static PEM secrets (`CUPRUM_SIGNING_PRIVATE_KEY` / `CUPRUM_SIGNING_CERT_PEM`) without Sigstore Cosign OIDC keyless bundle signing (`--certificate-identity-regexp` / `--certificate-oidc-issuer`) support or documented key rotation/revocation/trust-root policy.
   - `actions/attest-build-provenance@v2` attests only 4 files, omitting `checksums.txt`, installers, and signatures.
   - There is no `cuprum release verify` CLI command or explicit expected-identity/provenance/version/arch check distinguishing development-only unsigned/ephemeral-cert artifacts from production releases.

### 2.2 P0.3 Security Surface Gaps
1. **IPC Concurrency & Slowloris DoS (`core/rust/crates/ipc-server/src/lib.rs` lines 3447–3670):**
   - `serve_unix_socket_with_shutdown` spawns unbounded `tokio::spawn` tasks per accepted socket connection without an active-connection `Semaphore` cap.
   - `handle_stream_rw_with_shutdown` calls `read_bounded_line` with no read/idle timeout, allowing a stalled peer to hold a task slot and FD indefinitely.
   - `effective_operation_timeout` accepts client-supplied `timeout_secs` up to 3600s for any operation without capping short control-plane ops separately from bounded workload/install ops.
2. **Container & Host Environment Leakage / Mount Validation (`core/rust/crates/container-manager/src/lib.rs` lines 479–497, 657–798):**
   - `execute_command_with_timeout_streaming_and_cancel` inherits the entire parent process environment (`Command::new`), potentially leaking `GITHUB_TOKEN`, `GH_TOKEN`, OAuth/API keys, or `CUPRUM_*` secrets into build/container child processes instead of stripping sensitive env keys before applying `env_vars`.
   - `validate_host_mount_dir` checks only empty/colon/control chars, without rejecting sensitive system roots (`/`, `/etc`, `/proc`, `/sys`, `/dev`, `/boot`, `/root`, `/var/run/docker.sock`) or resolving symlinks/canonical paths when the mount directory exists.
   - Container `environment_variables` passed into `-e` does not filter dangerous overrides (`LD_PRELOAD`, `LD_LIBRARY_PATH` when unapproved, control tokens).
3. **Upstream Repository HTTP / SSRF / Size Bounds (`core/rust/crates/version-discovery-engine/src/repository_client.rs` lines 78–255):**
   - `LiveUpstreamTransport::get` does not validate `https://` scheme, reject loopback/private/link-local hosts (metadata `169.254.169.254`), disable cross-origin `Authorization` leakage on redirects (`ureq::Agent` redirects), or explicitly enforce a bounded response-body read cap in transport.
   - `git_ls_remote_tags` rejects empty/`-`-prefixed URLs but does not enforce `https://` scheme (allowing `ext::`, `file://`, `ssh://` or unencrypted `http://`).
4. **Installer Explicit Security & Development-Mode Guard (`distribution/linux/install.sh`, `distribution/windows/install.ps1`):**
   - `install.sh` / `install.ps1` verify RSA-SHA256 when `--cert` is supplied, but do not yet verify Sigstore `.sigstore.json` / Cosign bundles with expected repository certificate identity + OIDC issuer when configured, nor validate manifest version/architecture metadata vs target or cleanly enforce an explicit `--allow-unsigned-dev` opt-in for local dev builds vs fail-closed production defaults.
5. **CLI Audit & Dependency Vulnerability Baseline:**
   - Workspace `cargo audit`, adversarial P0.3 test suite (Section 21 12 checks), and threat-model / release-qualification documentation must all be verified and produced.

---

## 3. Functional & Security Requirements

### 3.1 P0.2 Release Engineering Requirements
1. **Pinned Toolchain & Reproducible Builds:**
   - Add `core/rust/rust-toolchain.toml` pinning the verified Rust toolchain (`1.100.0` matching host/CI, including `rustfmt` and `clippy`).
   - Configure deterministic release profile in `core/rust/Cargo.toml` (`codegen-units = 1`, `lto = "thin"`, `strip = "symbols"`, `panic = "abort"`) and deterministic build flags in `core/rust/.cargo/config.toml` / build scripts (`--remap-path-prefix`, `SOURCE_DATE_EPOCH`).
   - Record compiler (`rustc -vV`), Cargo, git commit SHA, target triple, libc, and `SOURCE_DATE_EPOCH` in release build metadata.
   - Verify reproducibility via two independent clean builds in separate directories (`package-release.sh --verify-reproducible` or release workflow check) confirming byte-for-byte identical SHA-256 hashes.
2. **Release Artifact Matrix & Manifest Schema:**
   - Support Linux `x86_64` (`amd64`, `x86_64-unknown-linux-gnu`) and `aarch64` (`arm64`, `aarch64-unknown-linux-gnu`) as qualified targets.
   - Upgrade `distribution/common/release-manifest.schema.json` and `distribution/common/package-release.sh` so each artifact records: `filename`, `architecture`, `target_triple`, `os`, `libc`, `rust_toolchain`, `commit`, `build_timestamp`, `size_bytes`, `sha256`, `signature`, and `provenance` metadata, plus SBOM (`cyclonedx`, `spdx`) and `signing` trust metadata (`oidc_issuer`, `certificate_identity_pattern`, `key_id`, `revocation_policy`).
3. **Cryptographic Signing, SBOM (SPDX + CycloneDX), & Provenance:**
   - Generate **both** CycloneDX 1.5 JSON (`sbom.cdx.json`) and SPDX 2.3 JSON (`sbom.spdx.json`) from `cargo metadata --locked` + `dependencies/python-requirements.lock`, including licenses, PURLs, component relationships (`dependencies`/`relationships`), and excluding dev-only workspace test dependencies from shipped runtime components; validate generated SBOM JSON structure.
   - Support GitHub Actions OIDC keyless signing via `sigstore/cosign-installer` (`cosign sign-blob --yes --bundle ...`) in `.github/workflows/release.yml`, alongside optional managed X.509 RSA fallback when `CUPRUM_SIGNING_PRIVATE_KEY` is configured, signing binaries/tarballs, `manifest.json`, `checksums.txt`, and SBOMs.
   - Generate SLSA build provenance (`actions/attest-build-provenance@v2`) across all release archives, installers, `manifest.json`, `checksums.txt`, and SBOMs, plus standalone signed provenance metadata in `manifest.json`.
   - Enforce clean source tree, exact tag match (`tags/v*`), green mandatory quality/test/reproducibility gates, and duplicate-release protection (`gh release view` check) before publication.
4. **Release Verification (`cuprum release verify` & `distribution/common/checksum-verify.sh`):**
   - Implement `cuprum release verify` subcommand in `cuprum-cli` (and update `distribution/common/checksum-verify.sh`, `install.sh`, `install.ps1`, `update.sh`, `update.ps1`) to validate: SHA-256 checksums, cryptographic signatures (Cosign bundle and/or trusted X.509 RSA cert), expected signing identity & OIDC issuer (`callmetechnophile/cuprum` release workflow), version consistency, target architecture match, and provenance/attestation presence.
   - Fail closed on tampering, signature mismatch, wrong identity, wrong architecture, or missing integrity metadata. Provide explicit `--allow-unsigned-dev` (CLI/installer) strictly labeled `DEVELOPMENT-ONLY / UNVERIFIED` and never enabled by default.

### 3.2 P0.3 Cross-System Security Hardening Requirements
1. **IPC Server Bounds (`ipc-server`):**
   - Enforce bounded concurrent connections (`MAX_ACTIVE_IPC_CONNECTIONS`, e.g. `tokio::sync::Semaphore`) and per-request read timeout (`IPC_READ_TIMEOUT`, e.g. 10s idle line read timeout) in `handle_stream_rw_with_shutdown`.
   - Keep `SO_PEERCRED` UID check, socket `0600` + atomic umask creation, and strict protocol/request validation; prevent untrusted `timeout_secs` from inflating short read/status ops arbitrarily.
2. **Process & Container Boundary Hardening (`container-manager`):**
   - Clear sensitive host environment variables (`env_remove` allowlisted secrets such as `GITHUB_TOKEN`, `GH_TOKEN`, `GOOGLE_*`, `CUPRUM_SIGNING_*`, `AWS_*`, etc. or explicit child env sanitization) before spawning `podman`/`buildah`/subprocesses in `execute_command_with_timeout_streaming_and_cancel`.
   - Harden `validate_host_mount_dir` to reject sensitive system paths (`/`, `/etc`, `/proc`, `/sys`, `/dev`, `/boot`, `/root`, `/var`, `/usr`, `/bin`, `/sbin`) and symlink escapes when canonicalizable.
   - Reject untrusted dangerous container env keys (`LD_PRELOAD`, `LD_AUDIT`) in `plan_podman_run_with_image` unless explicitly part of verified container spec.
3. **Upstream Transport Hardening (`version-discovery-engine`):**
   - Enforce `https://` scheme validation on `LiveUpstreamTransport::get` and `git_ls_remote_tags` (blocking `http://`, `file://`, `ext::`, `ssh://`, loopback/link-local `127.0.0.0/8`, `::1`, `169.254.0.0/16`, RFC1918 when SSRF risk applies — keeping test injection via mock trait untouched).
   - Disable automatic redirects or cap redirects while stripping `Authorization` headers across hosts, and enforce explicit max response size (`MAX_HTTP_RESPONSE_BYTES`).
4. **Installer, Credential, Backup, SQLite & Resource Controls:**
   - Ensure backup restore / SQLite / registration-server / secret-redaction checks pass all 12 adversarial P0.3 tests (traversal, symlink escape, shell/command injection, arbitrary mount, untrusted `http://`/metadata URL, forged signature/identity, tampered checksum, wrong arch, IPC oversized/stalled client, privilege denial without grant, log secret scrubbing, dev-only unsigned flag isolation).

---

## 4. Deliverables
- `core/rust/rust-toolchain.toml`, `core/rust/.cargo/config.toml`, hardened `core/rust/Cargo.toml`
- Hardened `.github/workflows/release.yml` & `.github/workflows/ci.yml`
- Upgraded `distribution/common/package-release.sh`, `distribution/common/release-manifest.schema.json`, `distribution/common/release-manifest.template.json`, `distribution/common/checksum-verify.sh`
- Hardened `distribution/linux/install.sh`, `distribution/linux/update.sh`, `distribution/windows/install.ps1`, `distribution/windows/update.ps1`
- `cuprum release verify` CLI verification implementation (`cuprum-cli`)
- Rust security fixes + adversarial tests across `ipc-server`, `container-manager`, `version-discovery-engine`, `security-manager`, `cuprum-core`, and `cuprum-cli`
- Documentation & qualification reports:
  - `docs/release/release-engineering.md`
  - `reports/release/release-qualification-report.md`
  - `docs/security/threat-model.md`
  - `docs/security/security-architecture.md`
  - `reports/security/security-qualification-report.md`
