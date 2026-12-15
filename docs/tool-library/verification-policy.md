# Tool Verification & Update Integrity Policy

Cuprum enforces strict **evidence-based verification** before recording any tool as `installed` or `reused`.

## 1. Six Verification Axes (`VerificationAxes`)

Every installed tool persists structured JSON across six verification axes in `tool_installations.verification_status_json` (`cuprum_state.sqlite` v10):

1. `source`: Upstream source trust (`official_upstream` / catalog provenance).
2. `install`: Transactional staged container build & immutable snapshot state (`verified`).
3. `version`: Real version extracted from `verification_command` output via `extract_version_from_probe_output` and checked against the requested version (`version_matches_target`, or `version_unparsed_non_empty` / `version_mismatch` rejected on pinned installs).
4. `runtime`: Rootless Podman/container execution verified (`verified_in_container`).
5. `hardware`: GPU/GUI/USB capability compatibility evaluated (`compatible` / `checked_per_host`).
6. `compat`: Host platform & `ArchitecturePreflightGate` passed.

## 2. Prohibited Shortcuts

- **No Synthetic Defaults**: Cuprum never writes `installed_version = "latest"` or `"installed"` on empty/failed probes, and never falls back to raw string equality when version comparison yields an ambiguous `Inconclusive`.
- **No Unverified Reuse**: An installation row whose `reconcile_needed == true`, `verified_at.is_none()`, or whose `image_id`/`image_digest` is synthetic (`"local-built"`, `"local-untagged"`) or mismatched against local Podman inspection is refused for reuse (`InstallAction::InstallRequired`).
- **Edition & License Gate**: Commercial editions (such as `ovito --edition pro`) enforce `requires_license` consistently in both interactive install (`install_tool_with_options`) and batch update execution (`execute_plan`).

## 3. SQLite v10 Non-Destructive Consolidation

On upgrade from schema v9 to v10 (`cuprum-core/src/migrations.rs`):
- Legacy `cuprum.sqlite::installed_tools` rows not present in `cuprum_state.sqlite::tool_installations` are migrated non-destructively with `install_state = 'reconcile_needed'` and `reconcile_needed = 1`.
- Existing synthetic digests (`"local-built"`, `"local-untagged"`) are nulled out and flagged `reconcile_needed = 1` without dropping version history or user project associations.
- Real runtime updates happen exclusively in `tool_installations` (`version-discovery-engine` remains read-only on `tool_version_state`).
