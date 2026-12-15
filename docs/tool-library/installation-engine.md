# On-Demand Installation Engine & Reuse Policy

The `installation_resolver` module installs only the requested engineering tool and its direct runtime dependencies on demand, never pre-installing all tools in a category.

## CLI Surface

```bash
cuprum library list
cuprum library search yosys
cuprum library categories
cuprum library inspect yosys

cuprum tool list
cuprum tool status yosys
cuprum tool install yosys [--execute] [--project <name>]
cuprum tool install ovito --edition basic [--execute]
cuprum tool install ovito --edition pro --has-license [--execute]
```

## Reuse-Before-Download Decision Flow

Before building any container image:
1. Resolve canonical tool ID (`ToolCatalog::get_tool`) and dependencies (`resolve_tool_dependencies`).
2. Assess host compatibility (kernel capabilities, `libc` compatibility, Tier 1/Tier 2 Linux support, host architecture `amd64`/`arm64`, verification status).
3. Query `tool_installations` in SQLite and inspect local Podman images via `ContainerManager::inspect_local_images()`.
4. Compare installed version and SHA-256 image digest.
5. **If verified and matching**: Return `InstallAction::ReusedExisting` immediately with zero redundant downloads or builds (associating the optional `--project` metadata cleanly).
6. **If missing or outdated**: Return `InstallAction::InstallRequired` / `UpdateAvailable` as a plan until `--execute` / `--confirm` authorizes `LiveContainerProvisioner` to resolve per-tool Containerfiles (`environments/<category>/tools/<tool_id>.Containerfile` with fallback to category `Containerfile`), build via Buildah (`--network=host`), execute `verification_command`, record `installed_edition` + verified SHA-256 image digest in SQLite, and record an audit entry in `tool_update_history`.
7. **Edition & proprietary gates**: Multi-edition tools such as `ovito` require explicit edition selection (`basic` default MIT vs `pro` commercial requiring `--has-license` confirmation, or surfacing `https://www.ovito.org/sales/` and `https://www.ovito.org/faqs/` when declined). Proprietary non-redistributable tools (`saleae_logic`) are never bundled or built automatically.
