# Tool Installation & Container Verification Report

**Target OS:** Debian 13.5 Trixie (WSL2, `amd64`)  
**Container Stack:** Rootless `buildah bud --network=host` + offline `podman run --rm --cgroup-manager=cgroupfs --network=none --cap-drop=ALL --security-opt=no-new-privileges`  
**Policy Enforced:** Zero `pip install` / `pip3 install` / `python -m pip` / `npm install` / `npm ci` / `npx` anywhere in registry manifests, Containerfiles, or generated docs.  
**Catalog Size:** `137` canonical tools across `11` categories (`vscode_server`, `ANSYS`, `COMSOL` excluded from installable catalog).

## Summary of 32 Previously `PARTIALLY VERIFIED` Tools

- **Live Build + Runtime Verified in Debian 13 Rootless Podman:** **30 / 32**
- **Honestly Retained `PARTIALLY VERIFIED` with Observed Blockers:** **2 / 32** (`openvaf`, `pcb_tools`)

| # | Tool ID | Route | Observed Version / Output | Verification Status |
|---:|---|---|---|---|
| 1 | `elmer_fem` | Source CMake build (`ElmerCSC/elmerfem` `release-26.2.1`) | `ELMER SOLVER (v 26.2)` | `verified` |
| 2 | `moose` | Official Conda (`https://conda.software.inl.gov/public`, `micromamba`) | `moose=2026.11.27` (`moose-opt --help`) | `verified` |
| 3 | `magic_vlsi` | Source autotools (`RTimothyEdwards/magic`) | `8.3.715` (`magic --version -noconsole`) | `verified` |
| 4 | `netgen` | Source autotools (`RTimothyEdwards/netgen`) | `Netgen 1.5.336` | `verified` |
| 5 | `openvaf` | Source Cargo (`pascalkuthe/OpenVAF` `OpenVAF-v23.5.0`) | Failed on `LLVM 19`: missing `llvm/Transforms/IPO/PassManagerBuilder.h` (LLVM <= 16 required; no official binary asset in `OpenVAF-v23.5.0`) | `partially_verified` |
| 6 | `sky130_pdk` | Prebuilt `chipfoundry/volare` `.tar.zst` | `sky130-fa87f8f4bbcc7255b6f0c0fb506960f531ae2392` | `verified` |
| 7 | `gf180mcu_pdk` | Prebuilt `chipfoundry/volare` `.tar.zst` | `gf180mcu-f2e289da6753f26157a308c492cf990fdcd4932d` | `verified` |
| 8 | `asap7_pdk` | Official Git archive (`The-OpenROAD-Project/asap7`) | `asap7_pdk_r1p7` (`asap7sc7p5t_28`) | `verified` |
| 9 | `openroad_flow_scripts` | Official digest-pinned OCI (`docker.io/openroad/orfs`) | `26Q4-3723-ge545fa7c8a` + `/OpenROAD-flow-scripts/flow/Makefile` | `verified` |
| 10 | `surelog` | Official `conda-forge` (`micromamba`) | `VERSION: 2.0 BUILT : Dec 13 2026` | `verified` |
| 11 | `verible` | Official GitHub release tarball | `Version v0.0-4318-g18044dc8` | `verified` |
| 12 | `symbiyosys` | Source `YosysHQ/sby` + Debian APT `yosys` & `z3` | `SBY v0.71 Yosys 0.52 Z3 version 4.13.3 - 64 bit` | `verified` |
| 13 | `opensta` | Source CMake/Ninja (`The-OpenROAD-Project/OpenSTA` + `cudd`) | `3.2.0` (`sta -version`) | `verified` |
| 14 | `openroad` | Official digest-pinned OCI (`docker.io/openroad/orfs`) | `26Q4-3723-ge545fa7c8a` | `verified` |
| 15 | `prjxray` | Official `litex-hub::prjxray-tools` + `f4pga/prjxray-db` | `0.1_3252_gc6f57643` (`xc7frames2bit`) | `verified` |
| 16 | `flatcam` | Official `conda-forge` runtime (`python=3.11`, `numpy=1.26`, `shapely=1.8`, `ortools-python`) + Bitbucket `Beta` | `FLATCAM_OK` (`xvfb-run -a python -c "import FlatCAM, camlib, app_Main"`) | `verified` |
| 17 | `openems` | Source `thliebig/openEMS-Project` `v0.37.0` (`--disable-GUI --skip-dep-check`) | `openEMS 64bit -- version v0.37.0` (`openEMS --help` exit 0) | `verified` |
| 18 | `qucs_s` | Official `ra3xdh/qucs_s` AppImage + `xvfb-run` | `26.2.0` | `verified` |
| 19 | `librepcb` | Official `LibrePCB/LibrePCB` tarball + `xvfb-run` | `LibrePCB CLI Version 2.1.1 File Format 2 (stable)` | `verified` |
| 20 | `pcb_tools` | PyPI-only (`0.1.6`) | No Debian 13 APT / `conda-forge` package; Python 3.13 / NumPy 2.x `CONFLICT-05` (`pip install` disallowed) | `partially_verified` |
| 21 | `probe_rs` | Official GitHub binary (`probe-rs/probe-rs`) | `probe-rs 0.32.0 (git commit: 48f5e4d)` | `verified` |
| 22 | `esp_idf` | Official digest-pinned OCI (`docker.io/espressif/idf`) + `/usr/local/bin/idf.py` | `ESP-IDF v6.3-dev-940-g2ef4b3a9efb` | `verified` |
| 23 | `zephyr_rtos` | Official digest-pinned OCI (`ghcr.io/zephyrproject-rtos/ci`) | `West version: v1.5.0` | `verified` |
| 24 | `freertos` | Official Git archive (`FreeRTOS/FreeRTOS-Kernel`) | `V11.3.3` | `verified` |
| 25 | `renode` | Official portable tarball (`renode/renode`) | `Renode v1.17.1` | `verified` |
| 26 | `rust_cargo` | Official `rustup-init` | `rustc 1.100.1 / cargo 1.100.1` | `verified` |
| 27 | `llama_cpp` | Source CMake C++ (`ggml-org/llama.cpp`) | `version: 1.1.1-dev` (`b13267`) | `verified` |
| 28 | `opentofu` | Official `.deb` + `SHA256SUMS` (`opentofu/opentofu`) | `OpenTofu v1.13.11 on linux_amd64` | `verified` |
| 29 | `k3s` | Official binary (`k3s-io/k3s`) | `k3s version v1.37.3+k3s1 (77c47460)` | `verified` |
| 30 | `grafana` | Official OSS `.deb` + `.sha256` (`dl.grafana.com`) | `Version 13.4.0` | `verified` |
| 31 | `typst` | Official binary tarball (`typst/typst`) | `typst 0.15.1 (9dfd3a08)` | `verified` |
| 32 | `mermaid_cli` | Official digest-pinned OCI (`ghcr.io/mermaid-js/mermaid-cli/mermaid-cli`) | `12.0.0` | `verified` |

