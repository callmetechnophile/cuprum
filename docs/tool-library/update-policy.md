# Update Policy & Explicit User Authorization

Cuprum strictly prohibits unattended tool upgrades.

## Metadata Update vs. Tool Update Separation

| Operation | Modifies `tool_version_state` | Pulls/Builds Images | Modifies `tool_installations` |
|---|---|---|---|
| `cuprum update check` / Timer | Yes | No | Never |
| `cuprum update list` | No (read-only) | No | Never |
| `cuprum update inspect <tool>` | No (read-only) | No | Never |
| `cuprum update <tool> --yes` | Clears `update_available` when caught up | Yes | Yes (if verification succeeds) |
| `cuprum update all` | Read-only plan; single `[y/N]` prompt if interactive | When confirmed | Preserves prior state on failure |
| `cuprum update all --yes` | Clears `update_available` for succeeded tools | Yes (topological order) | Yes (per tool; `:pre-update` snapshot rollback) |

## Confirmation Gate (`update_all` & `update <tool>`)

- Invoking `cuprum update all` interactively prints the unified upgrade plan and prompts **once** (`[y/N]`) before executing all eligible outdated tools sequentially in a single topological run; non-interactive calls without `--yes` / `--confirm` return the plan with `executed: false`.
- Multi-edition tools (such as `ovito`) preserve the recorded `installed_edition` across batch upgrades (enforcing valid commercial license status for `pro`).
- Deferred tools (`deferred_until > now`) and proprietary non-redistributable vendor installers (`saleae_logic`) are automatically skipped cleanly.
- `--exclude <id1,id2>` skips excluded tools cleanly.
- `--selected <id1,id2>` restricts batch updates to selected tools.

## Failure Isolation & Prior-Installation Preservation

When a tool update fails during Buildah image construction or verification:
1. Prior OCI image tags are snapshotted (`snapshot_image_immutable` verifying `image_id`) as `:pre-update` before staging and restored cleanly via `restore_image_tag_for_arch` if the new build, parsed version check, or SQLite commit fails.
2. If `podman tag` fails during rollback, `:pre-update` is preserved intact rather than deleted.
3. The prior working row in `tool_installations` (previous version, edition, `image_id`, `manifest_digest`) is preserved intact.
4. `tool_update_history` logs `failed_preserved_prior`.
5. Remaining eligible tools in `cuprum update all` continue executing safely without cascading corruption.

See [Verification Policy](verification-policy.md) for the full 6-axis verification and SQLite v10 consolidation model.
