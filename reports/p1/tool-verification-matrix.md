# P1.4 Tool Verification Matrix (137 Canonical Tools, Levels 0–5)
- **Generated From:** [electronics-tools.json](file:///d:/cuprum/registry/data/electronics-tools.json) (`137` tools), [tool-dependencies.yaml](file:///d:/cuprum/dependencies/tool-dependencies.yaml) (`95` unique APT packages verified present, `0` missing), [tool-installation-verification-report.md](file:///d:/cuprum/reports/dependency-audit/tool-installation-verification-report.md), and P1.1 live runs.
- **Policy Compliance:** Zero `pip install` / `npm install` commands across all 137 installable definitions; `vscode_server`, `ANSYS`, and `COMSOL` excluded.

## Level Summary

| Verification Level | Meaning | Count |
|---|---|---:|
| **Level 5** | End-to-end executed via `cuprumd` + rootless Podman + 2-run reproducible | 10 |
| **Level 4** | Live Debian 13 Podman build & runtime version/smoke verified | 42 |
| **Level 3** | Authoritative registry + upstream + Debian 13 package/digest verified | 20 |
| **Level 2** | Debian 13 APT/upstream dependencies verified (`apt-cache policy`); runtime smoke pending | 55 |
| **Level 1** | Honestly blocked / `PARTIALLY VERIFIED` / `LICENSE RESTRICTED` / `requires_validation` | 10 |
| **Level 0** | Unknown / unprobed | 0 |
| **Total** | Canonical catalog tools | **137** |

## Non-Verified / Blocked Entries (10 Honest Blockers)

| Tool ID | Registry Status | Dependency Status | Exact Blocker |
|---|---|---|---|
| `openvaf` | `partially_verified` | `PARTIALLY VERIFIED` | `OpenVAF-v23.5.0` fails compiling against Debian 13 LLVM 19 (`PassManagerBuilder.h` removed in LLVM 17); no upstream Linux binary asset. |
| `pcb_tools` | `partially_verified` | `PARTIALLY VERIFIED` | PyPI-only `0.1.6`; Python 3.13 / NumPy 2.x incompatible (`CONFLICT-05`), no APT/conda-forge package. |
| `saleae_logic` | `requires_validation` | `LICENSE RESTRICTED` | Proprietary vendor installer (`https://www.saleae.com/downloads`), redistribution forbidden; catalog URL bug fixed in `export_tool_catalog.py`. |
| `devsim` | `requires_validation` | `PARTIALLY VERIFIED` | PyPI manylinux wheel primary distribution; no APT/conda-forge package without CMake build + pip prohibition. |
| `cace` | `requires_validation` | `PARTIALLY VERIFIED` | `efabless/cace` distributes via PyPI; no APT/conda-forge package without pip. |
| `kikit` | `requires_validation` | `PARTIALLY VERIFIED` | `yaqwsx/KiKit` distributes via PyPI/tarball; no APT/conda-forge package without pip. |
| `gerbonara` | `requires_validation` | `PARTIALLY VERIFIED` | `jaseg/gerbonara` distributes via PyPI; no APT/conda-forge package without pip. |
| `openhtf` | `requires_validation` | `PARTIALLY VERIFIED` | `google/openhtf` distributes via PyPI; no APT/conda-forge package without pip. |
| `litert` | `requires_validation` | `PARTIALLY VERIFIED` | `google-ai-edge/LiteRT` distributes Python bindings via PyPI; C++/Bazel build required without pip. |
| `apache_tvm` | `requires_validation` | `PARTIALLY VERIFIED` | Source CMake/LLVM build required (`conda-forge` `tvm-py` stalled at `0.8.0`). |

## Remediation Applied During P1.4

1. Fixed `registry/validation/export_tool_catalog.py` `split(":", 1)` bug that mangled `saleae_logic` URL to `//www.saleae.com/downloads`; regenerated `registry/catalog/{tools,dependencies,repositories}.json` and `registry/reports/*` (`validate_registry.py` PASSED).
2. Removed 8 prose-tokenized non-package entries (`'/'`, `'Arm'`, `'tarball'`, `'upstream'`, `'deb'`, `'source'`, and non-APT `'openems'`) from `dependencies/tool-dependencies.yaml`; verified all `95` unique `apt_packages` against Debian 13 `apt-cache policy` with `0` missing packages.
3. Added typed `VerificationLevel` (`Level0Unverified`..`Level5WorkloadVerified`) into `tool-library` and exposed it across tool inspection and SQLite persistence.

## Full 137-Tool Matrix

| Tool ID | Name | Category | Method | Registry Status | Dep Status | Level | Evidence |
|---|---|---|---|---|---|---|---|
| devsim | DEVSIM | semiconductor_tcad | source | requires_validation | PARTIALLY VERIFIED | L1 | Upstream publishes manylinux wheels/PyPI artifacts; no Debian 13 APT or Conda-Fo |
| gmsh | Gmsh | semiconductor_tcad | apt | verified | VERIFIED | L3 | Registry + Debian APT/upstream verified |
| meshio | meshio | semiconductor_tcad | apt | verified | VERIFIED | L3 | Registry + Debian APT/upstream verified |
| elmer_fem | Elmer FEM | semiconductor_tcad | source | verified | VERIFIED | L5 | P1.1 cuprumd+Podman x2 PASS |
| moose | MOOSE | semiconductor_tcad | conda | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| petsc | PETSc | semiconductor_tcad | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| sundials | SUNDIALS | semiconductor_tcad | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| lammps | LAMMPS | semiconductor_tcad | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| ase | ASE | semiconductor_tcad | apt | verified | VERIFIED | L3 | Registry + Debian APT/upstream verified |
| ovito | OVITO | semiconductor_tcad | conda | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| quantum_espresso | Quantum ESPRESSO | semiconductor_tcad | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| gpaw | GPAW | semiconductor_tcad | apt | verified | VERIFIED | L3 | Registry + Debian APT/upstream verified |
| openmm | OpenMM | semiconductor_tcad | apt | verified | VERIFIED | L3 | Registry + Debian APT/upstream verified |
| numpy | NumPy | semiconductor_tcad | apt | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| scipy | SciPy | semiconductor_tcad | apt | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| sympy | SymPy | semiconductor_tcad | apt | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| jupyterlab | JupyterLab | semiconductor_tcad | apt | verified | VERIFIED | L3 | Registry + Debian APT/upstream verified |
| xschem | Xschem | ic_design | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| ngspice | ngspice | ic_design | apt | partially_verified | VERIFIED | L5 | P1.1 cuprumd+Podman x2 PASS |
| magic_vlsi | Magic VLSI | ic_design | source | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| klayout | KLayout | ic_design | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| netgen | Netgen | ic_design | source | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| openvaf | OpenVAF | ic_design | source | partially_verified | PARTIALLY VERIFIED | L1 | Blocked on Debian 13 Trixie: pascalkuthe/OpenVAF OpenVAF-v23.5.0 publishes sourc |
| cace | CACE | ic_design | source | requires_validation | PARTIALLY VERIFIED | L1 | Upstream efabless/cace distributes via PyPI; no Debian 13 APT or Conda-Forge pac |
| iverilog | Icarus Verilog | ic_design | apt | partially_verified | VERIFIED | L5 | P1.1 cuprumd+Podman x2 PASS |
| verilator | Verilator | ic_design | apt | partially_verified | VERIFIED | L5 | P1.1 cuprumd+Podman x2 PASS |
| gtkwave | GTKWave | ic_design | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| sky130_pdk | SkyWater SKY130 PDK | ic_design | binary | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| gf180mcu_pdk | GF180MCU PDK | ic_design | binary | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| asap7_pdk | ASAP7 PDK | ic_design | git | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| openroad_flow_scripts | OpenROAD Flow Scripts | ic_design | oci | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| yosys | Yosys | fpga_rtl | apt | partially_verified | VERIFIED | L5 | P1.1 cuprumd+Podman x2 PASS |
| abc | ABC | fpga_rtl | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| ghdl | GHDL | fpga_rtl | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| surelog | Surelog | fpga_rtl | conda | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| verible | Verible | fpga_rtl | binary | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| symbiyosys | SymbiYosys | fpga_rtl | source | verified | VERIFIED | L5 | P1.1 cuprumd+Podman x2 PASS |
| z3 | Z3 | fpga_rtl | apt | partially_verified | VERIFIED | L4 | Live Podman runtime/build verified |
| opensta | OpenSTA | fpga_rtl | source | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| openroad | OpenROAD | fpga_rtl | oci | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| cocotb | cocotb | fpga_rtl | conda | verified | VERIFIED | L3 | Registry + Debian APT/upstream verified |
| nextpnr | nextpnr | fpga_rtl | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| icestorm | Project IceStorm | fpga_rtl | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| prjtrellis | Project Trellis | fpga_rtl | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| prjxray | Project X-Ray | fpga_rtl | conda | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| kicad | KiCad | pcb_cad | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| kikit | KiKit | pcb_cad | source | requires_validation | PARTIALLY VERIFIED | L1 | Upstream yaqwsx/KiKit distributes via PyPI/GitHub archive; no Debian 13 APT or C |
| skidl | SKiDL | pcb_cad | conda | verified | VERIFIED | L3 | Registry + Debian APT/upstream verified |
| gerbonara | Gerbonara | pcb_cad | source | requires_validation | PARTIALLY VERIFIED | L1 | Upstream jaseg/gerbonara distributes via PyPI; no Debian 13 APT or Conda-Forge p |
| flatcam | FlatCAM | pcb_cad | conda | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| freecad | FreeCAD | pcb_cad | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| openems | OpenEMS | pcb_cad | source | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| qucs_s | QUCS-S | pcb_cad | binary | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| librepcb | LibrePCB | pcb_cad | binary | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| pcb_tools | pcb-tools | pcb_cad | source | partially_verified | PARTIALLY VERIFIED | L1 | Blocked without pip: upstream PyPI-only pcb-tools 0.1.6 has no Debian APT or Con |
| gcc | GCC | embedded_firmware | apt | partially_verified | VERIFIED | L4 | Live Podman runtime/build verified |
| clang_llvm | Clang/LLVM | embedded_firmware | apt | partially_verified | VERIFIED | L4 | Live Podman runtime/build verified |
| arm_gnu_toolchain | GNU Arm Toolchain | embedded_firmware | apt | partially_verified | VERIFIED | L5 | P1.1 cuprumd+Podman x2 PASS |
| riscv_gnu_toolchain | RISC-V GNU Toolchain | embedded_firmware | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| gdb | GDB | embedded_firmware | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| openocd | OpenOCD | embedded_firmware | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| pyocd | pyOCD | embedded_firmware | apt | verified | VERIFIED | L3 | Registry + Debian APT/upstream verified |
| probe_rs | probe-rs | embedded_firmware | cargo | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| esp_idf | ESP-IDF | embedded_firmware | oci | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| zephyr_rtos | Zephyr RTOS | embedded_firmware | oci | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| freertos | FreeRTOS | embedded_firmware | git | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| platformio_core | PlatformIO Core | embedded_firmware | conda | verified | VERIFIED | L3 | Registry + Debian APT/upstream verified |
| west | West | embedded_firmware | conda | verified | VERIFIED | L3 | Registry + Debian APT/upstream verified |
| esptool | esptool | embedded_firmware | apt | verified | VERIFIED | L3 | Registry + Debian APT/upstream verified |
| dfu_util | dfu-util | embedded_firmware | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| avrdude | avrdude | embedded_firmware | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| renode | Renode | embedded_firmware | binary | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| qemu | QEMU | embedded_firmware | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| simavr | simavr | embedded_firmware | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| python | Python | programming_build | apt | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| rust_cargo | Rust/Cargo | programming_build | rustup | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| go | Go | programming_build | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| java_jdk | Java JDK | programming_build | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| nodejs | Node.js | programming_build | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| cmake | CMake | programming_build | apt | partially_verified | VERIFIED | L4 | Live Podman runtime/build verified |
| ninja | Ninja | programming_build | apt | partially_verified | VERIFIED | L4 | Live Podman runtime/build verified |
| meson | Meson | programming_build | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| make | Make | programming_build | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| llvm_mlir | LLVM/MLIR | programming_build | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| gnu_binutils | GNU Binutils | programming_build | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| gfortran | GFortran | programming_build | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| nasm | NASM | programming_build | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| riscv_assembler | RISC-V Assembler | programming_build | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| git | Git | programming_build | apt | partially_verified | VERIFIED | L4 | Live Podman runtime/build verified |
| sigrok | Sigrok | instrumentation | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| pulseview | PulseView | instrumentation | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| openhtf | OpenHTF | instrumentation | source | requires_validation | PARTIALLY VERIFIED | L1 | Upstream google/openhtf distributes via PyPI; no Debian 13 APT or Conda-Forge pa |
| pyvisa | PyVISA | instrumentation | apt | verified | VERIFIED | L3 | Registry + Debian APT/upstream verified |
| pyserial | PySerial | instrumentation | apt | verified | VERIFIED | L3 | Registry + Debian APT/upstream verified |
| saleae_logic | Saleae Logic 2 | instrumentation | vendor_installer | requires_validation | LICENSE RESTRICTED | L1 | Free-of-charge proprietary vendor binary; requires host GUI, USB hardware, and m |
| wireshark | Wireshark | instrumentation | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| usbutils | USButils | instrumentation | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| udev_tools | udev tools | instrumentation | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| iperf3 | iperf3 | instrumentation | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| gnuradio | GNU Radio | rf_dsp | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| gqrx | Gqrx | rf_dsp | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| soapysdr | SoapySDR | rf_dsp | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| gr_osmosdr | gr-osmosdr | rf_dsp | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| liquid_dsp | liquid-dsp | rf_dsp | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| gnu_octave | GNU Octave | rf_dsp | apt | partially_verified | VERIFIED | L5 | P1.1 cuprumd+Podman x2 PASS |
| scikit_rf | scikit-rf | rf_dsp | conda | verified | VERIFIED | L3 | Registry + Debian APT/upstream verified |
| python_sci_stack | Python Scientific Computing Stack | rf_dsp | apt | verified | VERIFIED | L3 | Registry + Debian APT/upstream verified |
| pytorch | PyTorch | ai_ml | apt | verified | VERIFIED | L5 | P1.1 cuprumd+Podman x2 PASS |
| onnxruntime | ONNX Runtime | ai_ml | apt | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| litert | TensorFlow Lite / LiteRT | ai_ml | source | requires_validation | PARTIALLY VERIFIED | L1 | Upstream google-ai-edge/LiteRT distributes Python bindings on PyPI without Debia |
| opencv | OpenCV | ai_ml | apt | verified | VERIFIED | L5 | P1.1 cuprumd+Podman x2 PASS |
| scikit_learn | scikit-learn | ai_ml | apt | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| hf_transformers | Hugging Face Transformers | ai_ml | conda | verified | VERIFIED | L3 | Registry + Debian APT/upstream verified |
| apache_tvm | Apache TVM | ai_ml | source | requires_validation | PARTIALLY VERIFIED | L1 | Repository and license verified via web lookup; version tag and binary sizes req |
| llama_cpp | llama.cpp | ai_ml | source | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| jax | JAX | ai_ml | conda | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| podman | Podman | infrastructure_devops | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| buildah | Buildah | infrastructure_devops | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| skopeo | Skopeo | infrastructure_devops | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| openssh | OpenSSH | infrastructure_devops | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| ansible | Ansible | infrastructure_devops | apt | verified | VERIFIED | L3 | Registry + Debian APT/upstream verified |
| opentofu | Terraform / OpenTofu | infrastructure_devops | binary | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| k3s | Kubernetes / k3s Tools | infrastructure_devops | binary | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| prometheus | Prometheus | infrastructure_devops | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| grafana | Grafana | infrastructure_devops | binary | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| tmux | tmux | infrastructure_devops | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| neovim | Neovim | infrastructure_devops | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| pandoc | Pandoc | documentation_data | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| texlive | TeX Live | documentation_data | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| typst | Typst | documentation_data | binary | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| graphviz | Graphviz | documentation_data | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| mermaid_cli | Mermaid CLI | documentation_data | oci | verified | VERIFIED | L4 | Live Podman runtime/build verified |
| libreoffice_headless | LibreOffice Headless | documentation_data | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| sqlite | SQLite | documentation_data | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| postgresql_client | PostgreSQL Client | documentation_data | apt | partially_verified | VERIFIED | L2 | Debian 13 APT/deps resolved; awaiting live run |
| duckdb | DuckDB | documentation_data | conda | verified | VERIFIED | L3 | Registry + Debian APT/upstream verified |
| dvc | DVC | documentation_data | conda | verified | VERIFIED | L3 | Registry + Debian APT/upstream verified |
