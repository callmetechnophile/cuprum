# Cuprum Release Engineering

## Toolchain Pinning & Reproducible Builds
- **Pinned Toolchain:** [rust-toolchain.toml](file:///d:/cuprum/rust-toolchain.toml) and [core/rust/rust-toolchain.toml](file:///d:/cuprum/core/rust/rust-toolchain.toml) pin Rust `1.100.1` (`minimal` profile with `rustfmt` and `clippy`).
- **Locked Dependencies:** All builds require `--locked` against [Cargo.lock](file:///d:/cuprum/core/rust/Cargo.lock) (`161` scanned dependencies).
- **Deterministic Release Profile:** [core/rust/Cargo.toml](file:///d:/cuprum/core/rust/Cargo.toml) sets `[profile.release]` to `opt-level = 3`, `lto = "thin"`, `codegen-units = 1`, `panic = "abort"`, `strip = "symbols"`, `debug = 0`, and `incremental = false`.
- **Path Normalization & Timestamps:** [package-release.sh](file:///d:/cuprum/distribution/common/package-release.sh) and [release.yml](file:///d:/cuprum/.github/workflows/release.yml) pass `--remap-path-prefix` for source tree, `CARGO_HOME`, and target output directories alongside `CARGO_INCREMENTAL=0`, `TZ=UTC`, `LC_ALL=C`, and deterministic `SOURCE_DATE_EPOCH`.
- **Compile-Time Metadata:** [build.rs](file:///d:/cuprum/core/rust/crates/cuprum-cli/build.rs) injects `CUPRUM_BUILD_COMMIT`, `CUPRUM_TARGET_TRIPLE`, `CUPRUM_BUILD_CHANNEL`, `CUPRUM_RUSTC_VERSION`, and `CUPRUM_BUILD_SOURCE_DATE_EPOCH` without embedding wall-clock timestamps.
- **Double-Clean-Build Gate:** `--verify-reproducible` (locally and in CI `build-linux-amd64` / `build-linux-arm64`) compiles two independent isolated clean directories and aborts unless `cuprum` and `cuprumd` produce identical SHA-256 checksums.

## Supported Target Matrix
| Target | Canonical Arch | Target Triple | libc |
|---|---|---|---|
| Linux x86_64 | `amd64` | `x86_64-unknown-linux-gnu` | `glibc` |
| Linux ARM64 | `arm64` | `aarch64-unknown-linux-gnu` | `glibc` |

## SBOM & Manifest Schema
- [release-manifest.schema.json](file:///d:/cuprum/distribution/common/release-manifest.schema.json) requires top-level `version`, `channel`, `commit`, `rust_toolchain`, `source_date_epoch`, `reproducibility`, `signing`, `sbom`, `provenance`, and per-architecture `artifacts` (`target_triple`, `os`, `libc`, `rust_toolchain`, `commit`, `build_timestamp`, `size_bytes`, `sha256`, `signature_file`).
- [package-release.sh](file:///d:/cuprum/distribution/common/package-release.sh) generates and validates both:
  - **CycloneDX 1.5** (`sbom.cdx.json`) using `cargo metadata --locked` graph traversal restricted to normal and build edges (omitting dev-only workspace test dependencies) plus `dependencies/python-requirements.lock`.
  - **SPDX 2.3** (`sbom.spdx.json`) preserving PURLs, SHA-256 hashes, license metadata, and `DESCRIBES` / `DEPENDS_ON` / `RUNTIME_DEPENDENCY_OF` relationships.

## Signing, Trust Root, Identity & Provenance
- **GitHub Actions OIDC Keyless Signing:** [release.yml](file:///d:/cuprum/.github/workflows/release.yml) uses `sigstore/cosign-installer@v3` (`id-token: write`) to emit `.sigstore.json` bundles for release archives, manifests, checksums, installers, and SBOMs.
  - **Expected OIDC Issuer:** `https://token.actions.githubusercontent.com`
  - **Expected Certificate Identity Pattern:** `^https://github\.com/callmetechnophile/cuprum/\.github/workflows/release\.yml@refs/tags/v.*$`
- **X.509 RSA-SHA256 Signing:** Detached `.sig` signatures are verified with `release-cert.pem` (and pinned in released `install.sh` / `install.ps1` installers). Private signing keys (`CUPRUM_SIGNING_PRIVATE_KEY`) never enter source control.
- **Key Rotation & Revocation:** Production signing certificates rotate per release cycle or immediately upon suspected compromise (`signing.key_rotation_policy` / `signing.revocation_policy`); revoked or unpinned certificates are rejected fail-closed.
- **SLSA Provenance Attestation:** `actions/attest-build-provenance@v2` covers `cuprum-linux-amd64.tar.gz`, `cuprum-linux-arm64.tar.gz`, `manifest.json`, `checksums.txt`, `sbom.cdx.json`, `sbom.spdx.json`, `install.sh`, and `install.ps1`.
- **Release Gate Ordering:** Source validation (clean tree, tag == `Cargo.toml` version, non-duplicate GitHub Release check) -> formatting/clippy/tests/`cargo audit`/`pip-audit` + Windows bootstrapper tests -> amd64 & arm64 double-clean-build reproducibility checks -> packaging, SBOMs, dual signing & `cuprum release verify` -> provenance attestation -> GitHub Release publication.

## Verification Procedure
```bash
cuprum release verify \
  --manifest manifest.json \
  --signature manifest.json.sig \
  --artifact cuprum-linux-amd64.tar.gz \
  --arch amd64 \
  --cert release-cert.pem \
  --version 0.1.0 \
  --require-provenance
```
For local unsigned development bundles only, pass `--allow-unsigned-dev` explicitly; production verification refuses missing certificates, signatures, mismatched identities, architecture mismatches, or tampered artifacts.
