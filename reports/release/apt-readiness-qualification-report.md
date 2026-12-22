# Cuprum P0/P1 Security Hardening & Debian APT Release Readiness Qualification Report

- **Date:** 2026-12-22
- **Branch:** `release/apt-readiness-p0-p1` (PR `#35`, anchored to `main` commit `fec33e31e2684ac0ec557db7de994272bc10e355a7408893ec6bc62a05e913b6`)
- **Rust Toolchain:** `rustc 1.100.1 (20ddd0171 2026-11-25)` (`--locked`)
- **Host Qualification Environment:** Windows 11 WSL2 (`Linux 6.18.64.2-microsoft-standard-WSL2`), Debian GNU/Linux 13 (`trixie`, `x86_64` / `amd64`), rootless Podman + Buildah.

---

## 1. Security Hardening Summary (`AUD-001`–`AUD-008`, `AUD-011`, `P0.1`–`P0.3`)

| Finding / Gate | Implementation | Verification | Status |
|---|---|---|---|
| **P0.1 / AUD-001 (`version-discovery-engine`)** | Added `ParsedHttpsUrl`, `is_authorized_github_api_target` (exact `https://api.github.com:443`, userinfo rejected), explicit `UpstreamCredentialProvider` trait (`NoCredentials` default removing ambient `GITHUB_TOKEN`/`GH_TOKEN` fallback), disabled unpinned `git ls-remote`. | `cargo test -p version-discovery-engine` (8 unit + 6 integration tests incl. mock wire auth leakage capture) | **PASS** |
| **P0.2 / AUD-002 (`version-discovery-engine`)** | Added `DnsResolver`, `is_globally_routable_ip` (blocks IPv4/IPv6 loopback, RFC1918, CGNAT, link-local, ULA, multicast, doc, reserved, IPv4-mapped), `resolve_and_validate_upstream_addrs`, and `ureq::AgentBuilder::resolver` socket pinning. | `cargo test -p version-discovery-engine` (DNS rebinding & private IP rejection tests) | **PASS** |
| **P0.3 / AUD-003 (`container-manager` / `registry-engine`)** | Removed `CUPRUM_ALLOW_NETWORK=1` env override; added `NetworkAccessProfile`, `NetworkAuthorizationGrant` (tool/project/actor/digest/expiry/revocation + allowlisted destinations), defaulting to `--network=none` + `NetworkDecisionAudit`. | `container-manager::p1_2_process_regression_tests::p0_3_aud_003_004_005_network_grant_strict_device_grammar_and_privilege_separation` | **PASS** |
| **AUD-004 (`container-manager` / `cuprum-core`)** | Separated `validate_cdi_device_id` (`nvidia.com/gpu=<id>`) from `validate_device_node_path`; tightened `/dev/*` to strict numeric/exact grammars + `symlink_metadata` char/block device check when present on host. Updated `cuda_compute.rs` CDI routing. | `container-manager` unit suite (25 tests) + `cuprum-core::cuda_auto_compute_tests` | **PASS** |
| **AUD-005 (`container-manager`)** | Decoupled `--privileged` completely from `HardwarePassthroughSpec::explicit_grant`; requires `PrivilegedExecutionApproval { approved, reason, approved_by }` and enforces `global_deny_privileged`. | `container-manager::p1_2_process_regression_tests::p0_3_aud_003_004_005_network_grant_strict_device_grammar_and_privilege_separation` | **PASS** |
| **AUD-006 / AUD-007 / AUD-008** | Pinned every third-party `uses:` action in `.github/workflows/*.yml` to 40-char commit SHAs; scoped `release.yml` top-level `permissions: contents: read` with write scopes limited to `package-and-publish`; added `.github/dependabot.yml` and `.github/workflows/codeql.yml`. | `pytest tests/test_docs_and_workflows_consistency.py` (5 passed) | **PASS** |
| **AUD-011 (`README.md`)** | Removed unverified `openSUSE`/`zypper` claims, updated workspace crate count (`21` matching `core/rust/Cargo.toml`), added `hpc-contracts`/`hpc-control-plane`, updated schema `v20` & implemented roadmap state. | `pytest tests/test_docs_and_workflows_consistency.py` | **PASS** |

---

## 2. Debian `.deb` Package & Signed APT Repository (`P0.4`–`P0.5`, `P1.1`–`P1.5`)

- **Packaging Assets:** [packaging/debian/control.in](../../packaging/debian/control.in), [postinst](../../packaging/debian/postinst), [prerm](../../packaging/debian/prerm), [postrm](../../packaging/debian/postrm), [cuprumd.service](../../packaging/debian/cuprumd.service) (user-session service under `/usr/lib/systemd/user/cuprumd.service`), [distribution/linux/build-deb.sh](../../distribution/linux/build-deb.sh), and [distribution/linux/verify-apt-repo.sh](../../distribution/linux/verify-apt-repo.sh).
- **Reproducible Double-Build (`amd64`, `SOURCE_DATE_EPOCH=1735689600`):**
  - Build A (`cuprum_0.1.0_amd64.deb`): `c33c085b82c436f6b8325b18fcadfb88b1d0bac3c7c42a852c39f735fc802c43` (`6,876,720` bytes, `Installed-Size: 20196` KB)
  - Build B (`cuprum_0.1.0_amd64.deb`): `c33c085b82c436f6b8325b18fcadfb88b1d0bac3c7c42a852c39f735fc802c43` (identical SHA-256)
