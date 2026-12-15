# Cuprum P0 Remediation — Current External & Infrastructure Boundaries

**Status basis:** `main` at `d0544119fed56c1d4092bfd960f7a5169c30cfd8d3babcb70d72a3d7585ffb5d`.

This report supersedes the earlier follow-up-branch status. The README, live rootless Podman/Buildah verification, representative tool runtime smoke tests, package-manager probes, and report corrections were merged to `main` in PR [#1](https://github.com/callmetechnophile/cuprum/pull/1). The post-merge GitHub Actions run [49548386131](https://github.com/callmetechnophile/cuprum/actions/runs/49548386131) completed successfully with **15/15 jobs green**.

## Remaining validation boundaries

1. **Native Linux kernel coverage**
   - The seven-distribution matrix validates distro userspace, package-manager presence/metadata, installer behavior, daemon startup, and CLI diagnostics inside containers.
   - Those containers share the GitHub-hosted runner kernel. They do not establish native boot/kernel behavior for Fedora, Rocky/RHEL, Arch, openSUSE, or Alpine.
   - Dedicated native runners or physical systems are still required for those kernel-specific claims.

2. **Hardware and architecture coverage**
   - The current CI run includes native `amd64` and `arm64` platform-gate jobs.
   - It does not establish that every catalog tool supports both architectures, nor does it validate all GPU, USB, FPGA, RF, or other device passthrough combinations.
   - Per-tool architecture claims remain bounded by the registry's evidence tier.

3. **Full tool catalog runtime coverage**
   - The remediation evidence reports four representative tool images with runtime smoke tests: `typst`, `verible`, `symbiyosys`, and `opentofu`.
   - It does not claim a successful build and runtime test for all 137 catalog entries. Heavy source-build tools remain unverified until their own build and functional probe evidence is recorded.

4. **External Google services**
   - Live Google Drive and Colab end-to-end tests require user-interactive credentials and a user-owned test account/folder/runtime.
   - Tests that run without those credentials are deterministic adapter/mocked tests, not proof of live OAuth, Drive synchronization, or Colab execution.

5. **Release qualification**
   - A green CI run validates the jobs and commands present in that workflow at that commit. It is not a production certification, independent security audit, or guarantee for every workstation configuration.
   - Signed release publication, clean installation/upgrade/uninstall on every supported host, and independent security review remain separate release gates.

## Verified CI gates on main

The merged main-branch run [49548386131](https://github.com/callmetechnophile/cuprum/actions/runs/49548386131) passed all 15 jobs. The run includes:

- Rootless Podman prerequisite verification.
- Live Buildah staged-image failure injection, rollback, lock, and backup-preservation test: **1 passed**.
- Build and runtime smoke of four images: Typst, Verible, SymbiYosys, and OpenTofu. All ran with container networking disabled.
- Native `amd64` and `arm64` platform-gate jobs.
- Container-userspace/installer checks for Debian, Ubuntu, Fedora, Rocky Linux, Arch, openSUSE, and Alpine.
- Extended XBPS and Gentoo/Portage operational probes.
- Windows bootstrapper tests, Rust formatting, Clippy, and security audit.

The four representative image smoke tests are not full functional qualification of those engineering tools, and they do not constitute runtime coverage of the entire 137-tool catalog.

