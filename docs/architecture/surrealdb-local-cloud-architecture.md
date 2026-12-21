# SurrealDB Unified Data Platform: Local-First and Cloud-Connected Architecture

**Status:** Proposed architecture; not implemented or runtime-qualified.  
**Decision:** SurrealDB is the sole database technology for Cuprum's application data. Qdrant and separate graph/document/relational databases are not part of the target architecture.

## 1. Goals

Cuprum uses one multi-model database technology to represent:

- User and project records with relational constraints.
- Tool definitions, versions, schemas and configuration documents.
- Graph relationships between users, projects, tools, capabilities, agents, integrations and executions.
- Vector embeddings and semantic retrieval for project knowledge and agent context.
- Audit, synchronization and operational metadata.

The same SurrealDB query language and Rust SDK contract should be used across local and remote deployment modes. This is a database-platform decision, not a requirement to force every kind of data into graph edges or to treat SurrealDB as three independent database engines.

## 2. Deployment model

### 2.1 Local-first device database

Each Cuprum installation has a local SurrealDB datastore using the embedded Rust SDK and persistent SurrealKV storage, subject to version and platform qualification.

- The Cuprum daemon owns the embedded datastore and is its sole process-level owner.
- CLI clients and local integrations access data through the existing Cuprum daemon and Unix-domain-socket IPC.
- Local projects, tool metadata, graph traversal, local knowledge retrieval and permitted local operations remain usable offline.
- Local paths, hardware inventory, SSH-agent references, machine-specific execution state and private credentials are device-local by default.
- Local database files must be protected by operating-system permissions and an appropriate at-rest protection strategy.

An embedded datastore is application-bound. Do not let multiple independent processes open the same on-disk datastore concurrently. If a separately managed local database server is selected instead, treat it as a distinct deployment profile and connect over an authenticated local endpoint.

### 2.2 Cloud database

A cloud deployment uses a remote SurrealDB instance, either managed SurrealDB Cloud or a qualified self-hosted deployment.

- Cloud access is through an authenticated Cuprum cloud/API service.
- Devices authenticate independently and receive revocable device identities.
- Remote clients do not receive direct access to local database files or an unrestricted database credential.
- Cloud-hosted records represent explicitly shared user and project state.
- Cloud availability is not required for local operations.

### 2.3 One storage interface

Introduce a dedicated `cuprum-storage` crate. It owns the SurrealDB SDK dependency, connection lifecycle, typed repository interfaces, schema migrations, query definitions, transaction boundaries and storage error mapping.

Other crates must not create independent SurrealDB clients, embed arbitrary SurrealQL, or hold database credentials. They use typed domain interfaces exposed by `cuprum-storage`.

The storage interface must support local embedded and remote server connections without leaking deployment-specific details into business logic. Do not claim that local and remote instances are automatically replicated by the SDK.

## 3. Multi-model data ownership

| Domain | SurrealDB model | Representative records / relations |
|---|---|---|
| Identity | Relational records | `user`, `device`, `session` |
| Projects | Relational records | `project`, `membership`, `project_settings` |
| Authorization | Relational records and policy documents | `role`, `grant`, `policy`, `approval`, `quota` |
| Tool catalog | Documents | `tool`, `tool_version`, `tool_schema` |
| Tool graph | Graph relations | `connects_to`, `depends_on`, `provides`, `invokes`, `belongs_to` |
| Agents | Documents and graph relations | `agent`, `agent_config`, `uses_tool` |
| Integrations | Relational metadata and documents | `integration`, `provider_config`, `account_link` |
| Execution | Records and graph relations | `execution`, `invokes`, `produces`, `depends_on` |
| Knowledge | Documents and vector indexes | `knowledge_document`, `knowledge_chunk`, embeddings |
| Audit | Append-oriented records | `audit_event`, actor/target references |
| Synchronization | Durable records | `sync_outbox`, `sync_inbox`, `sync_checkpoint`, tombstones |

### Ownership rules

1. Relational records own identity, membership, ownership, authorization grants and transactional project metadata.
2. Tool schema documents are versioned, immutable once published, and validated before a tool can be invoked.
3. Graph edges represent meaningful relationships and carry typed metadata, provenance and project scope. Do not duplicate all document fields as graph edges.
4. Vector embeddings are derived data. Each vector record identifies its source document, project, schema version, embedding model and content version.
5. Execution history and audit events are append-oriented. Corrections are represented as new events or explicit superseding records, not silent rewrites.
6. Credentials and private keys are not stored as plaintext database fields. Store them in an encrypted OS-backed or dedicated secret store; database records contain references and non-secret metadata only.

## 4. Graph contract

The graph models relationships among users, devices, projects, tools, capabilities, agents, integrations, knowledge and executions.

Illustrative relationships:

- User `owns` Project.
- User `has_device` Device.
- Project `registers` Tool.
- Tool `depends_on` Tool.
- Tool `provides` Capability.
- Agent `uses_tool` Tool.
- Agent `belongs_to` Project.
- Execution `invokes` Tool.
- Execution `produces` Artifact.
- KnowledgeChunk `derived_from` KnowledgeDocument.

