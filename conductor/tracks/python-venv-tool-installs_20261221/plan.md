# Implementation Plan — Isolated Per-Tool Python Virtual Environments (`<TOOL_CATEGORY>-<TOOL_NAME>`)

## Phase 1 — Policy & Registry Guardrail Alignment
- [x] 1. Update `registry/validation/validate_registry.py` and `tests/integration/test_windows_admin_installer.py` to permit isolated per-tool Python virtual environment installs (`<TOOL_CATEGORY>-<TOOL_NAME>` under `/opt/cuprum/venvs/` or `/mnt/d/Packages/venvs/`) while still blocking bare/global `pip install`, `npm install`, `npx`, and `--break-system-packages`.
- [x] 2. Update `registry/validation/build_registry_data.py` definitions for the 7 Python-distributed tools (`devsim`, `cace`, `kikit`, `gerbonara`, `pcb_tools`, `openhtf`, `litert`) to use isolated venv creation + installation, regenerate `registry/data/electronics-tools.json`, `registry/catalog/*`, and `docs/tool-library/installation-*.md`.

## Phase 2 — Local Venv Provisioning (`D:\Packages\venvs\<TOOL_CATEGORY>-<TOOL_NAME>`) & OCI Containerfiles
- [x] 3. Create `/mnt/d/Packages/venvs/<TOOL_CATEGORY>-<TOOL_NAME>` for all 7 tools using `PIP_CACHE_DIR=/mnt/d/Packages/pip`, install each tool, and execute actual version/import verification commands (recording real outcomes, including Python-version constraints such as `pcb_tools` / `NumPy <2` or KiCad runtime deps for `kikit`).
- [x] 4. Add/update pinned Debian 13 per-tool Containerfiles under `environments/<cat>/tools/<tool_id>.Containerfile` using `/opt/cuprum/venvs/<TOOL_CATEGORY>-<TOOL_NAME>` and test builds/smoke runs in rootless Podman where dependencies permit.

## Phase 3 — Verification, Documentation & Reports
- [x] 5. Update `reports/p1/tool-verification-matrix.md`, `reports/p1/p1-complete-qualification-report.md`, and `README.md` with observed post-install counts and honest statuses.
- [x] 6. Run `validate_registry.py`, `cargo fmt`, `cargo clippy`, `cargo test`, and `pytest -ra tests interfaces/python/tests`, then report exact results.