- **Runtime ELF Shared Library Audit (`readelf -d` / `ldd`):**
  - `DT_NEEDED` for both `cuprum` and `cuprumd`: `ld-linux-x86-64.so.2`, `libc.so.6`, `libgcc_s.so.1`, `libm.so.6`
  - Declared `Depends`: `libc6 (>= 2.38), libgcc-s1, ca-certificates`
  - Declared `Recommends`: `podman, buildah, skopeo, fuse-overlayfs, uidmap, slirp4netns, python3` (rootless Podman and proprietary vendor tools are never bundled in `.deb`)

### OS & Architecture Qualification Matrix

| Target OS / Arch | Signed APT Install (`Signed-By`) | Upgrade (`0.0.9 -> 0.1.0`) | CLI & Platform/Arch Checks | Rootless / Fail-Closed Verification | Uninstall Preserves User Data & Purge | Systemd PID 1 Service Session | Status |
|---|---|---|---|---|---|---|---|
| **Debian 13 (`trixie`) / `amd64`** | **PASS** (tampered `InRelease` rejected) | **PASS** | **PASS** (`cuprum --version`, `architecture`, `platform`, `doctor`) | **PASS** (minimal container fails closed when Podman absent; WSL2 Debian 13 host verified live `--activate`, `status`, `doctor`, `shutdown` from `.deb` payload as `uid=1000`) | **PASS** (`remove`, reinstall, `purge` preserve `/home/cuprumtest/Cuprum/projects/preserve-check.txt`) | **BLOCKED** inside container (`init_system: container_pid1`); user-session `.service` file installed at `/usr/lib/systemd/user/cuprumd.service`, zero root daemon spawned on install | **PASS (container + WSL2 host)** |
| **Ubuntu 24.04 (`noble`) / `amd64`** | **PASS** (`glibc 2.39` verified; tampered `InRelease` rejected) | **PASS** | **PASS** (`cuprum --version`, `architecture`, `platform`, `doctor`) | **PASS** (fail-closed `--activate` reports Tier-1 Debian authoritative requirement without Podman/fallback) | **PASS** (`remove`, reinstall, `purge` preserve `/home/cuprumtest/Cuprum/projects/preserve-check.txt`) | **BLOCKED** inside container (`init_system: container_pid1`); zero root daemon spawned on install | **PASS (container)** |
| **Debian 13 (`trixie`) / `arm64`** | **NOT TESTED** | **NOT TESTED** | **NOT TESTED** | **NOT TESTED** | **NOT TESTED** | **NOT TESTED** | **NOT TESTED** (local host is `amd64`; no local native `arm64` Debian VM/runner) |
| **Ubuntu 24.04 (`noble`) / `arm64`** | **NOT TESTED** | **NOT TESTED** | **NOT TESTED** | **NOT TESTED** | **NOT TESTED** | **NOT TESTED** | **NOT TESTED** (local host is `amd64`; `ubuntu-24.04-arm` compiles release binaries in `release.yml`) |

---

## 3. Executed Test Suites (Observed Outputs)

- `cargo fmt --manifest-path core/rust/Cargo.toml --all -- --check` -> **PASS** (exit `0`)
- `cargo clippy --manifest-path core/rust/Cargo.toml --workspace --all-targets --all-features --locked -- -D warnings` -> **PASS** (exit `0`, 0 warnings)
- `cargo test --locked --manifest-path core/rust/Cargo.toml --workspace --all-features` -> **PASS** (`216 passed, 0 failed, 1 ignored` across `67` test suites; 1 ignored is `p0_live_podman_rollback` which requires `--ignored`)
- `/opt/cuprum/venv/bin/python3 registry/validation/validate_registry.py` -> **PASS** (`11 categories, 137 unique tools`; `verified: 134`, `partially_verified: 1`, `requires_validation: 2`)
- `/opt/cuprum/venv/bin/pytest -ra tests interfaces/python/tests` -> **PASS** (`161 passed, 6 skipped`; 5 Windows-only PowerShell tests skipped on Linux + 1 live Google Drive external check skipped without token)
- `distribution/linux/verify-apt-repo.sh` against `docker.io/library/debian:trixie-slim` and `docker.io/library/ubuntu:24.04` -> **PASS** (`ALL APT LIFECYCLE CHECKS PASSED IN THIS CONTAINER` in both)

---

## 4. Remaining Honest Limitations

1. **Native `arm64` Runtime Verification:** Cross-compilation / `ubuntu-24.04-arm` release builds run in `release.yml`, whereas full APT container/VM lifecycle execution on physical/emulated `arm64` Debian 13 and Ubuntu 24.04 hosts remains unexecuted locally (`NOT TESTED`) and is not claimed from `amd64` tests.
2. **Real Systemd VM Boot & Logind User-Session Activation:** Minimal OCI containers run with `init_system: container_pid1` rather than PID 1 `systemd`; enabling `systemctl --user enable --now cuprumd.service` requires a VM or bare-metal Linux host with `systemd --user` lingering active.
3. **Production Offline GPG Signing Key:** Staging APT verification generates an ephemeral 3072-bit RSA key at verification time; production APT repository publishing must supply an offline/HSM-backed signing key and publish the public fingerprint separately.