Every project-owned node and edge must carry or resolve an authoritative project scope. Queries that traverse relationships must enforce authorization before returning records. Graph traversal is not an authorization mechanism.

## 5. Local presence and cloud access

Cuprum is local-first and cloud-connected, not cloud-dependent.

### Data scopes

| Scope | Examples | Default synchronization |
|---|---|---|
| Device-local | Hardware inventory, local paths, machine settings, local execution details, SSH-agent references | Never |
| User-shared | User profile, preferences, device registrations, non-secret integration metadata | Explicitly enabled |
| Project-shared | Project graph, tool definitions, schemas, agent configuration, approved documentation and knowledge | Explicitly enabled per project |
| Secret material | API keys, OAuth refresh tokens, SSH private keys, signing keys | Never as plaintext; use secret-specific re-enrollment or secure secret-store mechanisms |

A shared project must not implicitly share a device's local paths, environment variables, hardware access or execution authority.

### Cloud access boundary

- All remote access passes through an authenticated API gateway.
- Device identity is distinct from user identity.
- Device registration, revocation and session expiry are first-class operations.
- Each request is authorized against the user, device, project and operation.
- The cloud service must not expose arbitrary SurrealQL or unrestricted database credentials to clients.
- Remote project visibility does not imply permission to execute workloads on another device.
- Local daemon authorization remains authoritative for local hardware and process execution.

## 6. Explicit synchronization engine

SurrealDB's embedded and remote deployment modes do not by themselves define Cuprum's application-level offline synchronization, conflict policy or device authorization. Implement a dedicated `sync-engine`.

### Write path

1. A local domain operation is authorized by the daemon.
2. The local SurrealDB transaction commits the domain change and a durable outbox operation atomically.
3. The sync worker discovers pending operations.
4. When online, it sends authenticated, scoped operations to the cloud sync API.
5. The cloud validates device identity, project membership, schema compatibility, authorization and idempotency.
6. The cloud applies the operation transactionally and returns an acknowledgement.
7. The local outbox marks the operation acknowledged.
8. Remote changes are fetched from a durable cursor/checkpoint and reconciled locally.

### Required guarantees

- Globally unique operation IDs and idempotent application.
- Durable outbox and inbox records.
- Per-entity ordering or explicit causal/version checks.
- Retry with exponential backoff and jitter.
- Durable checkpoints and restart recovery.
- Tombstones for deletion; no silent resurrection.
- Schema-version negotiation and migration handling.
- Provenance including originating device, actor, operation ID and timestamps.
- Explicit handling for rejected, unauthorized and permanently incompatible operations.
- Bounded queues, backpressure and observability.
- No claim of exactly-once delivery; implement at-least-once delivery with idempotent application unless a stronger guarantee is demonstrated.

### Conflict policy

Do not use a universal last-write-wins policy.

| Data | Policy |
|---|---|
| User profile | Field-level merge for explicitly mergeable fields; otherwise surface conflict |
| Project metadata | Optimistic concurrency using record revision/version |
| Tool schemas | Immutable versions; explicit promotion and compatibility validation |
| Tool graph | Validate endpoints, scope and edge constraints; reject invalid merges |
| Credentials | Never synchronize plaintext; use dedicated secure provisioning |
| Execution history | Append-only event ingestion with idempotency |
| Audit history | Append-only, integrity-protected ingestion |
| Device settings | Device-local unless a setting is explicitly declared shareable |
| Knowledge | Versioned source content, model metadata and explicit deletion semantics |

## 7. Vector and knowledge retrieval

Use SurrealDB's native vector indexes and query capabilities. Do not introduce Qdrant or a second vector database.

- Keep embedding generation behind a provider-neutral Rust interface.
- Support local and API-based embedding providers independently of the database deployment mode.
- Store embedding model identifier, model version, dimensions, source version and chunking metadata.
- Validate vector dimensions against the collection/index definition.
- Use project and authorization filters as mandatory retrieval constraints.
- Support hybrid retrieval combining vector similarity, full-text relevance and graph context where qualified.
- Treat embeddings as derived data that can be rebuilt from authorized source documents.
- Do not synchronize local-only knowledge or sensitive content by default.

## 8. Security requirements

- No plaintext credentials, API keys, OAuth refresh tokens or private keys in SurrealDB.
- Encrypt remote connections with TLS and validate certificates.
- Protect local datastore files with restrictive permissions and an at-rest protection strategy.
- Keep database root/system credentials out of CLI output, logs and agent context.
- Enforce authorization in the daemon/API service; database permissions are defense in depth.
- Apply project, user and device scope to every query and synchronization operation.
- Use parameterized, typed query paths; do not expose arbitrary query execution to agents or untrusted clients.
- Audit authorization decisions and mutations.
- Revoke device credentials and terminate associated sessions.
- Fail closed on unknown identity, missing scope, schema mismatch or authorization failure.

