# P1.5 Complete Tool Lifecycle Qualification Report

- **Branch:** `feature/p1-engineering-qualification`
- **Primary Files:**
  - [tool-library/src/registry.rs](file:///d:/cuprum/core/rust/crates/tool-library/src/registry.rs)
  - [tool-library/src/installation_resolver.rs](file:///d:/cuprum/core/rust/crates/tool-library/src/installation_resolver.rs)
  - [tool-library/src/lib.rs](file:///d:/cuprum/core/rust/crates/tool-library/src/lib.rs)
  - [cuprum-core/src/lib.rs](file:///d:/cuprum/core/rust/crates/cuprum-core/src/lib.rs)
  - [ipc-server/src/lib.rs](file:///d:/cuprum/core/rust/crates/ipc-server/src/lib.rs)
  - [cuprum-cli/src/lib.rs](file:///d:/cuprum/core/rust/crates/cuprum-cli/src/lib.rs)

---

## Implemented Lifecycle Enhancements

1. **11-State `ToolLifecycleState` + `VerificationLevel` (`0..5`):** Explicit typed states persisted alongside SQLite `tool_installations` metadata instead of binary installed/uninstalled booleans.
2. **TOCTOU Lock Ordering Fix (`acquire_tool_lock`):** `install_tool_with_options` now acquires the per-tool lock before reading SQLite installation state and invokes `build_and_verify_tool_for_arch_locked` internally to avoid double-locking deadlocks.
3. **Edition / License Propagation Over IPC & CLI:** `tool_install` IPC handler passes requested `edition` and `has_license` cleanly (critical for `ovito` Basic/Pro gating and upgrade edition preservation).
4. **Dependency-Safe `uninstall_tool` (`cuprum tool uninstall`):**
   - Queries reverse installed dependents via `find_installed_reverse_dependents` and blocks removal when active dependents exist (unless explicit cascade/force policy is given).
   - Queries active/queued jobs via `find_active_jobs_for_tool` to prevent uninstalling a tool mid-execution.
5. **Post-Commit `rollback_tool` (`cuprum tool rollback`):**
   - Retains `:pre-update` container image snapshot and prior digest metadata across commits/upgrades.
   - Restores prior tag, image digest, version, and edition atomically after verifying prior digest integrity.

---

## Test Results

| Test Suite / Case | Result | Scope Verified |
|---|---|---|
| `tool-library::tests::library_tests` (`17/17`) | **PASS** | `p1_5_uninstall_dependency_guard_and_post_commit_rollback_lifecycle`, `ovito_editions_require_selection_enforce_pro_license_and_preserve_on_upgrade`, `p1_5_transactional_install_atomic_rollback_and_unknown_metadata_preservation`, `p1_5_proprietary_blocked_at_catalog_planning_and_install_and_independent_arch_checks`, `p0_serializes_concurrent_tool_ops_and_preserves_prior_on_version_mismatch`, `update_all_orders_dependencies_respects_defer_and_skips_proprietary_saleae` |
| `container-manager::p0_live_podman_rollback` (`--ignored`) | **PASS** (`37.59s`) | Live Buildah `:staging-*` verification + rollback + SQLite/backup preservation against rootless Podman |
| `cuprum-core::installer::tests` (`3/3`) | **PASS** | `v11_tool_installation_record_round_trips_all_columns`, `p1_5_installer_blocks_proprietary_and_uses_measured_version_without_catalog_fallback`, `probe_requires_non_empty_matching_digest_for_reuse` |
