# Cuprum Platform Security & User-Facing Technical Audit

**Audit date:** 2026-12-21  
**Audited ref:** `main`  
**Audited commit:** `e9dd0fec178eff6b496ccacd6f8be7aa8f337eaf9f100f308fb7eb4aec61d1ac`  
**Status:** Source-review audit and remediation register. This document does not claim a penetration test, independent third-party assessment, or complete production qualification.

## 1. Executive assessment

Cuprum has meaningful security controls already present in the current `main` source: Unix IPC peer-credential checks, bounded IPC frames and connection counts, rootless Podman defaults, container resource limits, network isolation by default, backup archive SHA-256 validation, archive entry limits, duplicate/unlisted-entry rejection, signed release artifacts, and a current CI run that passed.

However, the audit found a confirmed credential-disclosure defect in upstream version discovery and several policy-hardening gaps. The platform is **not ready to claim security-complete or cloud-ready** until the P1 findings below are corrected and independently tested.

### Finding summary

| ID | Severity | Confidence | Area | User / platform impact |
|---|---|---|---|---|
| AUD-001 | **P1 High** | Confirmed source defect | GitHub token disclosure | A crafted HTTPS URL containing the text `api.github.com` can receive the user's GitHub token. |
| AUD-002 | **P1 High** | Confirmed validation gap; exploit depends on DNS/network | SSRF / upstream discovery | A hostname resolving to a private or link-local address can bypass literal-IP checks. |
| AUD-003 | **P1 High** | Confirmed policy design gap | Container network access | Tool metadata can enable unrestricted container networking without a distinct user authorization decision. |
| AUD-004 | **P2 Medium** | Confirmed source validation weakness | Hardware device passthrough | Broad path-prefix checks accept device paths that are not exact members of the intended allowlist. |
| AUD-005 | **P2 Medium** | Confirmed source behaviour; intended use must be reviewed | Privileged containers | A single boolean grant allows `--privileged`, bypassing the normal capability-drop and no-new-privileges flags. |
| AUD-006 | **P2 Medium** | Confirmed workflow configuration | CI/CD supply chain | Third-party GitHub Actions are referenced by mutable tags rather than immutable commit SHAs. |
| AUD-007 | **P2 Medium** | Confirmed workflow configuration | Release token scope | Release workflow grants write permissions at workflow scope, including jobs that only need read access. |
| AUD-008 | **P2 Medium** | Confirmed repository inventory | Security automation | No repository-level Dependabot or CodeQL workflow/configuration is present in the inspected `.github` tree. Account-level GitHub settings were not observable. |
| AUD-009 | **P2 Medium** | Confirmed product state | SurrealDB / cloud presence | SurrealDB and local-to-cloud synchronization are not implemented on `main`; PR #33 is a draft architecture document. |
| AUD-010 | **P2 Medium** | Confirmed product state | CUDA / HPC / Mutation Mode | Several advertised roadmap capabilities are planning-only draft PRs, not usable runtime features. |
| AUD-011 | **P3 Low** | Confirmed documentation defects | First-run expectations | README still lists openSUSE and describes a 19-crate workspace, while the current Cargo workspace contains 21 crates. |

Severity is a prioritization assessment, not a CVSS score. No CVSS vector is assigned without a complete threat model and exploitability validation.

## 2. P1 findings — fix before expanding trust boundaries

### AUD-001 — GitHub token can be sent to an attacker-controlled HTTPS URL

**Affected file:** `core/rust/crates/version-discovery-engine/src/repository_client.rs`  
**Evidence:** `LiveUpstreamTransport::get` validates the URL at line 154, then tests `url.contains("api.github.com")` at line 167 before attaching `GITHUB_TOKEN` / `GH_TOKEN` as an Authorization bearer header.

**Why this is a defect:** The substring test is not a hostname check. A URL such as `https://attacker.example/path/api.github.com` or `https://api.github.com.attacker.example/releases` contains the string but is not the GitHub API origin. If an untrusted or compromised registry/source record supplies such a URL, Cuprum can send the user's GitHub token to that origin.

**User impact:** A tool version-discovery request can disclose a personal or organization GitHub token. The token may grant repository access beyond the public metadata request.

