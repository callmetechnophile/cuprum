# Cuprum Tool Access Library & 14-Day Discovery Audit

**Scope**: `registry/` JSON manifests/schemas/scripts, `tool-library` crate, and `version-discovery-engine` crate.

---

## 1. Tool Catalogue & Metadata Quality

- **Verified Baseline**:
  - `138` canonical unique tools across `11` categories (`141` category associations; shared tools `verilator`, `iverilog`, `git` correctly deduplicated to single IDs).
  - External proprietary suites `ANSYS` and `COMSOL` properly excluded from installation catalog.
  - Source Verification State (`registry/data/source-verification.json`): `0` verified, `130` `partially_verified`, `8` `requires_validation`.
  - Version & Size Fields: All `138` entries still contain `null` for `latest_stable`, `installed_version`, and container/install size estimates.

### Findings on Catalogue Generation & Schema Mapping
1. **[HIGH] Proprietary Restriction Stripped During Catalog Export**: `registry/data/electronics-tools.json` marks `ovito`, `saleae_logic`, and `vscode_server` as non-redistributable, but [export_tool_catalog.py](file:///d:/cuprum/registry/validation/export_tool_catalog.py#L85-L123) and [tool_metadata.rs](file:///d:/cuprum/core/rust/crates/tool-library/src/tool_metadata.rs#L14-L26) omit `proprietary_restrictions`, letting `library_tool_install` bypass `ProprietaryRedistributionBlocked`.
2. **[HIGH] Five Tools Map to `DiscoveryAdapterKind::None`**: Not 1, but `5` tools fail discovery adapter resolution in `tool_metadata.rs:102-109` — `python_sci_stack` (emits `"pypi"` plus space-containing URL `https://pypi.org/project/numpy scipy sympy matplotlib pandas/`) and `4` tools (`arm_gnu_toolchain`, `make`, `texlive`, `sqlite`) emitting `"debian_apt"` instead of `"package_metadata"` in `export_tool_catalog.py:24-27`.
3. **[HIGH] `"debian-trixie"` Fallback Blocks Future Comparisons (`NEW-03`)**: Installing any tool whose `latest_stable` is `null` records `installed_version = "debian-trixie"` ([installer.rs](file:///d:/cuprum/core/rust/crates/cuprum-core/src/installer.rs#L282), [installation_resolver.rs](file:///d:/cuprum/core/rust/crates/tool-library/src/installation_resolver.rs#L134)), causing subsequent `compare_versions("debian-trixie", "<semver>")` calls to return `Inconclusive`.
4. **[MEDIUM] Compound Package Strings & Mercurial URL Mismatch**: `export_tool_catalog.py:80` corrupts `45` compound `package_name` lists, and `gnu_octave` (`https://hg.octave.org/octave`, Mercurial) is tagged as `git_tags`.
5. **[LOW] Inflated Coverage Metric in `verification-report.json`**: [generate_verification_report.py](file:///d:/cuprum/registry/validation/generate_verification_report.py#L98-L104) uses case-insensitive substring grep across comments and generic words (`"git"`, `"rust"`).

---

## 2. 14-Day Version Discovery & Update Notification Engine

### Verified Positives
- **Strict Metadata-Only Invariant Confirmed**: `version-discovery-engine` has **zero** crate dependencies on `container-manager`, `scheduler-engine`, or `execution-policy`. Scheduled timer runs (`cuprum-version-check.timer`, `14d` / `Persistent=true`) mutate only `tool_version_state` and `version_discovery_runs` in SQLite.
- Failed network polls do not overwrite previously cached verified `latest_available_version` values with `null`.

### Verified Discovery & Update Defects
1. **[CRITICAL] 15-Second IPC Timeout Aborts Discovery & Updates (`D-02`)**: `DEFAULT_REQUEST_TIMEOUT_MS = 15_000` in `ipc-server` aborts blocking `update check` (polling 138 tools), `tool install`, and `update all` RPCs while starving the Tokio mutex.
2. **[HIGH] Unauthenticated GitHub Rate-Limit Exhaustion**: `116` of `138` tools query GitHub Releases/tags without default authentication credentials, exceeding GitHub's `60 req/hr` unauthenticated IP quota during a full sweep.
3. **[HIGH] `update_execute_all` Coarse Rebuilds Without Version Passing**: Loops `buildah bud` once per outdated tool against shared category `:latest` tags without passing target `available_version` or executing `verification_command`.
4. **[HIGH] Wrong SQLite Column Query (`D-10`)**: [discovery_store.rs](file:///d:/cuprum/core/rust/crates/cuprum-core/src/discovery_store.rs#L94) queries nonexistent column `version` on `installed_tools` (`installed_version`).
5. **[HIGH] Non-Recovering `version-discovery.lock` (`D-10`)**: Crash during check leaves stale lock file permanently blocking subsequent timer triggers (no PID liveness check).
6. **[MEDIUM] CalVer Comparison Inconsistency & Duplicate Vendor Fetch**: [version_resolver.rs](file:///d:/cuprum/core/rust/crates/version-discovery-engine/src/version_resolver.rs#L173-L233) evaluates `"2025.09.10"` (`[2025, 9, 10]`) as less than `"20250910"` (`[20250910]`); `VendorMetadata` calls `fetch_package_release` twice ([release_checker.rs](file:///d:/cuprum/core/rust/crates/version-discovery-engine/src/release_checker.rs#L206-L213)).
7. **[MEDIUM] Startup Notification Suppression Bug (`NEW-05`)**: [cuprum-cli/src/main.rs](file:///d:/cuprum/core/rust/crates/cuprum-cli/src/main.rs#L14) requires `--banner` to print output even on explicit `cuprum notifications`.
