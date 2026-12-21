# Plan: PR #22 (M0) — Project Identity and Lifecycle

- [x] **0. Baseline & Branch Alignment**
  - Rebase `mutation/m0-project-lifecycle` cleanly onto `main` (`e9dd0fe`) preserving `docs/implementation/mutation/m0-project-lifecycle.md`.

- [x] **1. Extend `cuprum-core` SQLite Schema v13 & Authoritative Project Lifecycle Engine**
  - Update `core/rust/crates/cuprum-core/src/migrations.rs` (`CURRENT_SCHEMA_VERSION = 13`) adding ownership, `lifecycle_state` (`active`, `deleting_pending`, `deleted_tombstone`), `isolation_namespace`, `deleted_at`, `project_memberships`, and `project_context` tables with full backward-compatibility for existing v1–v12 projects (backfilling owner & `active` state cleanly).
  - Upgrade `core/rust/crates/cuprum-core/src/projects.rs` & `CuprumCore`:
    - Atomic, idempotency-safe project creation (`create_project_for_actor`) validating names/reserved identifiers (`default`, `global`, `system`, `..`, NUL), creating isolated `<projects_root>/<project_id_slug>` namespaces, recording owner membership, and cleaning up partial directories if transaction commits fail.
    - Isolated project opening (`open_project_for_actor`) setting per-user active project context and validating caller membership + `active` lifecycle state without leaking other projects' data or secrets.
    - Authorized project listing (`list_visible_projects`) filtering out unauthorized and `deleted_tombstone` projects unless requested.
    - Staged project deletion (`delete_project_staged`): requires explicit confirmation (`confirmed: true`), transitions to `deleting_pending`, inspects `job_provenance` / `execution_traces` / external drive links / active sessions for blocking dependencies (refusing unsafe deletion when active workloads exist and reverting `deleting_pending` safely when blocked), cleans local owned files without touching remote resources, and records `deleted_tombstone`.

- [x] **2. Wire Daemon IPC (`ipc-server`) & `cuprum --project` CLI Contract**
  - Add IPC handlers (`project_open`, `project_delete`, `project_active`) and update `project_create` / `project_list` / `project_get` in `ipc-server` enforcing authenticated OS user identity (`peer_uid` / actor) at the daemon boundary.
  - Implement `--project n <name>`, `--project o <name>`, `--project ls`, and `--project d <name> [--confirm]` in `cuprum-cli` (alongside existing `cuprum projects ...` compatibility) and reject invalid `--project` combinations cleanly in parser + tests.

- [x] **3. Add Comprehensive Unit, Integration, Concurrency & Python Verification**
  - Extend `cuprum-core` and `cuprum-cli` tests covering:
    - Parser/help tests for all five `--project` commands and invalid argument combinations.
    - Create, open, list, staged delete (unconfirmed rejected, active workload blocked, confirmed tombstone succeeded), duplicate collisions, cross-user unauthorized access rejection, concurrent creation races, interrupted deletion recovery, zero secret leakage in metadata, and existing non-project command compatibility (`global` scope).
  - Add `tests/test_mutation_m0_projects.py` exercising the compiled `cuprum --project` CLI & daemon IPC end-to-end.

- [x] **4. Add Operational Documentation, Verify & Complete PR #22**
  - Create `docs/architecture/project-identity-lifecycle.md` documenting local SQLite/IPC operations vs. connected-service operations, isolation boundaries, and migration compatibility.
  - Update `conductor/tracks.md` and `plan.md`.
  - Run `cargo fmt --check`, `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`, `cargo test --locked -p cuprum-core -p ipc-server -p cuprum-cli --lib`, `validate_registry.py`, and `pytest`.
  - Mark PR `#22` ready, push `mutation/m0-project-lifecycle`, verify GitHub CI passes 100%, and squash-merge `#22` into `main` before proceeding to PR `#23` (`M1`).
