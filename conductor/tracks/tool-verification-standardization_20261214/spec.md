# Specification: Cuprum Tool Verification, Installation Standardization & Batch Upgrades

## 1. Objective & Architecture Preserved

Audit, verify, standardize, and test Cuprum's inbuilt engineering tool library on the existing `main` architecture:
- Rust (`cuprum-core`, `tool-library`, `version-discovery-engine`, `container-manager`, `resolver-engine`, `registry-engine`, `ipc-server`, `cuprum-cli`) remains the sole control plane for tool management, version discovery, SQLite state, dependency ordering, and Buildah/Podman operations.
- Execution environment: Debian 13 (Trixie) with rootless Podman `5.4.2` and Buildah `1.39.3`.
- **Prohibited**: Zero `pip install`, `pip3 install`, `python -m pip install`, `pip install -e`, `npm install`, `npm ci`, or `npx` as installation mechanisms anywhere in tool installation recipes, registry metadata, Containerfiles, or documentation.

## 2. Verification of the 32 Partially Verified Tools

Every one of the 32 tools (`elmer_fem`, `moose`, `magic_vlsi`, `netgen`, `openvaf`, `sky130_pdk`, `gf180mcu_pdk`, `asap7_pdk`, `openroad_flow_scripts`, `surelog`, `verible`, `symbiyosys`, `opensta`, `openroad`, `prjxray`, `flatcam`, `openems`, `qucs_s`, `librepcb`, `pcb_tools`, `probe_rs`, `esp_idf`, `zephyr_rtos`, `freertos`, `renode`, `rust_cargo`, `llama_cpp`, `opentofu`, `k3s`, `grafana`, `typst`, `mermaid_cli`) must be investigated and tested using official upstream sources and Debian 13 compatibility:
- Use official Debian 13 APT packages ONLY where exact non-stale tool matches exist (`librepcb` / `netgen-lvs` / `rustc`+`cargo`), or official upstream `.deb` / binary archives / AppImage / Conda channels (`micromamba` with `conda.ovito.org`, `conda.software.inl.gov/public`, `litex-hub`, `conda-forge`) / CMake/Autotools source builds / `cargo` / official container images (`ghcr.io/mermaid-js/mermaid-cli/mermaid-cli`).
- If an upstream tool genuinely requires `pip` or `npm` with no complete non-pip/non-npm distribution (e.g., `pcb_tools`, or Python-venv tools if system Debian packages are insufficient), retain an honest `PARTIALLY VERIFIED` / `requires_validation` status and record the exact upstream blocker rather than fabricating a workaround.
- Only mark a tool `VERIFIED` after testing its real documented installation route, dependencies, installed version detection, and functional verification inside Debian 13 / Buildah / Podman.

## 3. Remediation of Three Special Entries

1. **`ovito`**:
   - Replace `pip install ovito` with official OVITO distribution (`https://conda.ovito.org` packages `ovito-basic` MIT and `ovito-pro` commercial, plus optional Python module `ovito` via Conda without `pip`).
   - Add mandatory edition selector (`OVITO Basic` default free vs `OVITO Pro` licensed): ask explicit license question when `Pro` is selected; if absent, block `Pro` install, link `https://www.ovito.org/sales/` and `https://www.ovito.org/faqs/`, and allow fallback to `Basic`.
   - Preserve installed edition and license activation across batch upgrades; never store license secrets in plaintext logs/manifests.
2. **`saleae_logic`**:
   - Retain one canonical free-of-charge proprietary software entry (`Saleae Logic 2`), sourcing from `https://www.saleae.com/downloads` (Linux AppImage + `99-SaleaeLogic.rules` udev rule; Windows official installer).
   - Explicitly record `is_proprietary: true`, `redistribution_allowed: false` (free of charge ≠ open source), host GUI + USB hardware analyzer requirement, and never bundle binaries into Cuprum OCI images or falsely claim live USB hardware verification.
3. **`vscode_server`**:
   - Remove `vscode_server` as an independently installable/updatable tool across `registry/`, `dependencies/`, `workloads/`, `resolver-engine`, and tests (updating canonical tool count cleanly `138 -> 137` with zero dangling references).
   - Keep VS Code Desktop + Remote - WSL integration guidance intact in documentation (`https://code.visualstudio.com/docs/remote/wsl`), and never map `code-server` to Microsoft VS Code Server.

## 4. Two Synchronized Installation Tables & Consistency Validator

- `docs/tool-library/installation-procedures.md` (18 required columns per tool)
- `docs/tool-library/installation-commands.md` (9 required columns per tool)
- Automated deterministic consistency validation inside `registry/validation/` & pytest verifying zero `pip`/`npm` installs, valid tool IDs, non-placeholder URLs, and 1:1 registry synchronization.

## 5. Unified Batch Upgrade Operation (`cuprum update all` / `cuprum update all --yes`)

Fix all existing gaps in `tool-library` + `cuprum-core` + `ipc-server` + `cuprum-cli`:
- Topological dependency ordering, exclusion of `deferred_until`, proprietary (`saleae_logic` vendor route), unverified, incompatible, and uninstalled tools.
- Preserve OVITO edition/license across upgrades; skip tools matching verified digest; require non-empty `verification_command` and actual verified execution; pass target version cleanly; snapshot & restore OCI `:latest` tag / preserve SQLite `tool_installations` (`failed_preserved_prior`) on failure without halting remaining eligible tools.
- Single user confirmation plan (`cuprum update all`) + single authorized batch run (`cuprum update all --yes`) + `tool_update_history`, `container_images`, and `activity_events` recording.
