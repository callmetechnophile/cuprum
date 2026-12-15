# Cuprum Inbuilt Engineering Tool Library Architecture

Cuprum embeds a curated 11-category electronics engineering Tool Access Library natively inside the authoritative Rust control plane.

## Module Ownership & Separation

All library management, dependency resolution, version discovery, update confirmation, and installation verification run exclusively in Rust:

```text
cuprum CLI / ipc-server (cuprumd)
         |
         v
    cuprum-core
    +--------------------------------------+
    |                                      |
    v                                      v
tool-library                    version-discovery-engine
  |-- catalog (137 canonical tools)   |-- repository_client (GitHub/GitLab/Conda/Git tags)
  |-- compatibility                   |-- version_resolver (SemVer/CalVer/Vendor)
  |-- installation_resolver --------> |-- release_checker (ETag/Last-Modified/429)
  |-- update_discovery                |-- discovery_store (SQLite tool_version_state)
  |-- notifications                   +-- scheduler (14-day / 336h + file lock)
```

Python remains strictly confined to external cloud integrations (`adapters/external_adapter.py`, Google Drive v3, and Google Colab CLI).

## Strict Metadata-Only Enforcement

`version-discovery-engine` has **no crate dependency** on `container-manager`, `scheduler-engine`, or `execution-policy`. Even at the Rust compiler/crate-graph boundary, scheduled or manual `cuprum update check` operations cannot pull container images, build layers with Buildah, or modify `tool_installations` in SQLite.

- **Workflow A (`version-discovery-engine`)**: Reads `repositories.json` -> queries official upstream release APIs -> updates `tool_version_state` & `version_discovery_runs` only (`installation_changed: false`).
- **Workflow B (`tool-library::update_discovery`)**: Reads SQLite + compatibility + dependency graph -> constructs an explicit `UpdatePlan` -> requires explicit user confirmation -> invokes staged Buildah/Podman per tool (`:staging-<uuid>`) -> verifies real probe command & parsed version -> promotes image atomically & commits SQLite v10 (`tool_installations` & `tool_update_history`, preserving prior working installations on failure). See [Verification Policy](verification-policy.md).
