# APT Release Readiness — P0/P1 Implementation Work Package

**Status:** Draft implementation work package. This document is not evidence that the listed fixes or package artifacts already exist.

## Objective

Make Cuprum eligible for a controlled first APT release on **Ubuntu 24.04 LTS and Debian 13**, for **amd64 and arm64**, after security and package lifecycle gates pass.

The first release must not expand Cuprum's supported distribution matrix. This work targets Debian-family hosts only. It does not produce or publish a package until the implementation and qualification gates below pass.

## Release-blocking P0

### P0.1 — Remove GitHub credential disclosure

**Affected:** `core/rust/crates/version-discovery-engine/src/repository_client.rs`

Required implementation:
- Parse upstream URLs with a standards-compliant URL parser.
- Attach a GitHub bearer token only when scheme is HTTPS, normalized host is exactly `api.github.com`, effective port is 443, and the URL has no username/password.
- Remove ambient `GITHUB_TOKEN` / `GH_TOKEN` lookup from generic discovery transport. Introduce an explicit, opt-in credential-provider boundary or keep requests anonymous until that provider is implemented.
- Preserve redirect refusal for authenticated requests. Never forward authorization across origins.
- Avoid logging credential values or authorization headers.

Required tests:
- Reject path/query substring tricks, suffix/lookalike hosts, userinfo, non-default ports and non-HTTPS URLs.
- Assert no Authorization header is sent to untrusted origins.
- Assert anonymous requests remain anonymous.
- Positive test for an explicitly configured token provider, if one is implemented in this change.

### P0.2 — Close DNS-based SSRF and rebinding gaps

**Affected:** upstream HTTP and Git transport in `version-discovery-engine`.

Required implementation:
- Resolve every A and AAAA result and reject loopback, private, link-local, unspecified, multicast, reserved and otherwise non-global destinations.
- Do not perform a validation-only DNS lookup and then allow the HTTP client or Git to resolve the hostname again. That design remains vulnerable to rebinding.
- Use a transport that connects to a validated/pinned destination while preserving TLS SNI and certificate hostname validation, or use a controlled egress proxy that enforces destination policy at connection time.
- Keep redirects disabled. If redirect support is ever introduced, validate and pin each new destination independently.
- Apply equivalent policy to Git tag discovery, not only HTTP requests.
- If safe pinning cannot be implemented for Git in this PR, disable remote Git tag discovery by default and return an explicit policy error rather than claiming SSRF protection.

Required tests:
- Resolver fixtures for IPv4/IPv6 loopback, RFC1918, IPv6 ULA, link-local, multicast, reserved, public-only and mixed public/private answers.
- DNS answer changes between lookup and connect must not permit a connection to an unvalidated address.
- Verify blocked destinations are rejected before any socket connection.
- Verify TLS hostname validation remains enabled for pinned connections.

### P0.3 — Replace metadata-controlled container networking

**Affected:** `core/rust/crates/container-manager/src/lib.rs` and the caller that constructs each run plan.

Required implementation:
- Remove `CUPRUM_ALLOW_NETWORK=1` as an authorization mechanism.
- Add a typed network capability request to the tool execution contract. Registry metadata may request a capability but must never grant it.
- Require an explicit runtime authorization decision scoped to user, project, tool identity/digest and execution.
- Default to `--network=none`; reject requested network access if the authorization context is absent, expired or revoked.
- Support a deny-by-default policy and an explicit restricted-egress profile. Do not silently grant unrestricted network access.
- Record the effective decision and reason in the existing audit/telemetry path. Do not log secrets.
- Ensure CLI output/inspection exposes the requested and effective network policy before execution.

Required tests:
- No request => network disabled.
- Manifest request without user grant => rejected.
- Valid per-run grant => only the selected network profile is enabled.
- Expired/revoked/wrong-project/wrong-tool grant => rejected.
- Audit event emitted for allow and deny decisions.

## P0 package qualification

### P0.4 — Build and verify Debian packages

Create a reproducible Debian packaging definition for:
- `cuprum` CLI binary.
- `cuprumd` daemon binary.
- Required runtime data/catalog/schema files only.
- systemd unit and tmpfiles/runtime-directory integration, if required by the existing daemon model.

Package rules:
- Do not bundle Podman, Buildah, GPU drivers, proprietary engineering tools, Python adapters' optional cloud CLIs, or large tool images.
- Declare only verified runtime dependencies. Keep optional workload dependencies outside the core package.
- Preserve user data, project files, registries, databases, credentials and workspaces during upgrades and removal.
- The daemon must run under a dedicated non-root service identity only if the current IPC, user-session and rootless Podman architecture is explicitly adapted and tested for that model. Otherwise retain the existing per-user daemon lifecycle; do not force a system-wide root daemon.
- No post-install script may silently grant rootful container execution or mutate user subordinate UID/GID mappings without an explicit documented setup step.

Required artifacts:
- Debian source packaging metadata and build scripts.
- Separate binary packages only if dependency and lifecycle boundaries justify them; otherwise one package.
- amd64 and arm64 package builds.
- Package manifest and SHA-256 checksums.

