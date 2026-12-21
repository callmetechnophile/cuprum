# Project Identity and Lifecycle (`M0`)

**Status:** Implemented (`M0`)  
**Specification:** `docs/implementation/mutation/m0-project-lifecycle.md`  
**Authoritative Storage:** `cuprum_state.sqlite` (Schema v13, `core/rust/crates/cuprum-core/src/projects.rs`)

## 1. Identity, Ownership & Isolation Model

- Every project receives an immutable UUID (`project_id`), validated ASCII slug `name` (rejecting reserved tokens `global`/`default`/`system`, `..` traversal, and duplicates), `owner_user_id`, `lifecycle_state` (`active`, `deleting_pending`, `deleted_tombstone`), and an isolated directory namespace `<projects_root>/proj-<project_id>/` (`inputs/`, `outputs/`, `metadata/`, `logs/`, `0700` permissions on Unix).
- Membership and roles (`owner`, `maintainer`, `viewer`) are persisted in `project_memberships`. Callers cannot list, inspect, open, or delete projects outside their active memberships.
- Active context per user is stored in `project_context` (`global` scope when unset). Opening project `A` sets active context without exposing files or metadata of project `B`.
- Project metadata rejects plaintext secret payloads (OAuth tokens, API keys, PEM keys).

## 2. Staged Deletion Semantics

`cuprum --project d <project-name> [--confirm]`:
1. Requires explicit confirmation (`--confirm`) and `owner` role.
2. Marks `lifecycle_state = 'deleting_pending'` (safely resumable if interrupted).
3. Inspects `project_resources` for active local jobs/sessions; reverts cleanly to `active` and blocks deletion if active local workloads remain.
4. Removes ONLY the local project namespace directory inside `<projects_root>`, preserving external/remote references (`is_remote = 1`) untouched.
5. Clears active `project_context` pointers and transitions metadata to `deleted_tombstone`.

## 3. Local Daemon vs. Connected Service Operations

- **Local operations (`cuprumd` + `cuprum_state.sqlite`):** `cuprum --project n|o|ls|d|active`, membership enforcement, local workspace creation/cleanup, and tombstone persistence operate purely locally over Unix-domain socket IPC.
- **Connected services (Drive/Colab/OpenPBS/GitHub):** Never deleted silently during local project deletion; external resource unlinking/deletion remains governed by M1 policy and explicit integration workflows (M5/M7).
