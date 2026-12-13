# Specification: Cuprum Inbuilt Engineering Tool Library & Version Discovery

## 1. Objective

Convert Cuprum's 11-category, 138-tool inventory into a Rust-owned **Inbuilt Engineering Tool Access Library** (`tool-library`) paired with a strictly decoupled **Metadata-Only Upstream Version Discovery Engine** (`version-discovery-engine`), startup update notifications, 14-day systemd timer scheduling, and user-authorized tool installations/updates.

## 2. Architectural Constraints (Strict Rust Ownership & Separation)

1. **Rust Sole Authority**: Rust owns the catalog, SQLite state, dependency & installation resolution, Podman/Buildah container management, 14-day version-discovery scheduler, startup notification evaluator, and interactive CLI commands (`cuprum library ...`, `cuprum tool ...`, `cuprum update ...`).
2. **Python Confined**: Zero Python involvement in tool-library management, version discovery, or updates (Python remains solely for external Google Drive/Colab APIs).
3. **Compile-Time Metadata-Only Isolation**:
   - `version-discovery-engine` MUST NOT depend on `container-manager` or spawn package managers/container pulls/builds.
   - Discovery runs (Workflow A) write ONLY upstream version/release/timestamp/ETag metadata (`tool_version_state`, `version_discovery_runs`) and NEVER modify `installed_version` or `tool_installations`.
   - Installations and upgrades occur strictly through `tool-library` / `cuprum-core` (Workflow B) after explicit user confirmation, preserving the prior working record on failure.

## 3. Canonical Inventory & Multi-Category Deduplication

- Source inventory preserves all 138 canonical tools across all 11 categories (no ANSYS/COMSOL; no silent removals; no invented URLs/versions).
- Multi-category tools (e.g., `verilator`, `iverilog`, `git`, `numpy`) have one canonical ID and a `categories` list combining `electronics-tools.json` + `categories.json`.
- Structured catalog & schemas live at:
  - `registry/schema/{tool.schema.json, release.schema.json, installation.schema.json}`
  - `registry/catalog/{tools.json, categories.json, repositories.json, dependencies.json}`
  - `registry/reports/{source-verification.json, compatibility-report.json}`

## 4. Upstream Version Discovery & 14-Day Schedule

- Supports GitHub Releases API, GitLab Releases API, official package sources (PyPI / crates.io / npm / Debian APT metadata), vendor release metadata, and Git tags fallback (`git ls-remote --tags`), with SemVer, CalVer/date-based (`YYYY.MM`), and vendor version comparators plus prerelease filtering.
- Supports timeouts, exponential backoff, `ETag` (`If-None-Match`), `Last-Modified` (`If-Modified-Since`), HTTP 429 rate-limit detection, partial failures, and preservation of prior verified versions on network errors.
- Interval: **14 days (336 hours)** via Debian `cuprum-version-check.timer` + `cuprum-version-check.service` (`OnBootSec=5min`, `OnUnitActiveSec=14d`, `Persistent=true`, `RandomizedDelaySec=30min`) with concurrency lock preventing overlapping runs.

## 5. Startup Notifications & User-Authorized Updates

- Startup evaluation runs non-blockingly against SQLite (`tool_version_state` + `version_discovery_runs`), generating the `CUPRUM UPDATE REPORT` with installed/available versions, overdue/failure/initial-check states, and choices:
  1. Update all eligible tools (interactive plan + explicit confirmation; individual failure isolation)
  2. Inspect individual updates (`cuprum update inspect <tool>`)
  3. Update selected tools (`cuprum update <tool>`)
  4. Remind me later (`defer`)
  5. Ignore these versions (`ignore`)
