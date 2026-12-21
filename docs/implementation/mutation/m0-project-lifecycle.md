# M0 — Project identity and lifecycle

## Objective
Make project identity the mandatory boundary for project-scoped Cuprum work. Every project receives an immutable internal ID, a validated human-readable name, an owner, lifecycle state, and isolated storage/context namespace.

## CLI contract
- `cuprum --project n <project-name>`: create a project; reject invalid names and collisions.
- `cuprum --project o <project-name>`: open an existing project and establish active context.
- `cuprum --project ls`: list projects visible to the authenticated user with ID, owner, and state.
- `cuprum --project d <project-name>`: request deletion; require explicit confirmation and refuse unsafe deletion while active jobs/sessions or dependent resources exist.
- Preserve a path for future archive/restore, but do not add those commands in M0.

## Required design
- Define project ID/name rules, ownership, membership, roles, lifecycle states, and isolation boundaries.
- Persist project metadata transactionally; do not put authoritative lifecycle state only in a graph database.
- Project creation must be atomic and idempotency-safe.
- Opening a project must load its context without leaking another project's data.
- Deletion must be staged: mark pending, inspect dependencies, clean owned resources, then tombstone metadata. Never silently delete remote resources.
- Provide migration and backward-compatibility strategy for existing Cuprum state.

## Acceptance criteria
- CLI help and parser tests cover all five commands and invalid combinations.
- Unit/integration tests cover create/open/list/delete, duplicate names, authorization, concurrent operations, interrupted deletion, and project isolation.
- Existing non-project Cuprum commands remain usable with clearly defined default/global scope.
- No secrets or project payloads are stored in plaintext metadata.
- Documentation states which operations are local and which require a connected service.

## Out of scope
Graph database selection, agent execution, GitHub publishing, SSH, cluster resource scheduling, and multi-agent collaboration.

## Dependencies
None. M0 is the foundation for M1–M7.
