# Update Policy & Explicit User Authorization

Cuprum strictly prohibits unattended tool upgrades.

## Metadata Update vs. Tool Update Separation

| Operation | Modifies `tool_version_state` | Pulls/Builds Images | Modifies `tool_installations` |
|---|---|---|---|
| `cuprum update check` / Timer | Yes | No | Never |
| `cuprum update list` | No (read-only) | No | Never |
| `cuprum update inspect <tool>` | No (read-only) | No | Never |
| `cuprum update <tool> --yes` | Clears `update_available` when caught up | Yes | Yes (if verification succeeds) |
| `cuprum update all --yes` | Clears `update_available` for succeeded tools | Yes (per eligible tool) | Yes (per tool; isolated rollback) |

## Confirmation Gate (`update_all` & `update <tool>`)

- Invoking `cuprum update <tool>` or `cuprum update all` without `--yes` / `--confirm` returns an `UpdatePlan` showing installed versions, available versions, dependency resolution order, compatibility checks, breaking major-version warnings, and excluded/unverified tools — with `executed: false`.
- Passing `--yes` or `--confirm` executes approved updates sequentially.
- `--exclude <id1,id2>` skips excluded tools cleanly.
- `--selected <id1,id2>` restricts batch updates to selected tools.

## Failure Isolation & Prior-Installation Preservation

When a tool update fails during Buildah image construction or verification:
1. The prior working row in `tool_installations` (previous version and container digest) is preserved intact.
2. `tool_update_history` logs `failed_preserved_prior`.
3. Remaining eligible tools in `cuprum update all` continue executing safely without cascading corruption.
