# Canonical Tool Registry & JSON Schemas

Cuprum maintains structured, schema-validated registry manifests under `registry/` alongside authoritative SQLite tables (`schema_migrations` version `4`).

## Schemas (JSON Schema Draft 2020-12)

- `registry/schema/tool.schema.json`: Canonical deduplicated engineering tool record (multi-category associations in `categories[]`, single canonical `id`).
- `registry/schema/release.schema.json`: Upstream version-discovery snapshot and verification metadata (`installed_version`, `latest_available_version`, `last_checked_at`, `last_successful_check_at`, `update_available`, `installation_changed: false`).
- `registry/schema/installation.schema.json`: Local installation state record (`install_state`, `container_image`, `container_digest`, `project_associations`).

## Catalog Manifests

Generated deterministically from `registry/data/` by `registry/validation/export_tool_catalog.py`:

- `registry/catalog/tools.json`: 138 unique canonical tool records across 11 engineering categories (excluding externally managed `ANSYS` and `COMSOL`). Multi-category tools such as `verilator`, `iverilog`, and `git` have one canonical `id` and list all applicable category IDs.
- `registry/catalog/categories.json`: The 11 categories mapped to category container images (`cuprum-tcad`, `cuprum-icdesign`, `cuprum-fpga`, etc.).
- `registry/catalog/repositories.json`: Per-tool upstream discovery adapter selection (`github_releases`, `gitlab_releases`, `package_metadata`, `vendor_metadata`, `git_tags`, `none`) and prerelease policy.
- `registry/catalog/dependencies.json`: Directed tool dependency graph.

## Authoritative SQLite Tables (Schema v4)

- `tool_installations`: Authoritative local installed version, approved version, container image, and digest.
- `tool_version_state`: Latest discovered upstream version, HTTP conditional validators (`etag`, `last_modified`), `update_available`, `check_status`, `ignored_version`, and `deferred_until`.
- `version_discovery_runs`: Run history log of discovery cycles (`timer`, `manual`, `systemd-timer`).
- `tool_update_history`: Audit trail of confirmed tool installations and upgrades (including `failed_preserved_prior`).
