# Spec: PR #35 — P0/P1 Security Hardening & Debian APT Release Readiness

## Source Specifications
- [apt-release-readiness-p0-p1.md](../../../docs/implementation/apt-release-readiness-p0-p1.md)
- [2026-12-21-platform-security-technical-audit.md](../../../audit/2026-12-21-platform-security-technical-audit.md)

## Requirements Summary
1. **P0.1 / AUD-001 — Eliminate GitHub Token Origin Leakage (`version-discovery-engine`):**
   - Replace `url.contains("api.github.com")` with strict URL parsing (`https`, host exact match `api.github.com`, port `443`, no embedded `userinfo`).
   - Remove ambient `GITHUB_TOKEN`/`GH_TOKEN` reads from `LiveUpstreamTransport::get`; introduce explicit `CredentialProvider` trait with opt-in scoped bearer resolution and zero auth on redirects.
2. **P0.2 / AUD-002 — Eliminate DNS SSRF & Rebinding (`version-discovery-engine`):**
   - Resolve A/AAAA records via an explicit `DnsResolver` abstraction, reject all non-global IPs (loopback, RFC1918, CGNAT, link-local, ULA, multicast, unspecified, reserved), and pin the resolved `SocketAddr` directly into `ureq` transport (`resolver` hook) so no second unvalidated DNS resolution occurs.
   - Disable unpinned `git ls-remote` by default with explicit `RepositoryError::UnsupportedSource` SSRF policy refusal.
3. **P0.3 / AUD-003 — Typed Authorized Container Networking (`container-manager`):**
   - Remove `CUPRUM_ALLOW_NETWORK=1` env bypass.
   - Introduce typed `NetworkPolicySpec` (`None` vs `RestrictedEgress { destinations }`) + `NetworkAuthorizationGrant` (scoped to user, project, tool/digest, expiry, revocation). Default `--network=none`; deny unauthorized/expired/revoked/cross-project network requests and emit audit decisions.
4. **P2 / AUD-004 & AUD-005 — Strict Device Grammar & Privileged Mode Separation (`container-manager`):**
   - Separate CDI specifier checks (`validate_cdi_device_id`) from strict numeric device-node grammar (`/dev/nvidia[0-9]+`, `/dev/nvidiactl`, `/dev/nvidia-uvm`, `/dev/nvidia-modeset`, `/dev/dri/(card|renderD)[0-9]+`, `/dev/tty(USB|ACM)[0-9]+`, `/dev/video[0-9]+`, `/dev/bus/usb/[0-9]{3}/[0-9]{3}`), plus `symlink_metadata` char/block checks rejecting symlinks/regular files when present.
   - Separate `PrivilegedExecutionApproval` (per-run, high-risk, subject to `global_deny_privileged`) from `hw.explicit_grant` so hardware passthrough never implies `--privileged`.
5. **P2 / AUD-006, AUD-007, AUD-008, AUD-011 — CI Supply Chain & Docs Truthfulness:**
   - Pin third-party GitHub Actions to verified full commit SHAs across `.github/workflows/*.yml`.
   - Set workflow-wide `permissions: contents: read` in `.github/workflows/release.yml`, granting `write` only in publish/attestation jobs.
   - Add `.github/dependabot.yml` and `.github/workflows/codeql.yml`.
   - Fix `README.md` (remove `openSUSE`, update crate count `19` -> `21`, accurately reflect implemented vs planned features) and add a docs consistency pytest test.
6. **P0.4–P0.5 & P1.1–P1.5 — Debian `.deb` Packaging, Signed APT Repo & Qualification:**
   - Add Debian package build & staged signed-APT verification scripts (`packaging/debian/`, `distribution/linux/build-deb.sh`, `distribution/linux/verify-apt-repo.sh`) targeting Debian 13 & Ubuntu 24.04 (`amd64` / `arm64`) without bundling Podman, drivers, or proprietary tools, preserving user data across upgrades/removals.
   - Build & verify `.deb` (`amd64`) + `ldd` deps + clean rootless Podman `debian:trixie-slim` / `ubuntu:24.04` install/upgrade/remove/reinstall/signed-APT client test + add CI validation gates, documenting `arm64` / systemd VM status truthfully in `reports/release/apt-readiness-qualification-report.md`.
