# Unified Batch Upgrade Validation Report (`cuprum update all`)

**Scope:** Architecture, edition preservation, confirmation gating, topological ordering, OCI snapshot/rollback, and SQLite state integrity for Cuprum's batch upgrade command (`cuprum update all` / `cuprum update all --yes`).

## Implemented Architecture & Guarantees

1. **Interactive Plan + Single Confirmation Prompt (`cuprum-cli`)**:
   - `cuprum update all` (interactive TTY without `--yes`) computes `UpdatePlan`, displays installed version, available version, category, and skipped items, prompts **once** (`[y/N]`), and executes the full eligible plan sequentially if confirmed.
   - Non-interactive invocations without `--yes` / `--confirm` return the plan cleanly with `executed: false`.
   - `cuprum update all --yes` runs all eligible upgrades in one authorized session.
2. **Topological Dependency Ordering (`tool-library::update_discovery`)**:
   - `topological_sort_candidates` orders dependencies before dependent tools (`deps` resolved against the candidate subset) so upstream tool updates land prior to downstream consumers.
3. **Policy Skips & OVITO Edition Preservation (`update_discovery` + `installation_resolver` + SQLite Schema v7)**:
   - Schema v7 (`migrations.rs`) adds `installed_edition TEXT` to `tool_installations` (verified on both fresh and migrated v6 SQLite databases).
   - Batch upgrades preserve `prior_edition` automatically (for `ovito`: upgrading `basic` builds `OVITO_PACKAGE=ovito-basic`; `pro` preserves `ovito-pro` only when valid commercial license state is confirmed).
   - Proprietary non-redistributable vendor installers (`saleae_logic`), unverified tools missing `verification_command`, `--exclude` entries, `--selected` non-members, and active snoozes (`deferred_until > now`) are excluded before execution.
4. **Per-Tool Containerfile Provisioning & `:pre-update` OCI Rollback (`container-manager` + `LiveContainerProvisioner`)**:
   - `resolve_containerfile_for_tool` targets `environments/<category>/tools/<tool_id>.Containerfile` (falling back to the category `Containerfile`), building via `buildah bud --network=host --build-arg TOOL_VERSION=...`.
   - Before upgrading an existing OCI image, `snapshot_image_tag` saves `:pre-update`. If `buildah bud` or offline runtime `verification_command` fails, `restore_image_tag` restores `:pre-update`, `tool_installations` preserves the prior version/edition/digest row, `tool_update_history` records `failed_preserved_prior`, and subsequent eligible tools proceed cleanly.
   - `cuprum-core` / `ipc-server` synchronizes `container_images` and `activity_events` after batch updates (IPC `update_all` timeout raised to `1800s`).

## Verification Evidence

- **Rust Unit & Integration Suites (`tool-library`, `cuprum-cli`, `cuprum-core`, workspace)**:
  - Verified batch topological sorting, `ovito` edition selection/license rejection links (`https://www.ovito.org/sales/`, `https://www.ovito.org/faqs/`), edition preservation across `cuprum update all --yes`, `deferred_until` skipping, proprietary tool skipping, and SQLite prior-state rollback on mocked/failing provisioner errors via `cargo test --workspace`.
  - See latest live WSL2 Debian integration test run (`tests/integration/test_tool_library.py`) and `cargo test` output for exact post-edit execution counts.
