# Cuprum P0 Remediation — Current External & Infrastructure Boundaries

**Status basis:** `main` at `2feb53f95c4b4ea86ed2f15354a4101f0eb57602efdbb9becb2c80455c4c94b2` and the follow-up validation branch `fix/p0-g-j-live-gates-and-pitch-readme`.

This report supersedes the historical statement that the remediation branch had not been pushed. The P0-A through P0-J remediation was merged to `main`; the main-branch GitHub Actions run [49537833176](https://github.com/callmetechnophile/cuprum/actions/runs/49537833176) completed successfully with **12/12 jobs green**.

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

## Follow-up validation gate

A follow-up branch adds an explicit CI job that executes the ignored live rootless Podman/Buildah transaction-and-rollback test and builds/runs four representative tool images with networking disabled and reduced container privileges. Its status must be taken from the branch's own GitHub Actions run, not inferred from the successful main-branch run above.

- Follow-up branch: [`fix/p0-g-j-live-gates-and-pitch-readme`](https://github.com/callmetechnophile/cuprum/tree/fix/p0-g-j-live-gates-and-pitch-readme)
- Follow-up CI: [latest branch runs](https://github.com/callmetechnophile/cuprum/actions?query=branch%3Afix%2Fp0-g-j-live-gates-and-pitch-readme)