**Required fix:**
1. Parse URLs with a standards-compliant URL parser; compare the normalized hostname for exact equality with `api.github.com`.
2. Require HTTPS, the expected port, no username/password, and an allowed path/origin before attaching credentials.
3. Never attach GitHub credentials to redirects; keep redirect following disabled for authenticated requests.
4. Do not read ambient process environment tokens in generic discovery code. Prefer an explicit credential-provider interface with least-privilege token scopes and user-controlled opt-in.
5. Ensure unauthenticated requests remain the default and never include credentials for arbitrary GitHub Enterprise or lookalike domains unless separately configured.

**Regression tests:** Reject path/query substring tricks, suffix domains, lookalike subdomains, non-default ports, userinfo URLs and redirect attempts. Use a local test server to assert that no Authorization header is sent to an untrusted origin. Add a positive test proving exact `api.github.com` requests can use an explicitly configured token provider.

### AUD-002 — DNS resolution can bypass private-address upstream URL checks

**Affected file:** `core/rust/crates/version-discovery-engine/src/repository_client.rs`  
**Evidence:** `validate_safe_upstream_url` rejects literal loopback, private, link-local and unspecified IP addresses and selected local hostname suffixes. For ordinary DNS names, it does not resolve and validate A/AAAA records before the HTTP or Git connection.

**Why this is a gap:** A public-looking HTTPS hostname can resolve to a private, loopback or link-local address. The current validation evaluates the hostname string, not the resolved destination. This leaves DNS rebinding and attacker-controlled DNS resolution outside the existing protection.

**User impact:** Depending on network topology and target service, version discovery could reach internal services or sensitive host/network endpoints.

**Required fix:**
1. Resolve all A and AAAA records immediately before connection and reject any blocked address.
2. Prevent DNS rebinding between validation and connect: pin the validated address for the connection or route requests through a controlled egress proxy that enforces destination policy.
3. Revalidate every redirect target if redirects are ever enabled.
4. Keep explicit allowlists for credential-bearing origins; destination safety alone is not sufficient to authorize sending credentials.
5. Add a configurable enterprise policy for allowed upstream domains.

**Regression tests:** Resolver fixtures returning loopback, RFC1918, IPv6 ULA, link-local, mixed public/private and changing answers. Assert that no connection is attempted when any resolved address violates policy.

### AUD-003 — Container network access is controlled by tool metadata, not an explicit runtime grant

**Affected file:** `core/rust/crates/container-manager/src/lib.rs`, around line 996.  
**Evidence:** The run plan disables networking unless `tool.container.environment_variables` contains `CUPRUM_ALLOW_NETWORK=1`.

**Why this is a gap:** A registry/tool definition can enable networking by carrying an environment-variable marker. The marker is not a typed capability request and does not prove that the current user approved network access for this execution. When enabled, the container receives ordinary network access rather than a destination-scoped policy.

**User impact:** A tool may communicate externally when the user expects an isolated/offline workload. A compromised or modified tool definition can widen the workload's network boundary.

**Required fix:**
1. Replace the environment-string convention with a typed manifest capability such as `network_access`.
2. Require a per-project/per-tool policy decision and explicit user approval for first use or privilege escalation.
3. Record the approval, actor, tool digest, project, destinations and expiry in the audit log.
4. Support deny-by-default and restricted egress profiles. Where feasible, allow only declared domains or endpoints through a proxy.
5. Make the CLI display network access before execution and show the effective policy in `inspect` / `doctor`.
6. Do not allow remote registry metadata alone to grant a local execution capability.

**Regression tests:** Default-deny test, unapproved manifest request rejection, approved request acceptance, revoked grant rejection, and audit-event assertions.

## 3. P2 findings — hardening and release quality

### AUD-004 — Hardware device allowlist uses broad prefix matching

**Affected file:** `core/rust/crates/container-manager/src/lib.rs`, `validate_device_node_path`, around line 110.  
**Evidence:** The validator accepts `trimmed.starts_with("/dev/nvidia")`, `/dev/dri/`, `/dev/ttyUSB`, `/dev/ttyACM`, `/dev/video` and `/dev/bus/usb/`.

**Why this is a weakness:** Prefix matching is broader than an exact device-node allowlist. It accepts names outside the intended device naming grammar. The current check also does not itself prove that the resolved target is a character/block device of the expected class.

**User impact:** A malformed or malicious device request can reach the Podman argument planner and produce confusing or unexpectedly broad passthrough attempts. Podman may reject some invalid paths, but runtime rejection is not a substitute for Cuprum-side validation.

