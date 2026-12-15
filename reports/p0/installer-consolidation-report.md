# P0 Installer Consolidation, SQLite v10 & Storage Budget Report (P0-04, P0-05, P0-07, P0-08)

- **Date:** 2026-12-15
- **Track:** `p0-remediation-architecture-provisioning_20261215`
- **Status:** Implemented, Unit-Tested, Integration-Tested, and Verified on WSL2 Debian 13 & Windows 11

---

## 1. Single Canonical Installer Architecture

Eliminated dual installer split-brain between `cuprum-core/src/installer.rs` and `tool-library/src/installation_resolver.rs`:

- `cuprum-core::installer::ensure_tool_installed_for_arch` now delegates directly through `tool_library::install_tool_with_options` via `LiveContainerProvisioner`, removing duplicate Buildah build calls, duplicate digest/reuse logic, synthetic `"local-untagged"` writes, and legacy `registry.set_installed_version(...)` dual writes.
- `cuprum-core::installer::inspect_tool_readiness_for_arch` enforces exact image repository equality, non-synthetic `image_id`/`image_digest` matching, `verified_at.is_some()`, `!reconcile_needed`, and matching target/image architectures.
- `ipc-server` (`check_installation` RPC) and `version-discovery-engine` (`discovery_store::load_prior_state`) read authoritatively from `tool_installations` (`reconcile_needed` aware), with zero reads or fallback writes to legacy `installed_tools`.

---

## 2. Non-Destructive SQLite v10 Consolidation (`cuprum-core/src/migrations.rs`)

- **Schema Bump:** `CURRENT_SCHEMA_VERSION = 10`.
- **v10 Columns Added Idempotently on `tool_installations`:**
  - `image_id TEXT`
  - `manifest_digest TEXT`
  - `verified_version_output TEXT`
  - `verification_status_json TEXT`
  - `reconcile_needed INTEGER NOT NULL DEFAULT 0`
  - `updated_at TEXT`
- **Legacy Scrub & Migration Rules:**
  - Pre-existing rows with synthetic digests (`"local-built"`, `"local-untagged"`) have `image_digest = NULL`, `install_state = 'reconcile_needed'`, `update_state = 'reconcile_needed'`, `reconcile_needed = 1` — preserving user history, versions, and project associations untouched.
  - `migrate_legacy_installed_tools_from_registry` non-destructively migrates any rows from legacy `cuprum.sqlite::installed_tools` absent from `cuprum_state.sqlite::tool_installations` with `reconcile_needed = 1`.
- **Test Evidence:** `cuprum_core::tests::p0_sqlite_v10_migrates_legacy_tools_and_scrubs_synthetic_digests_without_data_loss` passed on both Linux (WSL2 Debian 13) and Windows 11.

---

## 3. Per-Tool Image Isolation & Containerfile Standardization

- **Isolated Tags:** `ContainerManager::resolve_image_ref_for_tool` and `tool-library::installation_resolver` isolate per-tool builds on `localhost/cuprum-tool-<id>:latest` while `plan_podman_run_with_image` binds runtime execution to the exact recorded `container_image`.
- **Base Digest Pinning & `TARGETARCH`:**
  - Pinned `debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0` across all 5 `environments/*/Containerfile.optional`.
  - Parameterized `ARG TARGETARCH=amd64` with explicit fail-closed checks across all 10 multi-arch tool Containerfiles (`typst`, `probe_rs`, `verible`, `openvaf`, `grafana`, `k3s`, `opentofu`, `librepcb`, `qucs_s`, `rust_cargo`).
  - `registry/validation/validate_registry.py` verified 100% Containerfile `@sha256:` pinning and synced 137 unique tools across 11 categories (`PASSED`).

---

## 4. Storage Budget Enforcement & Cache Cleanup (`cuprum-core`, `storage-manager`)

- `CuprumEngine::library_tool_install_with_options` checks `self.storage.evaluate().staging_allowed` against the 50 GB logical cache/staging cap (`StorageError::BudgetExceeded`) prior to launching a build.
- `"podman_cache"` cleanup in `cuprum-core` runs real `podman image prune -f` rather than returning synthetic reclaim counts, leaving protected user data (`projects`, `simulation_results`, `backups`, `registry`) untouched.