## 9. Rust workspace plan

| Component | Responsibility |
|---|---|
| `cuprum-storage` | SurrealDB client, typed repositories, migrations, transactions and query contracts |
| `sync-engine` | Outbox/inbox, checkpoints, retries, reconciliation and conflict handling |
| `device-identity` | Device registration, credentials, revocation and identity lifecycle |
| `cloud-client` | Authenticated cloud API and sync transport |
| `access-control` | User/device/project authorization and policy enforcement |
| `conflict-resolver` | Domain-specific conflict detection and resolution |
| Existing `ipc-server` | Local daemon API; preserve Unix-domain-socket boundary |

These are proposed crate boundaries. Reuse existing crates where appropriate rather than creating duplicate policy or identity systems.

## 10. Delivery milestones

- **S0 — Version and capability qualification:** pin SurrealDB server/Rust SDK versions; verify embedded SurrealKV persistence, remote connectivity, Linux target support, transactions, vector indexes, backup/restore, migrations and licensing.
- **S1 — Storage foundation:** add `cuprum-storage`, typed repositories, schema migrations, connection lifecycle and test fixtures.
- **S2 — Core domain model:** migrate project/user/tool/schema ownership to SurrealDB; establish graph relations and indexes.
- **S3 — Local-first operation:** daemon-owned persistent local datastore, offline tests, backup/restore and recovery.
- **S4 — Cloud identity and gateway:** device registration, revocation, authenticated APIs and project-level authorization.
- **S5 — Synchronization:** durable outbox/inbox, idempotency, checkpoints, retries, tombstones and conflict handling.
- **S6 — Knowledge retrieval:** native vector indexes, embedding provider interface, hybrid retrieval and authorization filtering.
- **S7 — Hardening:** concurrency tests, crash/restart tests, network partition tests, schema upgrade tests, security tests, performance benchmarks and recovery drills.

Do not begin multi-device synchronization before S0–S3 are qualified. Do not claim offline/cloud parity until partition, restart, conflict and authorization tests pass.

## 11. Acceptance criteria

- One SurrealDB technology is used for application persistence; no Qdrant or parallel graph/document/relational database is required.
- Local embedded storage persists across daemon restarts and works without network access.
- Exactly one process owns each embedded on-disk datastore.
- Local CLI clients access storage only through the daemon IPC boundary.
- The same typed storage contracts work with qualified local and remote SurrealDB modes.
- User, project, tool, schema and graph data have explicit ownership and migration definitions.
- Project isolation is tested for relational queries, graph traversal and vector retrieval.
- Tool schema versions are immutable and validated before invocation.
- Sync survives process crashes, duplicate delivery, network loss and restart without silent data loss.
- Conflict policy is tested per data type.
- Device revocation blocks subsequent cloud synchronization and remote access.
- Secrets are absent from database records, sync payloads, logs and agent context.
- Cloud unavailability does not disable permitted local workflows.
- No remote cloud action can execute on a local device without explicit device-side authorization.
- Benchmarks and compatibility results are documented for every supported platform and selected SurrealDB version.

## 12. Explicit non-goals

- Replacing Cuprum's daemon, local IPC or execution-policy enforcement.
- Exposing local SurrealDB ports publicly.
- Treating database connectivity as execution permission.
- Synchronizing all local files, environment variables or secrets.
- Building a custom distributed database or consensus protocol.
- Adding Qdrant, Neo4j, PostgreSQL or another database solely for a model already supported by SurrealDB.
- Claiming automatic replication between independent local and cloud instances.
- Implementing sync before data ownership, authorization and versioning are defined.

## 13. Existing roadmap impact

This architecture supersedes the earlier M2 proposal that retained a separate relational database as the transactional source of truth and introduced a graph persistence abstraction.

M2 must be revised to use SurrealDB as the unified persistence technology. M0 project identity and M1 authorization remain prerequisites and must be mapped onto the SurrealDB schema and transaction model. M3 agent gateway, M5 account integrations, M6 SSH identity and M7 resource-aware execution must consume typed storage and authorization interfaces rather than direct database access.

The existing local scheduler, telemetry and execution state boundaries must be reviewed individually before migration. This document does not assert that those subsystems have already been migrated.

## 14. Version and documentation references

The following official SurrealDB references informed the proposed deployment and SDK boundaries. Version compatibility must be rechecked at implementation time.

- [SurrealDB: What is SurrealDB?](https://surrealdb.com/docs/what-is-surrealdb)
- [SurrealDB Rust SDK](https://surrealdb.com/docs/reference/rust)
- [Embedding SurrealDB in Rust](https://surrealdb.com/docs/reference/rust/embedding)
- [SurrealDB deployment models](https://surrealdb.com/docs/operate/self-hosted/deployment-models)
- [SurrealDB Rust connection model](https://surrealdb.com/docs/reference/rust/concepts/connecting-to-surrealdb)

**Implementation status:** This is an architecture specification and implementation plan only. No runtime integration, migration, synchronization engine, cloud service or production qualification is included in this change.