**Required fix:**
1. Validate exact device names and numeric suffixes (for example, NVIDIA numbered nodes, ttyUSB/ttyACM numbers, video numbers and DRI render nodes).
2. Validate USB bus/device path components with strict numeric grammar.
3. Use `symlink_metadata` and verify expected character/block device type; reject symlinks and non-device files unless an explicit, separately reviewed rule exists.
4. Keep CDI identifiers in a separate typed validator from filesystem paths.
5. Require explicit device-specific grants and include the resolved device identity in audit records.

**Regression tests:** Accept known valid paths and reject prefix lookalikes, arbitrary files, symlinked paths, malformed USB paths, traversal and unsupported device classes.

### AUD-005 — A single explicit grant can enable a fully privileged container

**Affected file:** `core/rust/crates/container-manager/src/lib.rs`, around line 990.  
**Evidence:** If `tool.container.privileged && hw.explicit_grant`, the planner adds `--privileged`. The alternative branch adds `--cap-drop=ALL` and `--security-opt=no-new-privileges`.

**Why this needs hardening:** `--privileged` is materially broader than individual device or capability access. The same boolean used to authorize hardware passthrough is not a sufficiently expressive policy contract for full privileged execution.

**User impact:** A user approving a hardware access prompt may not understand that the resulting container receives broad host capabilities and device access.

**Required fix:**
1. Remove `privileged` from ordinary tool manifests and reject it by default.
2. Model privilege classes separately: device access, added groups, individual Linux capabilities, host mounts, network access and full privileged mode.
3. Require a separate, high-risk, per-run approval for full privileged mode, with a clear explanation and confirmation.
4. Prefer narrow capability/device grants and keep `--cap-drop=ALL` / `no-new-privileges` for normal execution.
5. Record the exact requested and granted privileges in provenance and audit events.
6. Add an administrator policy to prohibit full privileged mode globally.

**Regression tests:** Hardware grant must not imply privileged mode; a normal tool cannot request privileged mode through metadata; explicit high-risk approval is required; global deny policy wins.

### AUD-006 — Third-party GitHub Actions are not pinned to immutable commits

**Affected files:** `.github/workflows/ci.yml`, `.github/workflows/release.yml`.  
**Evidence:** Workflow references include `dtolnay/rust-toolchain@master`, `Swatinem/rust-cache@v2`, `actions/setup-python@v5`, `actions/upload-artifact@v4`, `actions/download-artifact@v4`, `sigstore/cosign-installer@v3` and `actions/attest-build-provenance@v2`.

**User impact:** A maintainer or upstream action-tag compromise can change code executed in CI/release jobs without a Cuprum commit. This matters most in the release workflow, which signs and publishes artifacts.

**Required fix:**
1. Pin every third-party action to a reviewed full commit SHA.
2. Keep a human-readable version comment beside each SHA.
3. Add Dependabot updates for GitHub Actions and Cargo/Python dependencies, with review required before updates.
4. Use a policy/check that rejects mutable action references in release workflows.
5. Review action permissions and transitive scripts before changing pinned revisions.

**Regression tests:** CI lint check fails on unpinned third-party action references; Dependabot PRs preserve SHA pinning.

### AUD-007 — Release workflow grants write permissions at workflow scope

**Affected file:** `.github/workflows/release.yml`.  
**Evidence:** Top-level permissions include `contents: write`, `id-token: write` and `attestations: write`.

**User impact:** Every job in the workflow inherits broader permissions than source-validation and build jobs need. Compromise of a low-trust job can therefore have a larger impact.

**Required fix:**
1. Set workflow-wide permissions to `contents: read`.
2. Grant `contents: write`, `id-token: write` and `attestations: write` only to the minimal packaging/attestation/publish job that needs them.
3. Split build and publish jobs if required to keep signing secrets and write-capable tokens away from untrusted build steps.
4. Keep signing material in the smallest possible job scope and use ephemeral runner storage.

**Regression tests:** Inspect the workflow permission map in CI; assert build/source jobs have read-only permissions and only the publishing job has the required write permissions.

### AUD-008 — No repository-level automated CodeQL / Dependabot configuration found

**Evidence:** The recursive `.github` tree on audited `main` contains four workflow files and no `.github/dependabot.yml` or CodeQL workflow. This does not reveal whether GitHub account-level security features are enabled.

**User impact:** Dependency updates and static security analysis may rely on manual checks. The existing CI runs `cargo audit` and project tests, but this is not equivalent to CodeQL, secret scanning or automated dependency update governance.

