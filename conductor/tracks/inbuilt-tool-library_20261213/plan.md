# Implementation Plan: Inbuilt Tool Library & Version Discovery Engine

> **Gate**: Wait for explicit user confirmation before creating or modifying application code files.

## Phase 1 — Canonical Catalog, Schemas & Verification Reports

1. Create formal JSON Schema Draft 2020-12 files:
   - `registry/schema/tool.schema.json`
   - `registry/schema/release.schema.json`
   - `registry/schema/installation.schema.json`
2. Build deterministic catalog exporter / validator script (`registry/validation/export_tool_catalog.py` used at build/CI time, NOT runtime):
   - Merge `electronics-tools.json`, `categories.json`, `dependencies.json`, `compatibility.json`, and `source-verification.json` into canonical multi-category catalog records under `registry/catalog/{tools.json, categories.json, repositories.json, dependencies.json}` cleanly deduplicating all 138 tools.
   - Generate `registry/reports/{source-verification.json, compatibility-report.json}` detailing verified, partially verified, requires_validation, missing release source, Debian/arch compatibility, GUI/hardware flags.

## Phase 2 — `version-discovery-engine` Rust Crate (Metadata-Only)

3. Create `core/rust/crates/version-discovery-engine/` (`Cargo.toml` with zero dependency on `container-manager`!):
   - `src/lib.rs`, `src/version_resolver.rs` (SemVer, CalVer/date, package/vendor versions, prerelease filtering), `src/release_checker.rs` (source adapters: GitHub Releases API, GitLab Releases API, PyPI/crates.io/npm/vendor HTTP metadata, Git tags via `git ls-remote --tags`), `src/repository_client.rs` (HTTP client with timeouts, exponential backoff, `ETag`, `Last-Modified`, rate-limit detection), `src/discovery_store.rs` (writes ONLY available-version metadata, check timestamps, ETags, discovery status to SQLite), `src/scheduler.rs` (14-day interval check, overdue & offline recovery detection, file/DB concurrency lock guard).
   - Add mock-backed unit tests covering new release, no new release, prerelease filtering, CalVer/non-semver, git tags, rate limits, unreachable repo preserving previous verified version, timeout, 304 ETag handling, partial failures, and strict metadata-only invariant assertions.

## Phase 3 — `tool-library` Rust Crate & SQLite Schema v4

4. Create `core/rust/crates/tool-library/` composing `registry-engine`, `resolver-engine`, `version-discovery-engine`, and `container-manager`:
   - `src/catalog.rs`, `src/tool_metadata.rs`: Load/search/list multi-category canonical catalog (`ToolLibraryCatalog`).
   - `src/compatibility.rs`: Evaluate Debian 13, CPU arch, GUI, GPU, and hardware access compatibility.
   - `src/installation_resolver.rs` & `src/dependency_resolver.rs`: Demand-driven on-demand installation plan for ONLY the requested tool (plus required dependencies), reusing existing verified local binaries/container digests (`podman images --digests`).
   - `src/registry.rs`: Authoritative SQLite `tool_version_state`, `tool_update_history`, deferred/ignored version persistence (`CURRENT_SCHEMA_VERSION = 4` in `cuprum-core/src/migrations.rs` with pre-migration backup).
   - `src/update_discovery.rs`: Bridges metadata-only Workflow A (`check_updates`) vs user-authorized Workflow B (`plan_update`, `plan_update_all`, `apply_update_with_confirmation`, rollback/preservation on failure).
   - `src/notifications.rs`: Non-blocking startup report generator (`StartupNotificationReport`, formatted `CUPRUM UPDATE REPORT`, overdue check trigger, defer/ignore actions).

## Phase 4 — Wire into `cuprum-core`, `ipc-server`, `cuprum-cli`, and Systemd 14-Day Timer

5. **`core/rust/crates/cuprum-core/src/{migrations.rs, lib.rs}`**:
   - Bump `CURRENT_SCHEMA_VERSION = 4` (`tool_version_state`, `version_discovery_runs`, `tool_update_history` tables).
   - Expose `ToolLibrary` methods cleanly on `CuprumEngine` (`library_list`, `library_search`, `library_categories`, `library_inspect`, `tool_list`, `tool_status`, `tool_install_authorized`, `update_check_metadata_only`, `update_list`, `update_inspect`, `update_tool_authorized`, `update_all_authorized`, `update_history`, `update_schedule_status`, `startup_notification_report`, `defer_or_ignore_update`).
6. **`core/rust/crates/ipc-server/src/lib.rs`**:
   - Expose matching IPC RPCs: `library_list`, `library_search`, `library_categories`, `library_inspect`, `tool_list`, `tool_status`, `update_check`, `update_list`, `update_inspect`, `update_apply`, `update_all`, `update_history`, `update_schedule`, `startup_notifications`, `update_defer`, `update_ignore`.
7. **`core/rust/crates/cuprum-cli/src/lib.rs`**:
   - Implement every required CLI command:
     - `cuprum library {list|search|categories|inspect}`
     - `cuprum tool {install|list|status}`
     - `cuprum update {check|list|inspect|all|history|schedule|<tool>}` (with interactive confirmation prompt + `--yes` option for scripted verification, plus non-blocking startup notification display on interactive start).
8. **Systemd Timer (`installer/systemd/cuprum-version-check.{service,timer}` & `installer/provision-debian13.sh`)**:
   - Author `cuprum-version-check.service` (`ExecStart=/usr/local/bin/cuprum update check --scheduled`) and `cuprum-version-check.timer` (`OnBootSec=5min`, `OnUnitActiveSec=14d`, `Persistent=true`, `RandomizedDelaySec=30min`) and install/enable in `provision-debian13.sh` cleanly.

## Phase 5 — Documentation, Cross-Platform Tests & Deployment

9. Author all 7 docs under `docs/tool-library/`:
   - `architecture.md`, `registry-schema.md`, `source-verification.md`, `version-discovery.md`, `update-policy.md`, `startup-notifications.md`, `installation-engine.md`.
10. Write automated tests covering Registry (multi-category/schema/dupes), Version Discovery (SemVer/CalVer/tags/prerelease/rate-limit/ETag/timeout/partial failure), 14-day Scheduler (overdue, offline catch-up, lock concurrency), Metadata-only enforcement, Startup Notifications (up-to-date, multiple updates, incompatible, failed check, deferred/ignored), and User-authorized updates (`update <tool>`, `update all`, cancellation, failure rollback) in Rust + e2e CLI/Debian tests.
11. Build & deploy inside Debian 13 WSL2 (`cuprum`, `cuprumd`, `cuprum-version-check.timer`), run full `cargo test --workspace` + `pytest` on Windows and Debian 13 WSL2, verify zero failures, commit & push to `origin/main`.
