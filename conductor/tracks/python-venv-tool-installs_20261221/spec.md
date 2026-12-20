# Specification — Isolated Per-Tool Python Virtual Environments (`<TOOL_CATEGORY>-<TOOL_NAME>`)

## 1. Objective
Unblock the 7 Python/PyPI-distributed engineering tools in Cuprum's canonical catalog by installing each inside a strictly isolated virtual environment named `<TOOL_CATEGORY>-<TOOL_NAME>` instead of polluting system Python or skipping them.

## 2. Scoped Tools (`<TOOL_CATEGORY>-<TOOL_NAME>`)
1. `semiconductor_tcad-devsim` (`devsim`)
2. `ic_design-cace` (`cace`)
3. `pcb_cad-kikit` (`kikit`)
4. `pcb_cad-gerbonara` (`gerbonara`)
5. `pcb_cad-pcb_tools` (`pcb_tools`)
6. `instrumentation-openhtf` (`openhtf`)
7. `ai_ml-litert` (`litert`)

*(Tools already served cleanly via Debian APT or `micromamba`/`conda-forge` remain on their existing verified non-pip routes.)*

## 3. Storage & Isolation Rules
- **Local Workstation Venvs:** Created strictly under `/mnt/d/Packages/venvs/<TOOL_CATEGORY>-<TOOL_NAME>` (`D:\Packages\venvs\<TOOL_CATEGORY>-<TOOL_NAME>`) with `PIP_CACHE_DIR=/mnt/d/Packages/pip`. Never stored on `C:\` and never installed into system Python (`--break-system-packages` remains strictly forbidden).
- **Rootless OCI Containerfiles:** Created at `/opt/cuprum/venvs/<TOOL_CATEGORY>-<TOOL_NAME>` inside dedicated per-tool Containerfiles (`environments/<category>/tools/<tool_id>.Containerfile`) with pinned Debian 13 base digest, `VIRTUAL_ENV` + `PATH` set to that venv, and real `podman build` + verification smoke test.
- **Policy Enforcement:** `registry/validation/validate_registry.py` and `tests/integration/test_windows_admin_installer.py` continue rejecting global `pip install`, `npm install`, `npx`, and `--break-system-packages`, while allowing isolated per-tool venv invocations targeting `<TOOL_CATEGORY>-<TOOL_NAME>` (`/opt/cuprum/venvs/...` or `/mnt/d/Packages/venvs/...`).
- **Truthfulness Gate:** Each tool's registry status and `tool-verification-matrix.md` level are updated strictly according to actual observed installation + smoke-check results (recording any real Python 3.13 / OS incompatibility honestly).
