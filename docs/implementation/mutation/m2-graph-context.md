# M2 — Graph-backed project context engine

## Objective
Provide a persistent, queryable relationship graph that lets agents and Cuprum tools retrieve project context consistently, with provenance and access control.

## Architecture
Use a graph persistence abstraction; do not hard-code a vendor before evaluating Neo4j, Memgraph and Apache AGE against deployment, licensing, operational, backup, query and Rust-client requirements.

The graph is not the system of record for every data type:
- Graph DB: entities, typed relationships, dependency edges, provenance pointers and context indexes.
- Relational DB: transactional project metadata, job lifecycle, account metadata and authoritative state.
- Object/file storage: source files, logs, artifacts and large payloads.
- Secret store: encrypted credentials and private keys.
- Optional vector index: semantic retrieval, never authoritative identity or authorization.

## Required graph model
Project, user, role, repository, commit, file, module, dependency, tool, capability, device, host, container, allocation, task, agent, build, test, artifact, decision and event.
Relationships must be typed, scoped, versioned where necessary and carry source/provenance, timestamps and confidence where applicable.

## Required behavior
- Stable IDs and schema versioning.
- Project-scoped traversal and ACL filtering before context is returned.
- Incremental ingestion and reconciliation from repository, registry, device, job and tool sources.
- Provenance links to source records; distinguish observed, declared, inferred and unknown facts.
- Staleness/expiry and conflict resolution rules.
- Consistent deletion/tombstoning and retention policies.
- Export/import and backup/restore.
- Graph outages must not corrupt authoritative transactional state.

## Acceptance criteria
- Backend interface and at least one qualified adapter.
- Schema and migration tests; traversal, ACL, provenance, reconciliation and backup/restore tests.
- Benchmark representative graph queries and document scale limits.
- Demonstrate that project A cannot retrieve project B nodes or edges.

## Out of scope
Storing every byte/log in graph nodes, selecting vector search as source of truth, and granting agents direct database credentials.
