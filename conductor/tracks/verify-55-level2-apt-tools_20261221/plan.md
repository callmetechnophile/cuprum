# Plan: Verify 55 Level-2 APT Tools in Ephemeral Podman Containers & Clean Uninstall

- [x] **1. Build & Probe in Isolated Debian 13 Rootless Containers (No Host Installs)**
  - Run category-grouped ephemeral `buildah` / `podman` Debian 13 (`debian:trixie-slim`) verification containers covering all `55` Level-2 tools (`documentation_data`, `embedded_firmware`, `fpga_rtl`, `ic_design`, `infrastructure_devops`, `instrumentation`, `pcb_cad`, `programming_build`, `rf_dsp`, `semiconductor_tcad`).
  - Inside each container (`--cap-drop=ALL --security-opt=no-new-privileges --network=none`), record:
    - Measured `dpkg-query -W -f='${Package}=${Version}'` for every `apt_package`.
    - Real exit code and output of `execution.verification_command`.
  - Inspect any edge cases honestly (GUI tools without X11 like `gtkwave`, `klayout`, `xschem`, `pulseview`, `gqrx`; `llvm_mlir` binary name `mlir-opt-19` vs `mlir-opt`; `udev_tools` inside container; etc.) and fix real metadata/command mismatches or record real partial/headless limits transparently.

- [x] **2. Uninstall All Verification Images, Containers & Temp Caches Immediately After Probing**
  - Run `buildah rm -a`, `podman rmi -af`, `podman system prune -af`.
  - Verify `podman system df` shows `0` images and `0` containers, and verify none of the `55` APT packages are installed on the host (`dpkg-query`).

- [x] **3. Update Catalog Generator, Docs, Reports & README (Only From Observed Results)**
  - Update `registry/validation/build_registry_data.py` with exact measured Debian 13 `latest_stable` versions, corrected `verify_cmd` entries (if any binary names differed), and `verif_status="verified"` / `verif_notes` strictly for tools that passed live container verification.
  - Regenerate canonical catalog/docs/reports via `build_registry_data.py`, `export_tool_catalog.py`, `generate_installation_docs.py`, and `generate_verification_report.py`.
  - Update `reports/p1/tool-verification-matrix.md`, `reports/p1/p1-complete-qualification-report.md`, `README.md`, and `conductor/tracks.md` with exact observed counts and results.

- [x] **4. Full Post-Edit Test & Security Verification**
  - Run `validate_registry.py`, `pytest -ra tests interfaces/python/tests`, `cargo fmt --check`, `cargo clippy -- -D warnings`, and `cargo test --workspace`.
  - Run secret/PII grep across repo diffs and report exact final verification counts and observed uninstall state.
