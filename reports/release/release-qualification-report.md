# Release Qualification Report — P0.2 Production Release Engineering

- **Branch:** `hardening/p0-release-security`
- **Baseline Commit:** `50be24aadfc6dd54a1bb75fd3a3f09a057f155f48ff2fce44ccfb1f8d4e71e03`
- **Environment:** Debian GNU/Linux 13 (trixie) inside WSL2 (`x86_64`) + Windows host PowerShell `.NET` verification
- **Pinned Toolchain:** Rust `1.100.1` (`rustc 1.100.1 (20ddd0171 2026-11-25)`)

## 1. Reproducible Double-Clean-Build Result
Executed `distribution/common/package-release.sh --version 0.1.0 --build-native --verify-reproducible`:
- Two independent clean source trees (`src-a`, `src-b`) and separate `CARGO_TARGET_DIR` directories compiled with `--locked`, `CARGO_INCREMENTAL=0`, `TZ=UTC`, `LC_ALL=C`, `SOURCE_DATE_EPOCH=1797769892`, and `--remap-path-prefix` flags.
- Both `cuprum` and `cuprumd` release binaries matched byte-for-byte across Build A and Build B.
- Packaged tarball: `cuprum-linux-amd64.tar.gz`
  - **Size:** `8024485` bytes
  - **SHA-256:** `70c6e87e121411d67f468bba5b2afaf8ee6b3696c9ce847ca05e3bf5d60a7dcf`
  - **Manifest `reproducibility.double_build_checked`:** `true`

## 2. SBOM Generation & Validation
- **CycloneDX 1.5 (`sbom.cdx.json`):** `208` runtime components, `208` dependency nodes, `sha256=833e6dec7340889932e123248d32649b99cb678adfdce788c463c9c0ec0d72c7` (dev-only crates excluded via `cargo metadata --locked` normal/build graph traversal).
- **SPDX 2.3 (`sbom.spdx.json`):** `209` packages, `464` relationships, `CC0-1.0`, `sha256=edbb0914c464a5614c37e9fc9ea00b42402ed9b368f566cb4628f49808dddc02`.
- Validated generated `manifest.json` and [release-manifest.template.json](file:///d:/cuprum/distribution/common/release-manifest.template.json) against [release-manifest.schema.json](file:///d:/cuprum/distribution/common/release-manifest.schema.json) with `jsonschema`.

## 3. Cryptographic Verification & Fail-Closed Testing
- **Local Test Signing Key:** Ephemeral self-signed RSA-2048 X.509 test certificate (`openssl req -x509`, never committed).
- **`cuprum release verify` CLI:**
  - Verified signed `manifest.json` + `cuprum-linux-amd64.tar.gz` (`build_classification: "PRODUCTION-SIGNED"`, `signature_verified: true`, `signing_identity_verified: true`, `provenance_listed: true`).
  - Unit & integration checks (`release_verify_validates_signed_bundle_and_blocks_adversarial_failures`) confirmed rejection of missing cert, corrupted signature, version mismatch, architecture mismatch, tampered tarball, and unexpected OIDC issuer/identity, plus explicit `"DEVELOPMENT-ONLY-UNSIGNED"` labeling for `--allow-unsigned-dev`.
- **`checksum-verify.sh`:** Verified valid bundle (`VERIFIED: cuprum-linux-amd64.tar.gz (version=0.1.0, arch=amd64, sha256=70c6e87e121411d67f468bba5b2afaf8ee6b3696c9ce847ca05e3bf5d60a7dcf)`).
- **Windows Host Verifier (`distribution/windows/install.ps1 -VerifyOnly`):** Passed `.NET` `X509Certificate2` RSA-SHA256 + SHA-256 + size check (`0.1.0`, `amd64`).
- **Installer Suite (`tests/integration/test_distribution_installer.py` & `tests/integration/test_windows_admin_installer.py` in Debian WSL2):** `11 passed, 5 skipped` (the 5 skipped tests require native Windows `os.name == "nt"`).

## 4. Environment Scope Note (CI-Only Controls)
- Live Sigstore Cosign OIDC keyless signing (`ACTIONS_ID_TOKEN_REQUEST_URL`), `actions/attest-build-provenance@v2` SLSA bundle upload, and native `ubuntu-24.04-arm` (`aarch64-unknown-linux-gnu`) double-clean-build verification are wired in [release.yml](file:///d:/cuprum/.github/workflows/release.yml) and execute on GitHub Actions release runners where OIDC tokens and ARM64 runners are provisioned.