**Required fix:**
1. Add Dependabot configuration for Cargo, pip, GitHub Actions and container base images where supported.
2. Add CodeQL or an equivalent Rust/Python security analysis workflow.
3. Add secret scanning / push protection through repository settings where available.
4. Add dependency review for pull requests and fail on newly introduced known-vulnerable dependencies according to a documented severity policy.
5. Document which checks are GitHub-hosted settings versus repository workflow controls.

**Regression tests:** Open a test PR with an intentionally outdated vulnerable dependency in a disposable fixture and confirm the policy check reports it. Do not introduce a real secret to test secret scanning.

## 4. P2/P3 user-facing product and documentation gaps

### AUD-009 — SurrealDB and cloud synchronization are not implemented on main

**Evidence:** Current `core/rust/Cargo.toml` contains no SurrealDB SDK dependency. Current source still opens SQLite databases for core state, jobs and Drive state. PR #33 adds only `docs/architecture/surrealdb-local-cloud-architecture.md` and is a draft documentation PR.

**User impact:** Users cannot currently expect SurrealDB-backed graph storage, vector retrieval, local/cloud synchronization or multi-device shared project state. The architecture is a proposal, not a working feature.

**Required fix:**
1. Revise M2 PR #24 to make SurrealDB the unified persistence architecture rather than a separate graph layer over relational storage.
2. Qualify embedded SurrealDB and remote SDK behaviour, schema migrations, vector indexes, backup/restore and platform support before implementation.
3. Implement local storage first, then typed cloud access, device identity and an explicit sync engine.
4. Keep local-only paths, hardware state and credentials out of shared synchronization by default.
5. Add offline, crash-recovery, conflict, revocation, project-isolation and multi-device integration tests.
6. Update README only after the feature is implemented and qualified.

### AUD-010 — Several roadmap capabilities are planning-only, not runtime capabilities

**Evidence:** PR #31 (NVIDIA CUDA auto-compute), PRs #12–#20 (HPC milestones), and PRs #22–#29 (Mutation Mode milestones) are draft implementation-request/specification PRs. They do not by themselves prove the corresponding runtime features are implemented.

**User impact:** Users may assume automatic CUDA routing, OpenPBS cluster orchestration, MCP-controlled operations, project lifecycle, policy modes, account integrations or SSH identity are already available.

**Required fix:**
1. Keep all proposal-only features clearly labelled as planned/not implemented in README and CLI help.
2. Do not expose CLI flags or configuration keys for unimplemented functionality.
3. Merge and implement milestones in dependency order, with tests and runtime evidence.
4. Require an acceptance matrix for NVIDIA CUDA inside rootless Podman, OpenPBS CPU allocation, remote identity, policy enforcement and MCP operations before claiming support.

### AUD-011 — README has stale platform and workspace information

**Evidence:**
- README lines around 46 and the platform compatibility table still list openSUSE. The user previously requested its removal.
- README says “19-crate Rust workspace”; `core/rust/Cargo.toml` currently declares 21 workspace members.

**User impact:** Users can select an unsupported or intentionally excluded distribution and receive inaccurate expectations. Contributors may misunderstand workspace size and build/test scope.

**Required fix:**
1. Remove openSUSE from all README compatibility lists and badges/text; do not claim support for it elsewhere unless re-approved.
2. Derive crate count from `core/rust/Cargo.toml` in documentation checks instead of hardcoding.
3. Add a docs consistency test for workspace crate count and supported distribution list.

## 5. Existing controls confirmed in current source

These are important positive findings and should not be reintroduced as open defects based solely on older audit reports.

| Area | Current source evidence |
|---|---|
| Unix IPC peer authentication | `ipc-server/src/lib.rs` calls `stream.peer_cred()` and checks peer UID against daemon UID/root. |
| IPC resource bounds | 2 MiB line limit, 64 active connection limit and 15-second idle read timeout constants are present. |
| IPC error redaction | `IpcResponse::failure` calls `security_manager::redact_secrets`. |
| Backup integrity | `validate_backup_archive` requires expected SHA-256; rejects unlisted and duplicate entries; enforces 64 MiB per-entry and 256 MiB total decompressed limits. |
| Container isolation | Podman plans apply memory, CPU and PID limits; default to `--network=none`; normal execution drops capabilities and enables `no-new-privileges`. |
| Process supervision | Container subprocesses use argument arrays and isolated Unix process groups; cancellation/timeout supervision is implemented and covered by tests. |
| Release installer integrity | Windows standalone installer verifies the downloaded `install.sh.sig` using the trusted release certificate before invoking WSL. Linux installer requires a trusted certificate unless explicit unsigned development mode is requested. |
| Credentials | Python credential code uses encrypted fallback and restrictive atomic file creation; Linux Secret Service support is present in Rust keystore code. |
| Upstream HTTP | Redirects are disabled and request timeouts are bounded. This does not resolve the exact-host credential leak or DNS resolution gap above. |

