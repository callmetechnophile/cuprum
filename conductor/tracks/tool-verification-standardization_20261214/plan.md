# Implementation Plan: Cuprum Tool Verification, Installation Standardization & Batch Upgrades

**Track ID:** `tool-verification-standardization_20261214`
**Spec:** [spec.md](file:///d:/cuprum/conductor/tracks/tool-verification-standardization_20261214/spec.md)
**Created:** 2026-12-14
**Status:** [x] Complete (Phases 1-5 Verified on Windows 11 & Debian 13.5 WSL2)

> **Gate:** Inspect complete repository and wait for explicit user approval on this plan before editing application code files.

---

## Phase 1: Special Tool Remediation (`ovito`, `saleae_logic`, `vscode_server`) & Catalog Cleanup

### Tasks
- [x] Task 1.1: Remove `vscode_server` as an installable/updatable catalog tool from `registry/validation/build_registry_data.py`, `registry/data/*`, `registry/catalog/*`, `dependencies/*`, `workloads/profiles/tool_profiles.json`, `resolver-engine/src/lib.rs`, and `tests/integration/test_windows_admin_installer.py`; preserve VS Code Desktop Remote-WSL documentation cleanly and recalculate all canonical counts (`138 -> 137`).
- [x] Task 1.2: Correct `saleae_logic` to single canonical `Saleae Logic 2` (`free_of_charge` proprietary binary, `is_proprietary: true`, `redistribution_allowed: false`, official `https://www.saleae.com/downloads` Linux AppImage + `99-SaleaeLogic.rules` udev / Windows installer, host GUI+USB external workflow).
- [x] Task 1.3: Replace `ovito` `pip` entry with official `https://conda.ovito.org` installation metadata (`ovito-basic` MIT free default, `ovito-pro` licensed), add edition schema/SQLite column (`installed_edition` + license prompt workflow in `cuprum-core` / `tool-library` / `cuprum-cli`), and add `ovito-sales` (`https://www.ovito.org/sales/`, `https://www.ovito.org/faqs/`) fallback when Pro license is absent.

---

## Phase 2: Complete Verification & Non-Pip/Npm Standardization of All 32 Tools + Containerfiles

### Tasks
- [x] Task 2.1: Audit & probe upstream releases, Debian 13 APT (`netgen-lvs`, `librepcb`, `rustc`/`cargo`, dependencies), Conda channels (`micromamba` + `conda-forge`, `litex-hub`, `conda.software.inl.gov/public`, `conda.ovito.org`), official upstream tarballs/AppImages/`.deb` (`verible`, `qucs_s`, `probe_rs`, `renode`, `opentofu`, `k3s`, `grafana`, `typst`), official upstream OCI (`mermaid_cli` -> `ghcr.io/mermaid-js/mermaid-cli/mermaid-cli`), and reproducible CMake/Autotools/Make source recipes (`elmer_fem`, `magic_vlsi`, `openvaf`, `opensta`, `openroad`, `openroad_flow_scripts`, `surelog`, `symbiyosys`, `prjxray`, `openems`, `llama_cpp`, `sky130_pdk`, `gf180mcu_pdk`, `asap7_pdk`, `freertos`).
- [x] Task 2.2: Evaluate `pcb_tools`, `flatcam`, `esp_idf`, `zephyr_rtos` strictly without `pip install` or `npm install`; document any unresolvable `pip`/`npm` or dependency conflicts honestly as `PARTIALLY VERIFIED` / `requires_validation` with exact blockers.
- [x] Task 2.3: Update `registry/validation/build_registry_data.py`, `registry/data/*`, `registry/catalog/*`, `dependencies/*`, and `environments/*/Containerfile*` (plus parameterized Buildah per-tool Containerfile overlays / `--build-arg TOOL_VERSION=...`) so Buildah actually installs and verifies requested tools and versions inside Debian 13 Trixie.
- [x] Task 2.4: Build & functionally test supported tools inside real rootless Debian 13 Buildah/Podman containers (`--network=none --cap-drop=ALL --security-opt=no-new-privileges`) and record real versions, functional outputs, and image digests.

---

## Phase 3: Unified Batch Upgrade Engine (`cuprum update all` / `cuprum update all --yes`)

### Tasks
- [x] Task 3.1: Fix `tool-library/src/update_discovery.rs` and `tool-library/src/installation_resolver.rs`:
  - Enforce topological dependency ordering during `plan_update` and `execute_plan`.
  - Respect `deferred_until` and filter `proprietary_restrictions` (routing `saleae_logic` to vendor notification/instructions; preserving `ovito` `basic`/`pro` edition and license state).
  - Pass `target_version` cleanly into container build provisioning instead of ignoring it; refuse to mark installed when `verification_command` is absent on container-installed tools or fails verification.
  - Snapshot previous `:latest` OCI tag (`<image>:pre-update`) before rebuilding and roll back tag on build/verification failure while preserving SQLite `tool_installations` + logging `failed_preserved_prior` in `tool_update_history`.
- [x] Task 3.2: Wire `container_images` + `activity_events` updates, dynamic timeout scaling in `ipc-server`, and interactive single-confirmation plan summary in `cuprum update all` + non-interactive single-run batch execution in `cuprum update all --yes` in `cuprum-cli`.

---

## Phase 4: Synchronized Installation Tables, Docs & Audit Reports

### Tasks
- [x] Task 4.1: Generate & maintain `docs/tool-library/installation-procedures.md` (18 required columns) and `docs/tool-library/installation-commands.md` (9 required columns) deterministically from validated registry metadata.
- [x] Task 4.2: Extend `registry/validation/validate_registry.py` (and pytest validator) to enforce that both tables cover every canonical tool ID + `ovito`/`saleae_logic`, match registry install/upgrade/verify commands, contain zero `pip install` / `npm install` / `npx` / placeholder URLs, and match `source-verification.json`.
- [x] Task 4.3: Update `docs/tool-library/{installation-engine,update-policy,source-verification,registry-schema}.md`, `reports/dependency-audit/unverified-tools.md`, `registry/reports/{source-verification,compatibility-report}.json`, and produce `reports/dependency-audit/tool-installation-verification-report.md` & `reports/dependency-audit/batch-upgrade-validation-report.md`.

---

## Phase 5: End-to-End Automated Verification (Windows 11 + Debian 13 WSL2)

### Tasks
- [x] Task 5.1: Add Rust + integration tests for all 32 tools, OVITO Basic/Pro selection & upgrade preservation, Saleae Logic 2 free-proprietary constraints, `vscode_server` removal (zero dangling references), and all 12 batch-upgrade invariants.
- [x] Task 5.2: Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `validate_registry.py`, `export_tool_catalog.py`, real Debian 13 Buildah/Podman verification builds, and `pytest -ra tests interfaces/python/tests` on both Windows 11 and Debian 13.5 WSL2.