## Special Entry Remediations

1. **`ovito` (`verified`)**: Replaced `pip` with official Conda channel `https://conda.ovito.org` via SHA-256 verified `micromamba`. Live-tested `OVITO Basic 3.18.0` (default, MIT-licensed). `OVITO Pro` requires explicit commercial license confirmation (`--edition pro --has-license`); declining surfaces `https://www.ovito.org/sales/` and `https://www.ovito.org/faqs/`.
2. **`saleae_logic` (`requires_validation` / `LICENSE RESTRICTED`)**: Updated to **Saleae Logic 2** (`vendor_installer`, `https://www.saleae.com/downloads`), explicitly marked free-of-charge proprietary (`is_proprietary: true`, `redistribution_allowed: false`), excluded from OCI bundling and batch updates, with no synthetic USB probe pass claims.
3. **`vscode_server` (Removed)**: Removed from catalog (`138 -> 137`), dependency manifests, profiles, and batch-update lists; documented as host-managed via VS Code Remote-WSL.
4. **Non-pip Python Tools Synced to Debian 13 APT & `conda-forge`**: Eliminated every `pip` and `npm` installation command across all 137 tools (`apt`: `python3-numpy`, `python3-scipy`, `python3-sympy`, `jupyterlab`, `python3-meshio`, `python3-ase`, `python3-openmm`, `gpaw`, `python3-pyocd`, `esptool`, `python3-pyvisa`, `python3-pyvisa-py`, `python3-serial`, `python3-matplotlib`, `python3-pandas`, `python3-torch`, `python3-onnxruntime`, `python3-opencv`, `python3-sklearn`, `ansible-core`; `conda-forge`: `cocotb=2.1.0`, `skidl=3.0.0`, `platformio=6.2.0`, `west=1.5.0`, `scikit-rf=2.3.0`, `transformers=5.24.1`, `jax=0.12.1`, `python-duckdb=2.0.1`, `dvc=3.67.1`). Remaining PyPI-only tools without APT/`conda-forge` binaries (`devsim`, `cace`, `kikit`, `gerbonara`, `openhtf`, `litert`) remain cleanly flagged `requires_validation`.
