# Spec: PR #22 (M0) — Project Identity and Lifecycle

**Track:** `mutation-m0-project-lifecycle_20261221`  
**PR / Branch:** `#22` / `mutation/m0-project-lifecycle` (rebased onto `main`)  
**Request Doc:** `docs/implementation/mutation/m0-project-lifecycle.md`

## Goal
Make immutable project identity, ownership, membership/roles, lifecycle state (`active`, `deleting_pending`, `deleted_tombstone`), isolated namespace paths (`inputs/`, `outputs/`, `metadata/`, `logs/`), and active context switching the mandatory boundary for project-scoped Cuprum work.

## CLI Contract
- `cuprum --project n <project-name>` — create an isolated project atomically (reject invalid/reserved names, traversal, and duplicate names; preserve idempotency/atomicity and roll back filesystem dir if SQLite insert fails).
- `cuprum --project o <project-name>` — open an existing active project and establish active session/user context without leaking another project's data.
- `cuprum --project ls` — list projects visible to the authenticated caller with `project_id`, `name`, `owner`, `role`, `lifecycle_state`, and `active`.
- `cuprum --project d <project-name> [--confirm]` — staged deletion: require explicit `--confirm` confirmation, mark `deleting_pending`, inspect dependent resources (`job_provenance`, `execution_traces`, active `sessions`, or external allocations), refuse unsafe deletion while active jobs/sessions exist (rolling state cleanly back or staying safe), clean owned project files (never silently deleting remote resources), and tombstone metadata (`deleted_tombstone`) while rejecting future reuse/collision of tombstoned project IDs cleanly or isolating deleted state.
- Preserve existing non-project commands (`--activate`, `status`, `doctor`, `projects create|list|get|add-tool`) with explicit `global` default scope when no project is active.

## Required Design & Migration
- Migrate `cuprum_state.sqlite` cleanly to `CURRENT_SCHEMA_VERSION = 13`:
  - Extend `projects` with `owner_user_id`, `lifecycle_state` (`active` | `deleting_pending` | `deleted_tombstone`), `isolation_namespace`, `deleted_at`, and `idempotency_key`.
  - Add `project_memberships` (`project_id`, `principal_id`, `role`, `granted_at`, `revoked_at`) and `project_context` (`os_user_id PRIMARY KEY`, `active_project_id`, `updated_at`).
- Enforce project visibility & authorization checks (`owner` or active member) on open, list, and delete.
- Guarantee zero plaintext secrets/payloads in project metadata.
- Document local vs. connected-service operations clearly in `docs/architecture/project-identity-lifecycle.md`.