## 6. CI evidence and audit limitations

### Latest main CI

The latest observed GitHub Actions run for audited commit `e9dd0fec178eff6b496ccacd6f8be7aa8f337eaf9f100f308fb7eb4aec61d1ac` was **Cuprum Production CI run #245**, completed successfully on 2026-12-21.

Observed successful jobs included:
- Rust formatting, Clippy and security audit.
- Rootless Podman transaction and representative tool runtime smoke.
- Windows WSL2 bootstrapper and PowerShell AST checks.
- Native Linux amd64 and arm64 platform gates.
- Debian, Ubuntu, Fedora, Rocky, Alpine and Arch matrix checks.
- Extended xbps and emerge package-manager probes.
- P1.1 RTL workload simulation, lint, synthesis and formal checks.

Run: https://github.com/callmetechnophile/cuprum/actions/runs/50853067249

A green CI run does not disprove source-level policy defects and does not establish live OAuth/Colab account behaviour, every GPU driver/runtime combination, all hardware passthrough combinations, or the proposed SurrealDB cloud-sync architecture.

### Not assessed / unavailable

- GitHub branch protection/rulesets: API access was denied; status is unknown.
- GitHub account-level secret scanning, push protection, CodeQL and Dependabot settings: not observable from repository files.
- Live Google Drive/Colab OAuth using a real user account: not performed.
- External penetration test, fuzzing campaign, DNS rebinding lab, malicious registry test, and hostile multi-user host test: not performed.
- Native hardware qualification for every NVIDIA/AMD/Intel/USB/FPGA/SDR device: not performed.
- SurrealDB local/cloud integration: not implemented, so no runtime audit possible.

### Historical audit reconciliation

The repository contains audit reports from earlier commits and remediation branches. Some historical findings are now fixed in current source (for example IPC peer credential checks, mandatory backup digest validation, duplicate/unlisted archive rejection, installer script signature verification and rootless process supervision). Do not treat every older finding as an active current-main defect. Re-run each historical reproduction against the exact audited commit before reopening it.

## 7. Recommended remediation order

| Order | Workstream | Findings | Completion gate |
|---:|---|---|---|
| 1 | Credential-bearing upstream URL validation | AUD-001, AUD-002 | Exact-origin tests, DNS resolver tests and no-token-leak tests pass. |
| 2 | Container network authorization | AUD-003 | Typed policy + explicit grant + audit trail + deny-by-default tests. |
| 3 | Hardware and privileged execution policy | AUD-004, AUD-005 | Exact device validation and separate privilege-class approvals. |
| 4 | CI/CD supply-chain permissions | AUD-006, AUD-007 | SHA-pinned actions and job-scoped permissions. |
| 5 | Security automation | AUD-008 | Dependabot, CodeQL/dependency review and documented secret-scanning settings. |
| 6 | Product architecture and feature truthfulness | AUD-009, AUD-010 | SurrealDB implementation plan and accurate feature-status documentation. |
| 7 | Documentation consistency | AUD-011 | README platform list and workspace count agree with source. |

## 8. Definition of done

- Each P1/P2 finding has a linked implementation PR and an owner.
- Security tests reproduce the vulnerable condition before the fix and prove rejection after the fix.
- Credential-bearing network requests are restricted to exact trusted origins.
- DNS resolution cannot bypass destination policy.
- Network, device and privileged-container access require typed, auditable authorization.
- Release actions are pinned to immutable commits and permissions are scoped per job.
- Security automation is configured and visible in CI.
- README distinguishes implemented, qualified, planned and blocked capabilities.
- Full CI passes on the remediation PR.
- Any runtime claims are backed by actual runtime evidence, not source inspection alone.

**Audit conclusion:** Cuprum has a solid base of hardening and a passing main CI pipeline, but the GitHub token origin-check defect is a release-blocking security issue. Fix AUD-001 first; do not treat the green CI run as a substitute for the required regression test.
