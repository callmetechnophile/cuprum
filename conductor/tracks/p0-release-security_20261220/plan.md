# Implementation Plan — P0.2 Production Release Engineering & P0.3 Security Hardening

> **Gate Notice:** Per Conductor protocol, no application source files outside `conductor/` may be edited until the user confirms this specification and plan.

## Phase 1 — Toolchain Pinning & Reproducible Build Baseline (P0.2)
- [x] Add `core/rust/rust-toolchain.toml` pinning Rust toolchain `1.100.0` (matching Windows/Debian/CI) with `rustfmt` and `clippy` components.
- [x] Add `core/rust/.cargo/config.toml` configuring deterministic build flags (`--remap-path-prefix` for workspace and cargo home) and update `core/rust/Cargo.toml` with `[profile.release]` (`codegen-units = 1`, `lto = "thin"`, `strip = "symbols"`, `panic = "abort"`).
- [x] Embed reproducible build metadata (`CUPRUM_BUILD_COMMIT`, `CUPRUM_RUSTC_VERSION`, `CUPRUM_TARGET_TRIPLE`, `CUPRUM_BUILD_SOURCE_DATE_EPOCH`) cleanly via `cuprum-cli` `build.rs` without nondeterministic wall-clock timestamps.

## Phase 2 — SBOM, Release Manifest, Signing, Provenance & Workflow Hardening (P0.2)
- [x] Upgrade `distribution/common/release-manifest.schema.json` and `distribution/common/release-manifest.template.json` to require `target_triple`, `os`, `libc`, `rust_toolchain`, `commit`, `build_timestamp`, `sbom` (`cyclonedx`, `spdx`), `provenance`, and `signing` identity/trust-root/revocation metadata.
- [x] Upgrade `distribution/common/package-release.sh`:
  - Build reproducibly with pinned `SOURCE_DATE_EPOCH`, `TZ=UTC`, `LC_ALL=C`, and normalized `tar` flags; add `--verify-reproducible` mode executing two clean isolated builds and asserting identical SHA-256 checksums.
  - Generate validated **CycloneDX 1.5** (`sbom.cdx.json`) and **SPDX 2.3** (`sbom.spdx.json`) from `cargo metadata --locked --no-deps` / runtime dependency graph (excluding `dev-dependencies` from shipped runtime components, preserving licenses and dependency relationships) + `dependencies/python-requirements.lock`.
  - Sign archives, `manifest.json`, `checksums.txt`, and SBOMs with RSA-SHA256 when key provided and/or Sigstore Cosign bundle support (`cosign sign-blob`) in CI OIDC mode.
- [x] Update `.github/workflows/release.yml` and `.github/workflows/ci.yml`:
  - Pin Rust toolchain via `core/rust/rust-toolchain.toml`.
  - Enforce clean tree, exact tag commit check, duplicate GitHub release check (`gh release view`), formatting/clippy/test/audit gates, and double-clean-build reproducibility job (`linux-amd64`, `linux-arm64`).
  - Add Sigstore Cosign OIDC keyless signing (`id-token: write`) + `actions/attest-build-provenance@v2` over archives, installers, `manifest.json`, `checksums.txt`, and SBOMs.

## Phase 3 — Release Verifier CLI & Installer/Updater Fail-Closed Hardening (P0.2 + P0.3)
- [x] Implement `cuprum release verify` in `core/rust/crates/cuprum-cli`:
  - Validates artifact SHA-256, detached signature (`openssl` / RSA-SHA256 or `cosign` bundle when present), expected signing identity & OIDC issuer, manifest version, target architecture, and provenance presence.
  - Rejects modified artifacts, bad checksums, invalid signatures, unexpected identities, missing integrity metadata, and architecture mismatches; provides explicit `--allow-unsigned-dev` strictly marked development-only.
- [x] Update `distribution/common/checksum-verify.sh`, `distribution/linux/install.sh`, `distribution/linux/update.sh`, `distribution/windows/install.ps1`, and `distribution/windows/update.ps1` to verify signing identity, version, target architecture, Cosign bundle (if configured), and fail closed unless `--allow-unsigned-dev` is explicitly passed for local testing.

