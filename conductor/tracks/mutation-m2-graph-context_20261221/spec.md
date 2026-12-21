# Spec: PR #24 (M2) — Graph-Backed Project Context Engine

## Source Contract
- `docs/implementation/mutation/m2-graph-context.md`
- Authoritative Rust core (`cuprum-core`), schema v15 SQLite property-graph store, `ipc-server`, and CLI (`cuprum context ...`).

## Requirements
1. **Graph Backend Evaluation & Persistence Abstraction**
   - Evaluate Neo4j, Memgraph, Apache AGE, and embedded SQLite property-graph adapter against Cuprum's single-node rootless Debian deployment, licensing, operational simplicity, backup/restore, query expressive power, and pure-Rust driver requirements (`docs/architecture/graph-context-engine.md`).
   - Define a vendor-neutral `GraphContextBackend` trait and qualify `SqliteGraphContextStore` (SQLite schema v15) as the default embedded zero-daemon adapter so graph indexing never breaks offline workstations or leaks direct DB credentials.
2. **Graph Model & Provenance**
   - Support all 21 entity kinds (`project`, `user`, `role`, `repository`, `commit`, `file`, `module`, `dependency`, `tool`, `capability`, `device`, `host`, `container`, `allocation`, `task`, `agent`, `build`, `test`, `artifact`, `decision`, `event`) and typed versioned edges (`depends_on`, `uses_tool`, `belongs_to`, `produced`, `ran_on`, `approved_by`, etc.).
   - Require `fact_kind` (`observed`, `declared`, `inferred`, `unknown`), source provenance URI/record ID, confidence `[0.0, 1.0]`, timestamps, `expires_at` staleness, `tombstoned_at`, and `project_id` ACL scope on every node/edge.
3. **Project Isolation, Reconciliation, Backup & Resilience**
   - Enforce strict caller + `project_id` ACL filtering BEFORE any node, edge, or traversal result leaves `cuprum-core`; project A cannot retrieve project B nodes/edges even under wildcard/depth traversal.
   - Incremental reconciliation from `projects`, `project_tools`, `registry`, `scheduler_jobs`, and `repository` workspace trees without corrupting authoritative SQLite relational tables if graph operations fail.
   - Deterministic export/import JSON bundle with SHA-256 verification and retention/tombstone purging.
   - Benchmark representative multi-hop traversal and ingest queries and document scale limits.