### P0.5 — Clean install, removal and systemd qualification

Automate tests on clean Ubuntu 24.04 and Debian 13 VMs/containers where systemd behavior can be meaningfully tested.

Test:
- Fresh install from local APT repository.
- Binary paths, ownership, modes and package file list.
- Daemon start, health check, stop and restart.
- Socket ownership and access-control behavior.
- Rootless Podman integration under the intended user context.
- No service starts with elevated privileges unexpectedly.
- Uninstall removes package-owned files and units but preserves user data/configuration by default.
- Reinstall after removal.
- Interrupted installation recovery.

A container-only smoke test is not sufficient evidence for systemd and user-session behavior.

## P1 release engineering

### P1.1 — Architecture and OS matrix

Required matrix:
- Ubuntu 24.04 LTS / amd64.
- Ubuntu 24.04 LTS / arm64.
- Debian 13 / amd64.
- Debian 13 / arm64.

For each target:
- Verify package architecture metadata and ELF architecture.
- Verify libc and minimum runtime compatibility.
- Run `cuprum --version`, `cuprum doctor`, daemon health and IPC smoke tests.
- Verify package dependencies resolve from supported distribution repositories.
- Record actual results; do not infer arm64 support from cross-compilation alone.

### P1.2 — Dependency and compatibility contract

- Audit every linked/shared runtime dependency using package metadata and `ldd`/equivalent inspection in the target environment.
- Declare dependencies using Debian package names and minimum versions validated on both target releases.
- Keep optional Podman/Buildah/Skopeo and hardware drivers separate from mandatory package dependencies where possible.
- Document kernel, systemd, user namespace, subordinate UID/GID and rootless container prerequisites.
- Fail with actionable diagnostics when a prerequisite is missing; do not silently fall back to rootful mode.

### P1.3 — Upgrade, rollback and data migration

- Define package versioning and supported upgrade paths.
- Test N-1 to N upgrade and reinstall of the same version.
- Test interrupted upgrades and package-manager rollback behavior.
- Preserve user databases, configuration, projects, credentials and generated artifacts.
- Run database migrations transactionally with backups and integrity checks.
- Never downgrade a database schema automatically without a verified recovery path.
- Keep package removal separate from destructive purge; purge must require explicit user action.

### P1.4 — Signed APT repository

- Publish packages through a dedicated APT repository.
- Sign repository metadata using an offline/root-controlled signing key or a tightly controlled signing service.
- Use `Signed-By` scoped keyrings; never use deprecated global `apt-key`.
- Provide a documented key fingerprint, rotation and revocation procedure.
- Generate and sign `InRelease` and `Release.gpg`; validate repository metadata before publishing.
- Separate package signing/repository signing credentials from ordinary CI build jobs.
- Do not place long-lived private signing keys in repository contents or ordinary workflow secrets.

### P1.5 — SBOM, provenance and reproducibility

For every published architecture:
- Generate SPDX and CycloneDX SBOMs.
- Attach build provenance with source commit, workflow identity, toolchain, target architecture and artifact digest.
- Sign package artifacts and repository metadata.
- Verify signatures and provenance in a clean consumer environment.
- Build twice in isolated clean environments and compare outputs; document any unavoidable non-reproducible fields.
- Publish checksums and retain immutable release artifacts.

## CI and acceptance gates

Add CI jobs for:
1. Rust format, lint, unit and integration tests.
2. Security regression tests for P0.1–P0.3.
3. Debian package build for amd64 and arm64.
4. Package metadata/dependency validation.
5. Clean install, upgrade, uninstall and reinstall tests.
6. Ubuntu 24.04 and Debian 13 runtime smoke tests on both architectures.
7. SBOM and provenance generation/verification.
8. Repository metadata signing and APT client verification in a staging repository.

A green build is necessary but not sufficient. Mark each matrix cell as passed only after its test actually ran on that OS/architecture.

## Explicit non-goals

- Publishing a public APT repository before all P0/P1 gates pass.
- Supporting distributions outside Ubuntu 24.04 and Debian 13 in the first APT release.
- Installing GPU drivers or proprietary engineering software.
- Bundling Podman/Buildah or container images into the Cuprum package.
- Rootful container fallback.
- Claiming SurrealDB, cloud synchronization, CUDA, HPC or Mutation Mode runtime support based on roadmap documentation.
- Changing the existing local Unix-domain-socket IPC into a network service.

## Completion criteria

This work is complete only when:
- P0.1, P0.2 and P0.3 are implemented with regression tests and reviewed.
- P0.4 and P0.5 pass on the stated target matrix.
- All P1 items have verifiable CI evidence and documented operator procedures.
- Package install/upgrade/removal preserve user data.
- APT metadata signature verification succeeds from a clean client.
- SBOM, provenance and artifact signatures verify against the published artifacts.
- No release note claims broader compatibility or security assurance than the tests establish.

**Release rule:** keep the APT release blocked while any P0 gate is open or any P1 matrix cell lacks evidence.
