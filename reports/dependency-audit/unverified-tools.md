# Unverified, Partially Verified & License-Restricted Tools

Total entries not yet marked `VERIFIED` in dependency matrix: **10** of **137** (zero `pip install` or `npm install` routes; externally managed `ANSYS`, `COMSOL`, and Remote-WSL `vscode_server` excluded from install catalog).

| Tool ID | Name | Status | Method | Blocker / Audit Note |
|---|---|---|---|---|
| `devsim` | DEVSIM | `PARTIALLY VERIFIED` | `source` | Upstream publishes manylinux wheels/PyPI artifacts; no Debian 13 APT or Conda-Forge package without pip. |
| `openvaf` | OpenVAF | `PARTIALLY VERIFIED` | `source` | Blocked on Debian 13 Trixie: pascalkuthe/OpenVAF OpenVAF-v23.5.0 publishes source-only tags requiring llvm/Transforms/IPO/PassManagerBuilder.h removed in Debian 13 LLVM 19.1.7; official Linux binary asset absent in OpenVAF-v23.5.0. |
| `cace` | CACE | `PARTIALLY VERIFIED` | `source` | Upstream efabless/cace distributes via PyPI; no Debian 13 APT or Conda-Forge package without pip. |
| `kikit` | KiKit | `PARTIALLY VERIFIED` | `source` | Upstream yaqwsx/KiKit distributes via PyPI/GitHub archive; no Debian 13 APT or Conda-Forge package without pip. |
| `gerbonara` | Gerbonara | `PARTIALLY VERIFIED` | `source` | Upstream jaseg/gerbonara distributes via PyPI; no Debian 13 APT or Conda-Forge package without pip. |
| `pcb_tools` | pcb-tools | `PARTIALLY VERIFIED` | `source` | Blocked without pip: upstream PyPI-only pcb-tools 0.1.6 has no Debian APT or Conda-Forge package and fails under NumPy 2.x/Python 3.13 (CONFLICT-05). |
| `openhtf` | OpenHTF | `PARTIALLY VERIFIED` | `source` | Upstream google/openhtf distributes via PyPI; no Debian 13 APT or Conda-Forge package without pip. |
| `saleae_logic` | Saleae Logic 2 | `LICENSE RESTRICTED` | `vendor_installer` | Free-of-charge proprietary vendor binary; requires host GUI, USB hardware, and manual vendor download from https://www.saleae.com/downloads (hardware USB capture unverified offline). |
| `litert` | TensorFlow Lite / LiteRT | `PARTIALLY VERIFIED` | `source` | Upstream google-ai-edge/LiteRT distributes Python bindings on PyPI without Debian 13 APT or Conda-Forge packages (pip prohibited). |
| `apache_tvm` | Apache TVM | `PARTIALLY VERIFIED` | `source` | Repository and license verified via web lookup; version tag and binary sizes require container runtime validation. |
