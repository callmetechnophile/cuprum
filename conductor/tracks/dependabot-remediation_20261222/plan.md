# Plan: Remediate & Merge Dependabot PRs

- [x] **0. Inspect Failing Dependabot PRs & Call Sites**
  - Identified CodeQL `v3`/`v4` split on `#38`/`#39`, transient `rustup` flake on `#42` (verified `v4.2.2` `subject-path` compatibility and triggered failed-job rerun), and all 10 `sha2` `LowerHex` `.finalize()` call sites blocking `#44`.

- [x] **1. Group CodeQL Action in Dependabot & Upgrade CodeQL to v4 (`#38` + `#39`)**
  - Add a `codeql-action` group (`patterns: ["github/codeql-action*"]`) under `github-actions` in `.github/dependabot.yml`.
  - Update both `init` and `analyze` in `.github/workflows/codeql.yml` to `@536ab0cf61cdc964bbc218ac93b5274e7c297b2c # v4.39.7`.

- [x] **2. Add Shared Byte-to-Hex Helper & Update Rust Callers for `sha2` `0.11.3` (`#44`)**
  - Expose `encode_lower_hex(bytes: &[u8]) -> String` in `hpc-contracts/src/lib.rs` and a shared local `digest_hex` helper in `security-manager/src/crypto.rs`.
  - Update `container-manager/src/pbs_podman.rs`, `cuprum-core/src/{backup.rs,device_registry.rs,graph_context.rs}`, `environment-engine/src/hpc_preflight.rs`, `hpc-control-plane/src/{bootstrap.rs,mtls.rs}`, and `security-manager/src/{crypto.rs,keystore.rs}` to format digests without `GenericArray: LowerHex`.
  - Bump `core/rust/Cargo.toml` (`sha2 = "0.11"`) and update `core/rust/Cargo.lock` cleanly via Cargo/PR `#44`.

- [x] **3. Verify Locally, Pass CI & Merge Target PRs**
  - Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`, `cargo test --locked --workspace --all-features`, and `pytest -ra tests/test_docs_and_workflows_consistency.py`.
  - Ensure all checks pass across `#42`, the grouped CodeQL + `sha2` PR(s), and any approved green Dependabot PRs (`#37`, `#40`, `#41`, `#43`, `#45`, `#46`), close superseded `#38`/`#39` with cross-reference comments, and leave `main` cleanly updated.
