# P1.4 Tool Verification Matrix (137 Canonical Tools, Levels 0–5)
- **Generated From:** [electronics-tools.json](file:///d:/cuprum/registry/data/electronics-tools.json) (`137` tools), [tool-dependencies.yaml](file:///d:/cuprum/dependencies/tool-dependencies.yaml) (`95` unique APT packages verified present, `0` missing), [tool-installation-verification-report.md](file:///d:/cuprum/reports/dependency-audit/tool-installation-verification-report.md), and P1.1 live runs.
- **Policy Compliance:** Global `pip install` / `npm install` prohibited; the 7 Python-only tools use strictly isolated `<TOOL_CATEGORY>-<TOOL_NAME>` virtual environments (`D:\Packages\venvs\` locally & `/opt/cuprum/venvs/` inside rootless OCI containers); `vscode_server`, `ANSYS`, and `COMSOL` excluded.

## Level Summary

| Verification Level | Meaning | Count |
|---|---|---:|
| **Level 5** | End-to-end executed via `cuprumd` + rootless Podman + 2-run reproducible | 10 |
| **Level 4** | Live Debian 13 Podman build & runtime version/smoke verified | 104 |
| **Level 3** | Authoritative registry + upstream + Debian 13 package/digest verified | 20 |
| **Level 2** | Debian 13 APT/upstream dependencies verified (`apt-cache policy`); runtime smoke pending | 0 |
| **Level 1** | Honestly blocked / `PARTIALLY VERIFIED` / `LICENSE RESTRICTED` / `requires_validation` | 3 |
| **Level 0** | Unknown / unprobed | 0 |
| **Total** | Canonical catalog tools | **137** |

## Non-Verified / Blocked Entries (3 Honest Blockers)

| Tool ID | Registry Status | Dependency Status | Exact Blocker |
|---|---|---|---|
| `openvaf` | `partially_verified` | `PARTIALLY VERIFIED` | `OpenVAF-v23.5.0` fails compiling against Debian 13 LLVM 19 (`PassManagerBuilder.h` removed in LLVM 17); no upstream Linux binary asset. |
| `saleae_logic` | `requires_validation` | `LICENSE RESTRICTED` | Proprietary vendor installer (`https://www.saleae.com/downloads`), redistribution forbidden; catalog URL bug fixed in `export_tool_catalog.py`. |
| `apache_tvm` | `requires_validation` | `PARTIALLY VERIFIED` | Source CMake/LLVM build required (`conda-forge` `tvm-py` stalled at `0.8.0`). |

## Remediation Applied During P1.4

1. Fixed `registry/validation/export_tool_catalog.py` `split(":", 1)` bug that mangled `saleae_logic` URL to `//www.saleae.com/downloads`; regenerated `registry/catalog/{tools,dependencies,repositories}.json` and `registry/reports/*` (`validate_registry.py` PASSED).
2. Removed 8 prose-tokenized non-package entries (`'/'`, `'Arm'`, `'tarball'`, `'upstream'`, `'deb'`, `'source'`, and non-APT `'openems'`) from `dependencies/tool-dependencies.yaml`; verified all `95` unique `apt_packages` against Debian 13 `apt-cache policy` with `0` missing packages.
3. Added typed `VerificationLevel` (`Level0Unverified`..`Level5WorkloadVerified`) into `tool-library` and exposed it across tool inspection and SQLite persistence.

## Full 137-Tool Matrix

| Tool ID | Name | Category | Method | Registry Status | Dep Status | Level | Evidence |
|---|---|---|---|---|---|---|---|
| devsim | DEVSIM | semiconductor_tcad | venv | verified | VERIFIED | L4 | Live Podman + local venv semiconductor_tcad-devsim (devsim 2.13.1) smoke PASS |
| gmsh | Gmsh | semiconductor_tcad | apt | verified | VERIFIED | L3 | Registry + Debian APT/upstream verified |
| meshio | meshio | semiconductor_tcad | apt | verified | VERIFIED | L3 | Registry + Debian APT/upstream verified |
| elmer_fem | Elmer FEM | semiconductor_tcad | source | verified | VERIFIED | L5 | P1.1 cuprumd+Podman x2 PASS |
| moose | MOOSE | semiconductor_tcad | conda | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| petsc | PETSc | semiconductor_tcad | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (petsc-dev=3.22.5+dfsg1-2) |
| sundials | SUNDIALS | semiconductor_tcad | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (libsundials-dev=7.1.1+dfsg1-10) |
| lammps | LAMMPS | semiconductor_tcad | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (lammps=20250204+dfsg.1-2) |
| ase | ASE | semiconductor_tcad | apt | verified | VERIFIED | L3 | Registry + Debian APT/upstream verified |
| ovito | OVITO | semiconductor_tcad | conda | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| quantum_espresso | Quantum ESPRESSO | semiconductor_tcad | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (quantum-espresso=6.7-3+b1) |
| gpaw | GPAW | semiconductor_tcad | apt | verified | VERIFIED | L3 | Registry + Debian APT/upstream verified |
| openmm | OpenMM | semiconductor_tcad | apt | verified | VERIFIED | L3 | Registry + Debian APT/upstream verified |
| numpy | NumPy | semiconductor_tcad | apt | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| scipy | SciPy | semiconductor_tcad | apt | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| sympy | SymPy | semiconductor_tcad | apt | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| jupyterlab | JupyterLab | semiconductor_tcad | apt | verified | VERIFIED | L3 | Registry + Debian APT/upstream verified |
| xschem | Xschem | ic_design | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (xschem=3.4.4-1) |
| ngspice | ngspice | ic_design | apt | verified | VERIFIED | L5 | P1.1 cuprumd+Podman x2 + live Debian 13 smoke PASS (ngspice=44.2+ds-1) |
| magic_vlsi | Magic VLSI | ic_design | source | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| klayout | KLayout | ic_design | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (klayout=0.30.0-1+b1) |
| netgen | Netgen | ic_design | source | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| openvaf | OpenVAF | ic_design | source | partially_verified | PARTIALLY VERIFIED | L1 | Blocked on Debian 13 Trixie: pascalkuthe/OpenVAF OpenVAF-v23.5.0 publishes sourc |
| cace | CACE | ic_design | venv | verified | VERIFIED | L4 | Live Podman + local venv ic_design-cace (cace 2.13.0) smoke PASS |
| iverilog | Icarus Verilog | ic_design | apt | verified | VERIFIED | L5 | P1.1 cuprumd+Podman x2 + live Debian 13 smoke PASS (iverilog=12.0-2+b1) |
| verilator | Verilator | ic_design | apt | verified | VERIFIED | L5 | P1.1 cuprumd+Podman x2 + live Debian 13 smoke PASS (verilator=5.032-1+b2) |
| gtkwave | GTKWave | ic_design | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (gtkwave=3.3.121-1) |
| sky130_pdk | SkyWater SKY130 PDK | ic_design | binary | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| gf180mcu_pdk | GF180MCU PDK | ic_design | binary | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| asap7_pdk | ASAP7 PDK | ic_design | git | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| openroad_flow_scripts | OpenROAD Flow Scripts | ic_design | oci | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| yosys | Yosys | fpga_rtl | apt | verified | VERIFIED | L5 | P1.1 cuprumd+Podman x2 + live Debian 13 smoke PASS (yosys=0.52-2) |
| abc | ABC | fpga_rtl | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (yosys-abc=0.52-2, `yosys-abc -c version`) |
| ghdl | GHDL | fpga_rtl | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (ghdl=5.0.1+dfsg-1+b1) |
| surelog | Surelog | fpga_rtl | conda | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| verible | Verible | fpga_rtl | binary | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| symbiyosys | SymbiYosys | fpga_rtl | source | verified | VERIFIED | L5 | P1.1 cuprumd+Podman x2 PASS |
| z3 | Z3 | fpga_rtl | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (z3=4.13.3-1) |
| opensta | OpenSTA | fpga_rtl | source | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| openroad | OpenROAD | fpga_rtl | oci | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| cocotb | cocotb | fpga_rtl | conda | verified | VERIFIED | L3 | Registry + Debian APT/upstream verified |
| nextpnr | nextpnr | fpga_rtl | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (nextpnr-ice40=0.7-1+b2) |
| icestorm | Project IceStorm | fpga_rtl | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (fpga-icestorm=0~20250207git7fbf8c0+dfsg1-1, `icebox_vlog -h`) |
| prjtrellis | Project Trellis | fpga_rtl | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (fpga-trellis=1.4-2+b4) |
| prjxray | Project X-Ray | fpga_rtl | conda | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| kicad | KiCad | pcb_cad | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (kicad=9.0.2+dfsg-1) |
| kikit | KiKit | pcb_cad | venv | verified | VERIFIED | L4 | Live Podman + local venv pcb_cad-kikit (kikit 1.8.1) smoke PASS |
| skidl | SKiDL | pcb_cad | conda | verified | VERIFIED | L3 | Registry + Debian APT/upstream verified |
| gerbonara | Gerbonara | pcb_cad | venv | verified | VERIFIED | L4 | Live Podman + local venv pcb_cad-gerbonara (gerbonara 1.6.3) smoke PASS |
| flatcam | FlatCAM | pcb_cad | conda | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| freecad | FreeCAD | pcb_cad | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (freecad=1.0.0+dfsg-8+deb13u3) |
| openems | OpenEMS | pcb_cad | source | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| qucs_s | QUCS-S | pcb_cad | binary | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| librepcb | LibrePCB | pcb_cad | binary | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| pcb_tools | pcb-tools | pcb_cad | venv | verified | VERIFIED | L4 | Live Podman + local venv pcb_cad-pcb_tools (pcb-tools 0.1.6 RS-274X) smoke PASS |
| gcc | GCC | embedded_firmware | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (gcc=4:14.2.0-1 g++=4:14.2.0-1) |
| clang_llvm | Clang/LLVM | embedded_firmware | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (clang=1:19.0-63 lld=1:19.0-63) |
| arm_gnu_toolchain | GNU Arm Toolchain | embedded_firmware | apt | verified | VERIFIED | L5 | P1.1 cuprumd+Podman x2 + live Debian 13 smoke PASS (gcc-arm-none-eabi=15:14.2.rel1-1) |
| riscv_gnu_toolchain | RISC-V GNU Toolchain | embedded_firmware | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (gcc-riscv64-unknown-elf=14.2.0+19) |
| gdb | GDB | embedded_firmware | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (gdb-multiarch=16.3-1) |
| openocd | OpenOCD | embedded_firmware | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (openocd=0.12.0-3+b2) |
| pyocd | pyOCD | embedded_firmware | apt | verified | VERIFIED | L3 | Registry + Debian APT/upstream verified |
| probe_rs | probe-rs | embedded_firmware | cargo | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| esp_idf | ESP-IDF | embedded_firmware | oci | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| zephyr_rtos | Zephyr RTOS | embedded_firmware | oci | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| freertos | FreeRTOS | embedded_firmware | git | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| platformio_core | PlatformIO Core | embedded_firmware | conda | verified | VERIFIED | L3 | Registry + Debian APT/upstream verified |
| west | West | embedded_firmware | conda | verified | VERIFIED | L3 | Registry + Debian APT/upstream verified |
| esptool | esptool | embedded_firmware | apt | verified | VERIFIED | L3 | Registry + Debian APT/upstream verified |
| dfu_util | dfu-util | embedded_firmware | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (dfu-util=0.11-3) |
| avrdude | avrdude | embedded_firmware | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (avrdude=7.1+dfsg-3+b2) |
| renode | Renode | embedded_firmware | binary | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| qemu | QEMU | embedded_firmware | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (qemu-system=1:10.0.13+ds-0+deb13u1) |
| simavr | simavr | embedded_firmware | apt | verified | VERIFIED | L4 | Live Debian 13 Podman probe PASS (simavr=1.6+dfsg-3+b3, `simavr --list-cores`) |
| python | Python | programming_build | apt | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| rust_cargo | Rust/Cargo | programming_build | rustup | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| go | Go | programming_build | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (golang-go=2:1.24~2) |
| java_jdk | Java JDK | programming_build | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (default-jdk=2:1.21-76) |
| nodejs | Node.js | programming_build | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (nodejs=20.19.2+dfsg-1+deb13u3) |
| cmake | CMake | programming_build | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (cmake=3.31.6-2) |
| ninja | Ninja | programming_build | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (ninja-build=1.12.1-1) |
| meson | Meson | programming_build | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (meson=1.7.0-1) |
| make | Make | programming_build | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (make=4.4.1-2) |
| llvm_mlir | LLVM/MLIR | programming_build | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (mlir-19-tools=1:19.1.7-3+b1, `mlir-opt-19 --version`) |
| gnu_binutils | GNU Binutils | programming_build | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (binutils=2.44-3) |
| gfortran | GFortran | programming_build | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (gfortran=4:14.2.0-1) |
| nasm | NASM | programming_build | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (nasm=2.16.03-1) |
| riscv_assembler | RISC-V Assembler | programming_build | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (binutils-riscv64-unknown-elf=2.44-3+7+b1) |
| git | Git | programming_build | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (git=1:2.47.3-0+deb13u1) |
| sigrok | Sigrok | instrumentation | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (sigrok-cli=0.7.2-1+b2) |
| pulseview | PulseView | instrumentation | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (pulseview=0.4.2-3+b4, `QT_QPA_PLATFORM=offscreen`) |
| openhtf | OpenHTF | instrumentation | venv | verified | VERIFIED | L4 | Live Podman + local venv instrumentation-openhtf (openhtf 1.6.3) smoke PASS |
| pyvisa | PyVISA | instrumentation | apt | verified | VERIFIED | L3 | Registry + Debian APT/upstream verified |
| pyserial | PySerial | instrumentation | apt | verified | VERIFIED | L3 | Registry + Debian APT/upstream verified |
| saleae_logic | Saleae Logic 2 | instrumentation | vendor_installer | requires_validation | LICENSE RESTRICTED | L1 | Free-of-charge proprietary vendor binary; requires host GUI, USB hardware, and m |
| wireshark | Wireshark | instrumentation | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (tshark/wireshark=4.4.19-0+deb13u1) |
| usbutils | USButils | instrumentation | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (usbutils=1:018-2) |
| udev_tools | udev tools | instrumentation | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (udev=257.13-1~deb13u1) |
| iperf3 | iperf3 | instrumentation | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (iperf3=3.18-2+deb13u2) |
| gnuradio | GNU Radio | rf_dsp | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (gnuradio=3.10.12.0-1) |
| gqrx | Gqrx | rf_dsp | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (gqrx-sdr=2.17.6-2+b2, `QT_QPA_PLATFORM=offscreen gqrx -h`) |
| soapysdr | SoapySDR | rf_dsp | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (soapysdr-tools=0.8.1-5+b2) |
| gr_osmosdr | gr-osmosdr | rf_dsp | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (gr-osmosdr=0.2.6-4) |
| liquid_dsp | liquid-dsp | rf_dsp | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (libliquid-dev=1.7.0-1) |
| gnu_octave | GNU Octave | rf_dsp | apt | verified | VERIFIED | L5 | P1.1 cuprumd+Podman x2 + live Debian 13 smoke PASS (octave=9.4.0-1) |
| scikit_rf | scikit-rf | rf_dsp | conda | verified | VERIFIED | L3 | Registry + Debian APT/upstream verified |
| python_sci_stack | Python Scientific Computing Stack | rf_dsp | apt | verified | VERIFIED | L3 | Registry + Debian APT/upstream verified |
| pytorch | PyTorch | ai_ml | apt | verified | VERIFIED | L5 | P1.1 cuprumd+Podman x2 PASS |
| onnxruntime | ONNX Runtime | ai_ml | apt | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| litert | TensorFlow Lite / LiteRT | ai_ml | venv | verified | VERIFIED | L4 | Live Podman + local venv ai_ml-litert (ai-edge-litert 2.5.0) smoke PASS |
| opencv | OpenCV | ai_ml | apt | verified | VERIFIED | L5 | P1.1 cuprumd+Podman x2 PASS |
| scikit_learn | scikit-learn | ai_ml | apt | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| hf_transformers | Hugging Face Transformers | ai_ml | conda | verified | VERIFIED | L3 | Registry + Debian APT/upstream verified |
| apache_tvm | Apache TVM | ai_ml | source | requires_validation | PARTIALLY VERIFIED | L1 | Repository and license verified via web lookup; version tag and binary sizes req |
| llama_cpp | llama.cpp | ai_ml | source | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| jax | JAX | ai_ml | conda | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| podman | Podman | infrastructure_devops | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (podman=5.4.2+ds1-2+b2) |
| buildah | Buildah | infrastructure_devops | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (buildah=1.39.3+ds1-1+b7) |
| skopeo | Skopeo | infrastructure_devops | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (skopeo=1.18.0+ds1-1+b5) |
| openssh | OpenSSH | infrastructure_devops | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (openssh-client=1:10.0p1-7+deb13u4) |
| ansible | Ansible | infrastructure_devops | apt | verified | VERIFIED | L3 | Registry + Debian APT/upstream verified |
| opentofu | Terraform / OpenTofu | infrastructure_devops | binary | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| k3s | Kubernetes / k3s Tools | infrastructure_devops | binary | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| prometheus | Prometheus | infrastructure_devops | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (prometheus=2.53.3+ds1-2) |
| grafana | Grafana | infrastructure_devops | binary | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| tmux | tmux | infrastructure_devops | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (tmux=3.5a-3) |
| neovim | Neovim | infrastructure_devops | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (neovim=0.10.4-8+deb13u1) |
| pandoc | Pandoc | documentation_data | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (pandoc=3.1.11.1+ds-2) |
| texlive | TeX Live | documentation_data | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (texlive-latex-recommended=2024.20250309-1) |
| typst | Typst | documentation_data | binary | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| graphviz | Graphviz | documentation_data | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (graphviz=2.42.4-3) |
| mermaid_cli | Mermaid CLI | documentation_data | oci | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| libreoffice_headless | LibreOffice Headless | documentation_data | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (libreoffice-nogui=4:26.8.3.1-0+deb13u1) |
| sqlite | SQLite | documentation_data | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (sqlite3=3.46.1-7+deb13u2) |
| postgresql_client | PostgreSQL Client | documentation_data | apt | verified | VERIFIED | L4 | Live Debian 13 Podman smoke PASS (postgresql-client=17+278+deb13u1) |
| duckdb | DuckDB | documentation_data | conda | verified | VERIFIED | L3 | Registry + Debian APT/upstream verified |
| dvc | DVC | documentation_data | conda | verified | VERIFIED | L3 | Registry + Debian APT/upstream verified |
