# Spec: Remediate & Merge Dependabot Dependency & Action PRs (#37–#46)

## Context

Enabling `.github/dependabot.yml` generated 10 dependency/action PRs (`#37`–`#46`):
- **6 already green (`19/19` CI checks):** `#37` (`actions/checkout` `7.0.1`), `#40` (`actions/upload-artifact` `7.0.2`), `#41` (`actions/setup-python` `7.1.0`), `#43` (`tar` `0.4.47`), `#45` (`toml` `1.2.3+spec-1.1.0`), `#46` (`base64` `0.23.1`).
- **4 failing (`#38`, `#39`, `#42`, `#44`):**
  - `#38` & `#39`: Dependabot bumped `github/codeql-action/analyze` and `github/codeql-action/init` separately from `3.39.7` to `4.39.7`, triggering CodeQL's step-version consistency error.
  - `#42`: `actions/attest-build-provenance` `2.4.0 -> 4.2.2` passed `18/19` jobs; `Debian 13 (Trixie)` hit a transient `rustup` toolchain auto-install flake (`cargo` component missing during download) and was re-run.
  - `#44`: `sha2` `0.10.9 -> 0.11.3` breaks compilation at callers relying on `format!("{:x}", h.finalize())` (`hybrid_array::Array` does not implement `LowerHex`).

## Goals

1. **Dependabot Grouping & CodeQL v4 (`#38` + `#39`):**
   - Add a `github/codeql-action` dependency group in `.github/dependabot.yml` so future updates never split `init` and `analyze` across separate PRs.
   - Update both `github/codeql-action/init` and `github/codeql-action/analyze` in `.github/workflows/codeql.yml` atomically to commit SHA `536ab0cf61cdc964bbc218ac93b5274e7c297b2c` (`v4.39.7`), closing superseded PRs `#38` and `#39`.
2. **Verify & Merge Provenance Upgrade (`#42`):**
   - Verify all `19/19` CI checks on `#42` pass after re-run (and `release.yml` `subject-path` input compatibility with `v4.2.2`) and squash-merge `#42`.
3. **Upgrade `sha2` to `0.11.3` Cleanly (`#44`):**
   - Update workspace `sha2 = "0.11"` in `core/rust/Cargo.toml` and `Cargo.lock`.
   - Replace `LowerHex` formatting of `Sha256::finalize()` with a shared helper (`hpc_contracts::encode_lower_hex` for crates depending on `hpc-contracts`: `container-manager/src/pbs_podman.rs`, `cuprum-core/src/{backup.rs,device_registry.rs,graph_context.rs}`, `environment-engine/src/hpc_preflight.rs`, `hpc-control-plane/src/{bootstrap.rs,mtls.rs}`, and a local helper in `security-manager/src/crypto.rs` for `crypto.rs` and `keystore.rs`), preserving exact hex output.
4. **Green CI & Clean Merge:**
   - Verify `cargo fmt`, `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`, `cargo test --locked --workspace --all-features`, and `pytest tests/test_docs_and_workflows_consistency.py`.
   - Merge all target PRs cleanly once CI passes 100%, leaving `main` green and clean.
