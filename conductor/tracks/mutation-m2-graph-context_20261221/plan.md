# Plan: PR #24 (M2) — Graph-Backed Project Context Engine

- [x] **0. Baseline & Branch Alignment**
  - Squash-merged M1 (`PR #23`) into `main` (`55adeb3`).
  - Rebased `mutation/m2-graph-context` onto `main` preserving `docs/implementation/mutation/m2-graph-context.md`.

- [x] **1. Implement `cuprum-core::graph_context` & SQLite Schema v15**
  - Bump `CURRENT_SCHEMA_VERSION = 15` in `core/rust/crates/cuprum-core/src/migrations.rs` adding `graph_nodes`, `graph_edges`, `graph_reconcile_runs`, and indexes (strict foreign/project scope, tombstone, expiry, provenance `fact_kind`, confidence, secret-redacted metadata).
  - Create `core/rust/crates/cuprum-core/src/graph_context.rs` implementing:
    - `GraphContextBackend` trait + `SqliteGraphContextStore` qualified implementation.
    - All 21 entity kinds (`GraphEntityKind`), typed edges (`GraphEdge`), `FactKind` (`Observed`, `Declared`, `Inferred`, `Unknown`), conflict resolution (observed > declared > inferred > unknown), expiry/staleness filtering, and tombstoning/retention purge.
    - Incremental reconciler ingesting project metadata, associated tools, registry definitions, scheduler executions, and local workspace files safely inside isolated transactions (graph errors never mutate/corrupt relational state).
    - Project-scoped multi-hop BFS traversal + ACL enforcement + export/import bundle with SHA-256 digest verification + secret redaction on properties.
  - Export public types and `CuprumEngine` M2 wrappers cleanly in `cuprum-core/src/lib.rs`.

- [x] **2. Wire IPC (`ipc-server`) & CLI (`cuprum context ...`)**
  - Add IPC RPCs in `ipc-server/src/lib.rs`: `context_reconcile`, `context_query`, `context_traverse`, `context_tombstone`, `context_export`, `context_import`, `context_status`.
  - Add `cuprum context status|reconcile|query|traverse|export|import` subcommand parsing & dispatch in `cuprum-cli/src/lib.rs` (plus `usage_text()` and unit tests).

- [x] **3. Add Tests, Benchmarks & Architecture Decision Record**
  - Add `core/rust/crates/cuprum-core/tests/m2_graph_context_tests.rs` testing: schema v15 migration, all 21 entity kinds, project A vs project B ACL isolation, provenance (`Observed > Declared > Inferred`), staleness/expiry, conflict resolution, tombstoning & purge, backup/export/import integrity, fault isolation (corrupt/unavailable graph store does not corrupt `projects`/`jobs`), and a timed traversal/ingest benchmark.
  - Add `tests/test_mutation_m2_context.py` verifying compiled `cuprum context` CLI + `cuprumd` UDS E2E round-trip.
  - Create `docs/architecture/graph-context-engine.md` documenting backend evaluation (Neo4j vs Memgraph vs Apache AGE vs SQLite property graph), entity/edge schema, ACL model, and benchmark scale limits.

- [x] **4. Verify Locally, Push & Complete PR #24**
  - Update `conductor/tracks.md` and `plan.md`.
  - Run `cargo fmt --check`, `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`, `cargo test --locked -p cuprum-core -p ipc-server -p cuprum-cli --lib`, `validate_registry.py`, and `pytest`.
  - Mark PR `#24` ready, push `mutation/m2-graph-context`, verify 15/15 GitHub CI checks pass, and squash-merge `#24` into `main` before proceeding to PR `#25` (`M3`).
