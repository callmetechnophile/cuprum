# Source Verification Policy

Initial upstream URLs collected for the 137-tool engineering inventory are treated as unverified candidates until checked against official upstream channels.

## Verification States

Every catalog record and report classifies source trustworthiness explicitly:

- `verified`: Official project identity, upstream release source, license, container build (`debian:trixie-slim`, `alpine:3.21`, `openroad/orfs`, `espressif/idf`, `zephyrproject-rtos/ci`, `mermaid-cli`), and non-pip/non-npm runtime verification commands confirmed (`30` of `32` previously unverified tools plus `ovito-basic` live-tested in rootless Podman alongside APT / `conda-forge` / Alpine static builds).
- `partially_verified`: Official website or repository URL recorded; blocked on target Linux container/toolchain or PyPI-only without pip (`openvaf` LLVM <= 16 `PassManagerBuilder.h` blocker, `pcb_tools` NumPy 2.x/PyPI blocker, and unvalidated upstream tools).
- `requires_validation`: Official source or distribution channel ambiguous, PyPI-only without APT/Conda alternatives, or host-proprietary (`saleae_logic`, `devsim`, `cace`, `kikit`, `gerbonara`, `openhtf`, `litert`, `apache_tvm`).
- `unsupported`: Tool cannot run natively or containerized on the target Linux/architecture platform.
- `deprecated`: Upstream project archived or superseded; excluded from automated updates.

## Non-Fabrication & Zero-Pip Guarantee

Cuprum never fabricates repository URLs, package names, or release numbers, and strictly prohibits PyPI `pip` / Node `npm` installation recipes in container tooling or registry procedures:
- Unknown metadata fields remain `null` in JSON schemas and reports (`registry/reports/source-verification.json`, `registry/reports/compatibility-report.json`).
- Proprietary tools (`Saleae Logic 2` at `https://www.saleae.com/downloads`) remain explicitly marked `is_proprietary: true` with `redistribution_allowed: false` and are never bundled into container images.
- `OVITO` defaults to MIT-licensed `ovito-basic` from `https://conda.ovito.org` (`ovito-pro` requires explicit user confirmation of an active commercial license).
- Externally managed host applications (`ANSYS`, `COMSOL`, and Remote-WSL `vscode_server`) remain excluded from the installable/updatable catalog.
