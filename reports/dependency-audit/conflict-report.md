# Dependency Conflict Audit Report

## CONFLICT-01 (HIGH) — mermaid_cli
- **Packages:** @mermaid-js/mermaid-cli==12.2.0, nodejs==20.19.2+dfsg-1+deb13u3
- **Finding:** Latest @mermaid-js/mermaid-cli (12.2.0) declares engines.node >= 22.13.0, while Debian 13 (Trixie) main apt ships nodejs 20.19.2.
- **Resolution:** Isolate mermaid_cli in a dedicated Node 22 container/runtime or pin @mermaid-js/mermaid-cli@11.x when using Debian 13 apt nodejs.

## CONFLICT-02 (HIGH) — all_python_tools
- **Packages:** python3-pip, PEP-668
- **Finding:** Debian 13 marks system Python EXTERNALLY-MANAGED; base environments/*/Containerfiles previously invoked pip --break-system-packages globally.
- **Resolution:** Create isolated virtual environments (/opt/cuprum/venv for common controller and dedicated /opt/cuprum/pods/<pod>/venv per pod) without mutating Debian system Python.

## CONFLICT-03 (MEDIUM) — ansible, numpy, scipy, jax, scikit_learn, gerbonara, google-colab-cli
- **Packages:** python>=3.12, ansible-core>=3.13
- **Finding:** ansible-core 2.22.1 requires Python >=3.13; numpy 2.5.5, scipy 1.18.1, jax 0.12.1, scikit-learn 1.10.0, and google-colab-cli 0.8.1 require Python >=3.12.
- **Resolution:** Enforce Debian 13 (Python 3.13.5) minimum; Debian 12 (Python 3.11) is incompatible with modern PyPI lock.

## CONFLICT-04 (HIGH) — elmer_fem, magic_vlsi, openems
- **Packages:** elmerfem-csc, magic, openems
- **Finding:** Live apt-cache policy against Debian 13 (Trixie) returned Candidate: (none) for elmerfem-csc, magic, and openems.
- **Resolution:** Exclude missing apt packages from common/pod apt lists; build cleanly from verified upstream source in dedicated tool container layers.

## CONFLICT-05 (MEDIUM) — pcb_tools, flatcam, kicad, kikit, gerbonara, skidl
- **Packages:** pcb-tools==0.1.6, numpy==2.5.5
- **Finding:** Legacy pcb-tools (0.1.6, 2016) and FlatCAM source tree predate NumPy 2.x / Python 3.13 and conflict with modern PyPI scientific stacks.
- **Resolution:** Keep pcb-tools and flatcam isolated from modern Python 3.13 pods or mark PARTIALLY VERIFIED requiring dedicated compatibility container.

## CONFLICT-06 (MEDIUM) — onnxruntime, openhtf, litert
- **Packages:** openhtf>=protobuf 5.28.2, onnxruntime>=protobuf 4.25.8
- **Finding:** Transitive protobuf lower bounds differ across instrumentation (cuprum-instrumentation) and ML (cuprum-aiml).
- **Resolution:** Per-pod Container/venv isolation prevents protobuf cross-contamination.

## CONFLICT-07 (MEDIUM) — saleae_logic, ovito_pro, ansys, comsol
- **Packages:** proprietary
- **Finding:** Commercial/proprietary EULAs prohibit automated bundling or redistribution inside Cuprum container images (`Saleae Logic 2` free-of-charge proprietary binary; optional `OVITO Pro` commercial licensed edition; externally managed `ANSYS` and `COMSOL`). Note: `OVITO Basic` (MIT) is distributable via `https://conda.ovito.org`, and `vscode_server` was removed because VS Code Desktop Remote - WSL manages it automatically.
- **Resolution:** Classify `saleae_logic` as `LICENSE RESTRICTED` / vendor download only, enforce edition/license confirmation on `ovito`, and exclude `vscode_server`, `ansys`, and `comsol` from automated installs.
