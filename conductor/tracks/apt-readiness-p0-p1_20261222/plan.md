# Plan: PR #35 — P0/P1 Security Hardening & Debian APT Release Readiness

- [x] **0. Baseline & Security Audit Inspection**
  - Merged PR `#36` (`fec33e3`), anchored `release/apt-readiness-p0-p1` onto `main`, audited `AUD-001`..`AUD-011` and `docs/implementation/apt-release-readiness-p0-p1.md`.
  - Confirmed `dpkg-deb`, `gpg`, `apt-ftparchive`, and `ldd` availability in WSL Debian.

- [x] **1. P0.1 & P0.2: Harden `version-discovery-engine/src/repository_client.rs`**
  - Implement strict URL parser (`ParsedHttpsUrl`: `https`, normalized host, port, reject userinfo/control/whitespace).
  - Restrict GitHub token attachment strictly to exact `api.github.com:443` via an explicit `CredentialProvider` trait; remove ambient `GITHUB_TOKEN`/`GH_TOKEN` fallback.
  - Add `DnsResolver` + global IP classifier (`is_globally_routable_ip`) and pin resolved `SocketAddr` into `ureq::AgentBuilder::resolver` to close DNS SSRF & rebinding.
  - Fail closed on `git_ls_remote_tags` unless explicitly permitted via pinned safe endpoint policy.
  - Add comprehensive regression tests for substring/suffix/userinfo/port tricks, mock HTTP auth leakage, DNS rebinding / private/loopback/ULA fixtures, and pinned resolution.

- [x] **2. P0.3, AUD-004 & AUD-005: Harden `container-manager/src/lib.rs`**
  - Remove `CUPRUM_ALLOW_NETWORK=1`; add `NetworkAccessMode` / `NetworkPolicySpec` & `NetworkAuthorizationGrant` (project/user/tool/digest/expiry/revocation checks + audit decision output), defaulting to `--network=none`.
  - Tighten `validate_device_node_path` to exact numeric device grammars + `symlink_metadata` char/block verification when present, keeping CDI validation separate (`validate_cdi_device_id`).
  - Separate `PrivilegedExecutionApproval` (with `global_deny_privileged` override) from `HardwarePassthroughSpec::explicit_grant`.
  - Update `cuprum-core` callers and add security regression tests covering network, device grammar/symlinks, and privileged separation.

- [x] **3. AUD-006, AUD-007, AUD-008 & AUD-011: Workflows, CodeQL, Dependabot & README Consistency**
  - Resolve verified commit SHAs for all third-party actions in `.github/workflows/{ci.yml,release.yml,p1.2-native-debian13.yml,schema-update-automation.yml}` and pin them with version comments.
  - Scope `.github/workflows/release.yml` top-level `permissions: contents: read` and move write scopes strictly to publishing/attestation jobs.
  - Add `.github/dependabot.yml` and `.github/workflows/codeql.yml`.
  - Fix `README.md` (remove openSUSE, update 21-crate count, clarify feature status) and add automated docs consistency test in `tests/test_docs_and_workflows_consistency.py`.

- [x] **4. P0.4–P0.5 & P1.1–P1.5: Debian `.deb` Packaging, Signed APT Repo & CI/Qualification Gates**
  - Create reproducible `.deb` packaging assets (`packaging/debian/`, `distribution/linux/build-deb.sh`, `distribution/linux/verify-apt-repo.sh`) building clean `cuprum` packages (`cuprum` + `cuprumd` + catalog/schemas/user-service unit, zero bundled Podman/drivers/proprietary tools) with `Signed-By` GPG `InRelease`/`Release.gpg` staging repo generation and SBOM/checksum manifests.
  - Add `.deb` packaging & security/workflow lint gate into `.github/workflows/ci.yml` + `release.yml`.
  - Execute local `amd64` `.deb` build, `ldd` shared-lib audit, and ephemeral rootless Podman `debian:trixie-slim` & `ubuntu:24.04` install -> health check -> upgrade -> remove (data preservation) -> reinstall -> purge -> signed APT client `apt-get update` test; record all observed results and remaining `arm64`/systemd VM gates honestly in `reports/release/apt-readiness-qualification-report.md`.

- [x] **5. Verify Locally, Push & Complete PR #35**
  - Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`, `cargo test --locked --workspace --all-features`, `validate_registry.py`, and security/docs/APT pytest suites.
  - Mark PR `#35` ready, push, verify `15+/15+` GitHub CI passes, and merge `#35` into `main` cleanly!