## Phase 4 — Cross-System Security Hardening & Adversarial Tests (P0.3)
- [x] **`ipc-server` (`core/rust/crates/ipc-server/src/lib.rs`):**
  - Add bounded concurrent connection semaphore (`MAX_ACTIVE_IPC_CONNECTIONS`) and per-line idle read timeout (`IPC_READ_TIMEOUT`) in `serve_unix_socket_with_shutdown` / `handle_stream_rw_with_shutdown`.
  - Tighten `effective_operation_timeout` bounds so quick read operations cannot be held open arbitrarily.
- [x] **`container-manager` (`core/rust/crates/container-manager/src/lib.rs`):**
  - Sanitize inherited host environment variables in `execute_command_with_timeout_streaming_and_cancel` (strip token/secret prefixes such as `GITHUB_TOKEN`, `GH_TOKEN`, `GOOGLE_`, `CUPRUM_SIGNING_`, `AWS_`, `AZURE_`, `OPENAI_`, `ANTHROPIC_`) before applying explicit `env_vars`.
  - Harden `validate_host_mount_dir` to block system roots (`/`, `/etc`, `/proc`, `/sys`, `/dev`, `/boot`, `/root`, `/var`, `/usr`, `/bin`, `/sbin`) and canonicalize existing paths against symlink escape; disallow `LD_PRELOAD`/`LD_AUDIT` overrides in container env vars.
- [x] **`version-discovery-engine` (`core/rust/crates/version-discovery-engine/src/repository_client.rs`):**
  - Enforce `https://` URL validation (rejecting `http://`, `file://`, `ext::`, `ssh://`, loopback, RFC1918, and cloud metadata `169.254.169.254` hosts) for both `LiveUpstreamTransport::get` and `git_ls_remote_tags`.
  - Enforce redirect limit (`0` cross-host credential forwarding) and bounded HTTP response size (`MAX_HTTP_RESPONSE_BYTES`).
- [x] Add automated adversarial tests covering all 12 Section 21 P0.3 attack scenarios across `cuprum-core`, `ipc-server`, `container-manager`, `version-discovery-engine`, `security-manager`, and `cuprum-cli` + installer integration tests.

## Phase 5 — Verification, Double-Build Reproducibility Check, & Documentation
- [x] Run in Linux/Debian WSL2 (`D:\Packages` caches):
  - `cargo fmt --all -- --check`
  - `cargo clippy --workspace --all-targets --all-features -- -D warnings`
  - `cargo test --workspace --all-features --locked`
  - `cargo audit`
  - Two independent clean release builds + SHA-256 comparison (`package-release.sh --verify-reproducible`)
  - SBOM validation (CycloneDX + SPDX) and release verifier positive & adversarial checks
  - Windows PowerShell syntax / AST + installer verification check
- [x] Write documentation & qualification reports grounded solely in observed runs:
  - `docs/release/release-engineering.md`
  - `reports/release/release-qualification-report.md`
  - `docs/security/threat-model.md`
  - `docs/security/security-architecture.md`
  - `reports/security/security-qualification-report.md`
- [x] Update `conductor/tracks.md` and `conductor/tracks/p0-release-security_20261220/metadata.json`, open PR from `hardening/p0-release-security` to `main` (do not merge).

---

## Handoff Summary (Roo Code / FreeLLMAPI Modular Notes)
- **Scope Boundary:** P0.2 (`core/rust/Cargo.toml`, `rust-toolchain.toml`, `.cargo/config.toml`, `.github/workflows/release.yml`, `distribution/*`, `cuprum-cli`) and P0.3 (`ipc-server`, `container-manager`, `version-discovery-engine`, `cuprum-cli`, `distribution/*`). No P1 feature expansion, no native Windows Rust daemon changes.
- **Storage Constraint:** Set `CARGO_HOME` / temporary build dirs in Debian or `D:\Packages\`—never cache downloads on `C:\`.
- **Execution Order:** Phase 1 -> Phase 2 -> Phase 3 -> Phase 4 -> Phase 5 verification & reports -> PR.
