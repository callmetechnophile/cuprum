# Spec: Live Container Verification & Post-Test Uninstall of 55 Level-2 APT Tools

## Objective
Verify all `55` Level-2 (`partially_verified`, Debian 13 APT) tools in `registry/data/electronics-tools.json` inside isolated rootless Debian 13 (`docker.io/library/debian:trixie-slim`) Buildah/Podman containers, record exact measured Debian 13 package versions and runtime verification outputs, update registry/docs/reports/README only for tools that pass real execution checks, and uninstall all temporary verification images, containers, and APT caches from the workstation immediately afterward.

## Scope (`55` Level-2 Tools Across `10` Categories)
- `documentation_data` (`6`): `graphviz`, `libreoffice_headless`, `pandoc`, `postgresql_client`, `sqlite`, `texlive`
- `embedded_firmware` (`7`): `avrdude`, `dfu_util`, `gdb`, `openocd`, `qemu`, `riscv_gnu_toolchain`, `simavr`
- `fpga_rtl` (`5`): `abc`, `ghdl`, `icestorm`, `nextpnr`, `prjtrellis`
- `ic_design` (`3`): `gtkwave`, `klayout`, `xschem`
- `infrastructure_devops` (`7`): `buildah`, `neovim`, `openssh`, `podman`, `prometheus`, `skopeo`, `tmux`
- `instrumentation` (`6`): `iperf3`, `pulseview`, `sigrok`, `udev_tools`, `usbutils`, `wireshark`
- `pcb_cad` (`2`): `freecad`, `kicad`
- `programming_build` (`10`): `gfortran`, `gnu_binutils`, `go`, `java_jdk`, `llvm_mlir`, `make`, `meson`, `nasm`, `nodejs`, `riscv_assembler`
- `rf_dsp` (`5`): `gnuradio`, `gqrx`, `gr_osmosdr`, `liquid_dsp`, `soapysdr`
- `semiconductor_tcad` (`4`): `lammps`, `petsc`, `quantum_espresso`, `sundials`

## Constraints & Integrity Rules
1. **Isolated OCI Execution Only:** Install nothing permanently onto the Debian/Windows host; build ephemeral rootless Debian 13 verification containers (`--cap-drop=ALL --security-opt=no-new-privileges --network=none` at runtime; `apt-get` downloads cached via `D:\Packages\apt-cache` if needed, or clean `apt-get` inside containers).
2. **Real Execution Evidence (No Fabrication):** Execute each tool's actual `verification_command` (plus `dpkg-query` exact Debian 13 package version). If any tool fails headless (e.g., GUI-dependent Qt/GTK startup or binary name mismatch such as `mlir-opt` vs `mlir-opt-19` or missing upstream repository URL), diagnose honestly and either fix an actual catalog/command bug or leave the tool honestly non-`verified` / noted with exact runtime output.
3. **Complete Uninstall After Verification:** Remove all ephemeral verification containers (`buildah rm`), Podman images (`podman rmi`), and any temporary verification cache/artifacts on this device, leaving `podman system df` clean (`0` images/containers) and host packages untouched.
4. **Full Verification After Edits:** Run `build_registry_data.py`, `export_tool_catalog.py`, `generate_installation_docs.py`, `generate_verification_report.py`, `validate_registry.py`, `pytest`, and Rust `cargo fmt` / `clippy` / `test`, with zero personal emails/secrets in any file.
