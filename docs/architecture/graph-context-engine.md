# Cuprum M2 — Graph-Backed Project Context Engine Architecture

## 1. Backend Evaluation Matrix

| Criteria | Embedded SQLite Property Graph (`SqliteGraphContextStore`) | Neo4j | Memgraph | Apache AGE |
|---|---|---|---|---|
| **Rootless single-node deployment** | Native, zero extra daemon, zero TCP port | Requires JVM server + Bolt TCP service | Requires separate C++ server + Bolt | Requires full PostgreSQL server + extension |
| **Pure-Rust driver & offline readiness** | Direct via existing `rusqlite` | External Bolt driver (`neo4rs`) | External Bolt driver (`rsmgclient`) | PostgreSQL wire driver + Cypher wrapper |
| **Single-file atomic backup / restore** | Built into Cuprum SQLite + SHA-256 export bundle | Separate `neo4j-admin dump` | Separate snapshot pipeline | Full `pg_dump` lifecycle |
| **Licensing & footprint** | Zero extra dependency (existing stack) | GPLv3 Community / Commercial | BSL / Enterprise features | Apache 2.0 (requires Postgres) |
| **Decision** | **Qualified default (`GraphContextBackend`)** | Deferred behind trait for multi-node future | Deferred behind trait for multi-node future | Deferred behind trait |

Because `GraphContextBackend` defines a strict vendor-neutral trait in [graph_context.rs](file:///d:/cuprum/core/rust/crates/cuprum-core/src/graph_context.rs), future external cluster graph engines can be plugged in without breaking relational state or ACL semantics.

## 2. Entity Model (21 Kinds) & Provenance

Schema v15 ([migrations.rs](file:///d:/cuprum/core/rust/crates/cuprum-core/src/migrations.rs)) stores `graph_nodes`, `graph_edges`, and `graph_reconcile_runs` covering all 21 entity kinds:
`project`, `user`, `role`, `repository`, `commit`, `file`, `module`, `dependency`, `tool`, `capability`, `device`, `host`, `container`, `allocation`, `task`, `agent`, `build`, `test`, `artifact`, `decision`, and `event`.

Every node and edge carries:
- `fact_kind` (`Observed` > `Declared` > `Inferred` > `Unknown`) with deterministic conflict resolution.
- `provenance_source`, `provenance_record_id`, `confidence` `[0.0, 1.0]`, `expires_at`, and `tombstoned_at`.
- Secret scrubbing via `security_manager::redact_secrets` + PEM key stripping before persistence or export.

## 3. ACL Isolation & Scale Limits

- Every query, upsert, traversal, export, and import resolves `get_project_for_actor(conn, actor, project)` first.
- Cross-project edges (`from_node.project_id != project_id` or `to_node.project_id != project_id`) fail closed (`GraphContextError::AccessDenied`).
- BFS traversal bounds depth to `[1, 8]` and workspace file reconciliation caps shallow ingest at 512 files per reconcile run to keep per-project index queries responsive (`<5ms–50ms` for ~200–1,000 nodes; tested at 200+ nodes in `m2_graph_context_tests.rs`).
