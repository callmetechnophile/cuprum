//! M2 — Project-scoped, provenance-tracked Graph Context Engine.
//!
//! Architecture decision (`docs/architecture/graph-context-engine.md`):
//! - Exposes a vendor-neutral [`GraphContextBackend`] trait so external backends
//!   (Neo4j, Memgraph, Apache AGE) can plug in without changing domain logic.
//! - Qualifies [`SqliteGraphContextStore`] (SQLite schema v15) as the embedded,
//!   zero-daemon default backend for single-node rootless Linux workstations.
//! - Graph errors or unavailability never mutate or corrupt authoritative
//!   relational metadata (`projects`, `scheduler_jobs`, `mutation_policy_state`).

use crate::projects::{get_active_project_for_actor, get_project_for_actor, ProjectRecord};
use crate::WorkspaceLayoutConfig;
use jiff::Timestamp;
use registry_engine::RegistryStore;
use rusqlite::{params, Connection, OptionalExtension};
use security_manager::redact_secrets;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashSet, VecDeque};
use std::time::Instant;
use thiserror::Error;
use uuid::Uuid;

pub const GRAPH_SCHEMA_VERSION: u64 = 1;
const MAX_WORKSPACE_FILE_INGEST: usize = 512;

#[derive(Debug, Error)]
pub enum GraphContextError {
    #[error("SQLite error in graph context engine: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("JSON serialization error in graph context engine: {0}")]
    Json(#[from] serde_json::Error),
    #[error("access denied or project unavailable `{0}`: {1}")]
    AccessDenied(String, String),
    #[error("invalid graph entity or input: {0}")]
    InvalidInput(String),
    #[error("graph integrity or checksum error: {0}")]
    IntegrityFailed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GraphEntityKind {
    Project,
    User,
    Role,
    Repository,
    Commit,
    File,
    Module,
    Dependency,
    Tool,
    Capability,
    Device,
    Host,
    Container,
    Allocation,
    Task,
    Agent,
    Build,
    Test,
    Artifact,
    Decision,
    Event,
}

impl GraphEntityKind {
    #[must_use]
    pub const fn all() -> &'static [Self] {
        &[
            Self::Project,
            Self::User,
            Self::Role,
            Self::Repository,
            Self::Commit,
            Self::File,
            Self::Module,
            Self::Dependency,
            Self::Tool,
            Self::Capability,
            Self::Device,
            Self::Host,
            Self::Container,
            Self::Allocation,
            Self::Task,
            Self::Agent,
            Self::Build,
            Self::Test,
            Self::Artifact,
            Self::Decision,
            Self::Event,
        ]
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::User => "user",
            Self::Role => "role",
            Self::Repository => "repository",
            Self::Commit => "commit",
            Self::File => "file",
            Self::Module => "module",
            Self::Dependency => "dependency",
            Self::Tool => "tool",
            Self::Capability => "capability",
            Self::Device => "device",
            Self::Host => "host",
            Self::Container => "container",
            Self::Allocation => "allocation",
            Self::Task => "task",
            Self::Agent => "agent",
            Self::Build => "build",
            Self::Test => "test",
            Self::Artifact => "artifact",
            Self::Decision => "decision",
            Self::Event => "event",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, GraphContextError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "project" => Ok(Self::Project),
            "user" => Ok(Self::User),
            "role" => Ok(Self::Role),
            "repository" => Ok(Self::Repository),
            "commit" => Ok(Self::Commit),
            "file" => Ok(Self::File),
            "module" => Ok(Self::Module),
            "dependency" => Ok(Self::Dependency),
            "tool" => Ok(Self::Tool),
            "capability" => Ok(Self::Capability),
            "device" => Ok(Self::Device),
            "host" => Ok(Self::Host),
            "container" => Ok(Self::Container),
            "allocation" => Ok(Self::Allocation),
            "task" => Ok(Self::Task),
            "agent" => Ok(Self::Agent),
            "build" => Ok(Self::Build),
            "test" => Ok(Self::Test),
            "artifact" => Ok(Self::Artifact),
            "decision" => Ok(Self::Decision),
            "event" => Ok(Self::Event),
            other => Err(GraphContextError::InvalidInput(format!(
                "unsupported entity_kind `{other}`"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FactKind {
    Unknown = 0,
    Inferred = 1,
    Declared = 2,
    Observed = 3,
}

impl FactKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Inferred => "inferred",
            Self::Declared => "declared",
            Self::Observed => "observed",
        }
    }

    #[must_use]
    pub const fn rank(self) -> u8 {
        match self {
            Self::Unknown => 0,
            Self::Inferred => 1,
            Self::Declared => 2,
            Self::Observed => 3,
        }
    }

    pub fn parse(raw: &str) -> Result<Self, GraphContextError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "unknown" => Ok(Self::Unknown),
            "inferred" => Ok(Self::Inferred),
            "declared" => Ok(Self::Declared),
            "observed" => Ok(Self::Observed),
            other => Err(GraphContextError::InvalidInput(format!(
                "unsupported fact_kind `{other}`"
            ))),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphNodeRecord {
    pub node_id: String,
    pub project_id: String,
    pub entity_kind: GraphEntityKind,
    pub external_key: String,
    pub label: String,
    pub fact_kind: FactKind,
    pub provenance_source: String,
    pub provenance_record_id: String,
    pub confidence: f64,
    pub properties: serde_json::Value,
    pub schema_version: u64,
    pub expires_at: Option<String>,
    pub tombstoned_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphEdgeRecord {
    pub edge_id: String,
    pub project_id: String,
    pub from_node_id: String,
    pub to_node_id: String,
    pub rel_type: String,
    pub edge_version: u64,
    pub fact_kind: FactKind,
    pub provenance_source: String,
    pub provenance_record_id: String,
    pub confidence: f64,
    pub properties: serde_json::Value,
    pub expires_at: Option<String>,
    pub tombstoned_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone)]
pub struct UpsertGraphNodeInput<'a> {
    pub entity_kind: GraphEntityKind,
    pub external_key: &'a str,
    pub label: &'a str,
    pub fact_kind: FactKind,
    pub provenance_source: &'a str,
    pub provenance_record_id: &'a str,
    pub confidence: f64,
    pub properties: serde_json::Value,
    pub expires_at: Option<&'a str>,
}

#[derive(Debug, Clone)]
pub struct UpsertGraphEdgeInput<'a> {
    pub from_node_id: &'a str,
    pub to_node_id: &'a str,
    pub rel_type: &'a str,
    pub edge_version: u64,
    pub fact_kind: FactKind,
    pub provenance_source: &'a str,
    pub provenance_record_id: &'a str,
    pub confidence: f64,
    pub properties: serde_json::Value,
    pub expires_at: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConflictOutcome {
    Inserted,
    Updated,
    PreservedHigherRank,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphTraversalResult {
    pub project_id: String,
    pub root_node_id: String,
    pub max_depth: usize,
    pub nodes: Vec<GraphNodeRecord>,
    pub edges: Vec<GraphEdgeRecord>,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphReconcileReport {
    pub run_id: String,
    pub project_id: String,
    pub nodes_upserted: u64,
    pub edges_upserted: u64,
    pub conflicts_resolved: u64,
    pub stale_pruned: u64,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphContextStatus {
    pub backend: String,
    pub schema_version: u64,
    pub project_id: String,
    pub project_name: String,
    pub active_nodes: u64,
    pub active_edges: u64,
    pub tombstoned_nodes: u64,
    pub stale_nodes: u64,
    pub last_reconcile_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphExportBundle {
    pub format_version: u64,
    pub backend: String,
    pub project_id: String,
    pub exported_at: String,
    pub sha256: String,
    pub nodes: Vec<GraphNodeRecord>,
    pub edges: Vec<GraphEdgeRecord>,
}

/// Vendor-neutral graph persistence interface evaluated in `docs/architecture/graph-context-engine.md`.
pub trait GraphContextBackend {
    fn backend_name(&self) -> &'static str;

    fn upsert_node(
        &self,
        actor: &str,
        project_name_or_id: &str,
        input: &UpsertGraphNodeInput<'_>,
    ) -> Result<(GraphNodeRecord, ConflictOutcome), GraphContextError>;

    fn upsert_edge(
        &self,
        actor: &str,
        project_name_or_id: &str,
        input: &UpsertGraphEdgeInput<'_>,
    ) -> Result<(GraphEdgeRecord, ConflictOutcome), GraphContextError>;

    fn query_nodes(
        &self,
        actor: &str,
        project_name_or_id: Option<&str>,
        entity_kind: Option<GraphEntityKind>,
        label_contains: Option<&str>,
        include_stale: bool,
        limit: usize,
    ) -> Result<Vec<GraphNodeRecord>, GraphContextError>;

    fn traverse(
        &self,
        actor: &str,
        project_name_or_id: Option<&str>,
        start_node_id: &str,
        max_depth: usize,
        rel_type_filter: Option<&str>,
    ) -> Result<GraphTraversalResult, GraphContextError>;

    fn tombstone_node(
        &self,
        actor: &str,
        project_name_or_id: &str,
        node_id: &str,
    ) -> Result<(), GraphContextError>;

    fn purge_expired_and_tombstoned(
        &self,
        actor: &str,
        project_name_or_id: &str,
    ) -> Result<u64, GraphContextError>;
}

fn scrub_str(raw: &str) -> String {
    let mut cleaned = String::new();
    let mut in_pem = false;
    for line in raw.lines() {
        if line.contains("BEGIN ") && line.contains("PRIVATE KEY") {
            cleaned.push_str("[REDACTED_PRIVATE_KEY]\n");
            if !(line.contains("END ") && line.contains("PRIVATE KEY")) {
                in_pem = true;
            }
            continue;
        }
        if in_pem {
            if line.contains("END ") && line.contains("PRIVATE KEY") {
                in_pem = false;
            }
            continue;
        }
        cleaned.push_str(&redact_secrets(line));
        cleaned.push('\n');
    }
    if !raw.ends_with('\n') && cleaned.ends_with('\n') {
        cleaned.pop();
    }
    cleaned
}

fn scrub_json(val: &serde_json::Value) -> serde_json::Value {
    match val {
        serde_json::Value::String(s) => serde_json::Value::String(scrub_str(s)),
        serde_json::Value::Array(arr) => {
            serde_json::Value::Array(arr.iter().map(scrub_json).collect())
        }
        serde_json::Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (k, v) in map {
                let lower = k.to_ascii_lowercase();
                if lower.contains("secret")
                    || lower.contains("token")
                    || lower.contains("password")
                    || lower.contains("api_key")
                    || lower.contains("private_key")
                {
                    out.insert(k.clone(), serde_json::Value::String("[REDACTED]".into()));
                } else {
                    out.insert(k.clone(), scrub_json(v));
                }
            }
            serde_json::Value::Object(out)
        }
        other => other.clone(),
    }
}

fn resolve_authorized_project(
    conn: &Connection,
    actor: &str,
    project_name_or_id: Option<&str>,
) -> Result<ProjectRecord, GraphContextError> {
    if actor.trim().is_empty() {
        return Err(GraphContextError::AccessDenied(
            "<empty>".into(),
            "actor identity is required".into(),
        ));
    }
    match project_name_or_id {
        Some(target) => get_project_for_actor(conn, actor, target)
            .map_err(|e| GraphContextError::AccessDenied(target.into(), e.to_string()))?
            .ok_or_else(|| {
                GraphContextError::AccessDenied(
                    target.into(),
                    "project not found or caller lacks ACL membership".into(),
                )
            }),
        None => get_active_project_for_actor(conn, actor)
            .map_err(|e| GraphContextError::AccessDenied("active".into(), e.to_string()))?
            .ok_or_else(|| {
                GraphContextError::AccessDenied(
                    "active".into(),
                    "no active project selected for caller".into(),
                )
            }),
    }
}

fn deterministic_node_id(project_id: &str, kind: GraphEntityKind, external_key: &str) -> String {
    let mut h = Sha256::new();
    h.update(project_id.as_bytes());
    h.update(b":");
    h.update(kind.as_str().as_bytes());
    h.update(b":");
    h.update(external_key.as_bytes());
    let digest = hpc_contracts::encode_lower_hex(&h.finalize());
    format!("gn_{}", &digest[..24])
}

fn deterministic_edge_id(
    project_id: &str,
    from_node_id: &str,
    to_node_id: &str,
    rel_type: &str,
    edge_version: u64,
) -> String {
    let mut h = Sha256::new();
    h.update(project_id.as_bytes());
    h.update(b":");
    h.update(from_node_id.as_bytes());
    h.update(b"->");
    h.update(to_node_id.as_bytes());
    h.update(b":");
    h.update(rel_type.as_bytes());
    h.update(b":v");
    h.update(edge_version.to_string().as_bytes());
    let digest = hpc_contracts::encode_lower_hex(&h.finalize());
    format!("ge_{}", &digest[..24])
}

fn compute_bundle_sha256(
    project_id: &str,
    nodes: &[GraphNodeRecord],
    edges: &[GraphEdgeRecord],
) -> Result<String, GraphContextError> {
    #[derive(Serialize)]
    struct CanonicalPayload<'a> {
        project_id: &'a str,
        nodes: &'a [GraphNodeRecord],
        edges: &'a [GraphEdgeRecord],
    }
    let bytes = serde_json::to_vec(&CanonicalPayload {
        project_id,
        nodes,
        edges,
    })?;
    Ok(hpc_contracts::encode_lower_hex(&Sha256::digest(&bytes)))
}

fn is_expired(expires_at: Option<&str>, now: &str) -> bool {
    match expires_at {
        Some(exp) if !exp.trim().is_empty() => exp <= now,
        _ => false,
    }
}

fn row_to_node(r: &rusqlite::Row<'_>) -> rusqlite::Result<GraphNodeRecord> {
    let kind_s: String = r.get(2)?;
    let fact_s: String = r.get(5)?;
    let props_s: String = r.get(9)?;
    let schema_ver: i64 = r.get(10)?;
    Ok(GraphNodeRecord {
        node_id: r.get(0)?,
        project_id: r.get(1)?,
        entity_kind: GraphEntityKind::parse(&kind_s).unwrap_or(GraphEntityKind::Event),
        external_key: r.get(3)?,
        label: r.get(4)?,
        fact_kind: FactKind::parse(&fact_s).unwrap_or(FactKind::Unknown),
        provenance_source: r.get(6)?,
        provenance_record_id: r.get(7)?,
        confidence: r.get(8)?,
        properties: serde_json::from_str(&props_s)
            .unwrap_or(serde_json::Value::Object(Default::default())),
        schema_version: schema_ver.max(1) as u64,
        expires_at: r.get(11)?,
        tombstoned_at: r.get(12)?,
        created_at: r.get(13)?,
        updated_at: r.get(14)?,
    })
}

fn row_to_edge(r: &rusqlite::Row<'_>) -> rusqlite::Result<GraphEdgeRecord> {
    let fact_s: String = r.get(6)?;
    let props_s: String = r.get(10)?;
    let edge_ver: i64 = r.get(5)?;
    Ok(GraphEdgeRecord {
        edge_id: r.get(0)?,
        project_id: r.get(1)?,
        from_node_id: r.get(2)?,
        to_node_id: r.get(3)?,
        rel_type: r.get(4)?,
        edge_version: edge_ver.max(1) as u64,
        fact_kind: FactKind::parse(&fact_s).unwrap_or(FactKind::Unknown),
        provenance_source: r.get(7)?,
        provenance_record_id: r.get(8)?,
        confidence: r.get(9)?,
        properties: serde_json::from_str(&props_s)
            .unwrap_or(serde_json::Value::Object(Default::default())),
        expires_at: r.get(11)?,
        tombstoned_at: r.get(12)?,
        created_at: r.get(13)?,
        updated_at: r.get(14)?,
    })
}

/// Qualified SQLite-backed implementation of [`GraphContextBackend`].
pub struct SqliteGraphContextStore<'a> {
    pub conn: &'a Connection,
}

impl<'a> SqliteGraphContextStore<'a> {
    #[must_use]
    pub const fn new(conn: &'a Connection) -> Self {
        Self { conn }
    }

    pub fn status(
        &self,
        actor: &str,
        project_name_or_id: Option<&str>,
    ) -> Result<GraphContextStatus, GraphContextError> {
        let proj = resolve_authorized_project(self.conn, actor, project_name_or_id)?;
        let now = Timestamp::now().to_string();
        let active_nodes: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM graph_nodes WHERE project_id = ?1 AND tombstoned_at IS NULL AND (expires_at IS NULL OR expires_at > ?2)",
            params![proj.project_id, now],
            |r| r.get(0),
        )?;
        let active_edges: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM graph_edges WHERE project_id = ?1 AND tombstoned_at IS NULL AND (expires_at IS NULL OR expires_at > ?2)",
            params![proj.project_id, now],
            |r| r.get(0),
        )?;
        let tombstoned_nodes: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM graph_nodes WHERE project_id = ?1 AND tombstoned_at IS NOT NULL",
            params![proj.project_id],
            |r| r.get(0),
        )?;
        let stale_nodes: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM graph_nodes WHERE project_id = ?1 AND tombstoned_at IS NULL AND expires_at IS NOT NULL AND expires_at <= ?2",
            params![proj.project_id, now],
            |r| r.get(0),
        )?;
        let last_reconcile_at: Option<String> = self
            .conn
            .query_row(
                "SELECT created_at FROM graph_reconcile_runs WHERE project_id = ?1 ORDER BY created_at DESC LIMIT 1",
                params![proj.project_id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(GraphContextStatus {
            backend: self.backend_name().into(),
            schema_version: GRAPH_SCHEMA_VERSION,
            project_id: proj.project_id,
            project_name: proj.name,
            active_nodes: active_nodes.max(0) as u64,
            active_edges: active_edges.max(0) as u64,
            tombstoned_nodes: tombstoned_nodes.max(0) as u64,
            stale_nodes: stale_nodes.max(0) as u64,
            last_reconcile_at,
        })
    }

    pub fn export_project_bundle(
        &self,
        actor: &str,
        project_name_or_id: Option<&str>,
    ) -> Result<GraphExportBundle, GraphContextError> {
        let proj = resolve_authorized_project(self.conn, actor, project_name_or_id)?;
        let mut n_stmt = self.conn.prepare(
            "SELECT node_id, project_id, entity_kind, external_key, label, fact_kind,
                    provenance_source, provenance_record_id, confidence, properties_json,
                    schema_version, expires_at, tombstoned_at, created_at, updated_at
             FROM graph_nodes WHERE project_id = ?1 ORDER BY node_id ASC",
        )?;
        let nodes = n_stmt
            .query_map(params![proj.project_id], row_to_node)?
            .collect::<Result<Vec<_>, _>>()?;

        let mut e_stmt = self.conn.prepare(
            "SELECT edge_id, project_id, from_node_id, to_node_id, rel_type, edge_version,
                    fact_kind, provenance_source, provenance_record_id, confidence,
                    properties_json, expires_at, tombstoned_at, created_at, updated_at
             FROM graph_edges WHERE project_id = ?1 ORDER BY edge_id ASC",
        )?;
        let edges = e_stmt
            .query_map(params![proj.project_id], row_to_edge)?
            .collect::<Result<Vec<_>, _>>()?;

        let sha256 = compute_bundle_sha256(&proj.project_id, &nodes, &edges)?;
        Ok(GraphExportBundle {
            format_version: GRAPH_SCHEMA_VERSION,
            backend: self.backend_name().into(),
            project_id: proj.project_id,
            exported_at: Timestamp::now().to_string(),
            sha256,
            nodes,
            edges,
        })
    }

    pub fn import_project_bundle(
        &self,
        actor: &str,
        project_name_or_id: Option<&str>,
        bundle: &GraphExportBundle,
    ) -> Result<u64, GraphContextError> {
        let proj = resolve_authorized_project(self.conn, actor, project_name_or_id)?;
        if bundle.project_id != proj.project_id {
            return Err(GraphContextError::AccessDenied(
                proj.project_id,
                format!(
                    "bundle project_id `{}` does not match target project",
                    bundle.project_id
                ),
            ));
        }
        let expected_sha = compute_bundle_sha256(&bundle.project_id, &bundle.nodes, &bundle.edges)?;
        if expected_sha != bundle.sha256 {
            return Err(GraphContextError::IntegrityFailed(
                "graph export bundle SHA-256 checksum mismatch".into(),
            ));
        }

        let node_ids: HashSet<&str> = bundle.nodes.iter().map(|n| n.node_id.as_str()).collect();
        for node in &bundle.nodes {
            if node.project_id != proj.project_id {
                return Err(GraphContextError::AccessDenied(
                    proj.project_id,
                    "cross-project node rejected during bundle import".into(),
                ));
            }
        }
        for edge in &bundle.edges {
            if edge.project_id != proj.project_id
                || !node_ids.contains(edge.from_node_id.as_str())
                || !node_ids.contains(edge.to_node_id.as_str())
            {
                return Err(GraphContextError::AccessDenied(
                    proj.project_id,
                    "cross-project or dangling edge rejected during bundle import".into(),
                ));
            }
        }

        let tx = self.conn.unchecked_transaction()?;
        let mut count = 0u64;
        for node in &bundle.nodes {
            let props = serde_json::to_string(&scrub_json(&node.properties))?;
            tx.execute(
                "INSERT INTO graph_nodes (
                    node_id, project_id, entity_kind, external_key, label, fact_kind,
                    provenance_source, provenance_record_id, confidence, properties_json,
                    schema_version, expires_at, tombstoned_at, created_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
                 ON CONFLICT(project_id, entity_kind, external_key) DO UPDATE SET
                    label = excluded.label,
                    fact_kind = excluded.fact_kind,
                    provenance_source = excluded.provenance_source,
                    provenance_record_id = excluded.provenance_record_id,
                    confidence = excluded.confidence,
                    properties_json = excluded.properties_json,
                    expires_at = excluded.expires_at,
                    tombstoned_at = excluded.tombstoned_at,
                    updated_at = excluded.updated_at",
                params![
                    node.node_id,
                    proj.project_id,
                    node.entity_kind.as_str(),
                    node.external_key,
                    scrub_str(&node.label),
                    node.fact_kind.as_str(),
                    node.provenance_source,
                    node.provenance_record_id,
                    node.confidence.clamp(0.0, 1.0),
                    props,
                    i64::try_from(node.schema_version).unwrap_or(1),
                    node.expires_at,
                    node.tombstoned_at,
                    node.created_at,
                    node.updated_at,
                ],
            )?;
            count += 1;
        }
        for edge in &bundle.edges {
            let props = serde_json::to_string(&scrub_json(&edge.properties))?;
            tx.execute(
                "INSERT INTO graph_edges (
                    edge_id, project_id, from_node_id, to_node_id, rel_type, edge_version,
                    fact_kind, provenance_source, provenance_record_id, confidence,
                    properties_json, expires_at, tombstoned_at, created_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
                 ON CONFLICT(project_id, from_node_id, to_node_id, rel_type, edge_version) DO UPDATE SET
                    fact_kind = excluded.fact_kind,
                    provenance_source = excluded.provenance_source,
                    provenance_record_id = excluded.provenance_record_id,
                    confidence = excluded.confidence,
                    properties_json = excluded.properties_json,
                    expires_at = excluded.expires_at,
                    tombstoned_at = excluded.tombstoned_at,
                    updated_at = excluded.updated_at",
                params![
                    edge.edge_id,
                    proj.project_id,
                    edge.from_node_id,
                    edge.to_node_id,
                    edge.rel_type,
                    i64::try_from(edge.edge_version).unwrap_or(1),
                    edge.fact_kind.as_str(),
                    edge.provenance_source,
                    edge.provenance_record_id,
                    edge.confidence.clamp(0.0, 1.0),
                    props,
                    edge.expires_at,
                    edge.tombstoned_at,
                    edge.created_at,
                    edge.updated_at,
                ],
            )?;
            count += 1;
        }
        tx.commit()?;
        Ok(count)
    }

    /// Incrementally reconciles repository, registry, project metadata, tools, and scheduler state.
    pub fn reconcile_project(
        &self,
        actor: &str,
        project_name_or_id: Option<&str>,
        registry: &RegistryStore,
        layout: &WorkspaceLayoutConfig,
    ) -> Result<GraphReconcileReport, GraphContextError> {
        let start = Instant::now();
        let proj = resolve_authorized_project(self.conn, actor, project_name_or_id)?;
        let nodes_upserted = std::cell::Cell::new(0u64);
        let edges_upserted = std::cell::Cell::new(0u64);
        let conflicts_resolved = std::cell::Cell::new(0u64);

        let track_node = |out: (GraphNodeRecord, ConflictOutcome)| -> String {
            nodes_upserted.set(nodes_upserted.get() + 1);
            if out.1 == ConflictOutcome::PreservedHigherRank {
                conflicts_resolved.set(conflicts_resolved.get() + 1);
            }
            out.0.node_id
        };
        let track_edge = |out: (GraphEdgeRecord, ConflictOutcome)| {
            edges_upserted.set(edges_upserted.get() + 1);
            if out.1 == ConflictOutcome::PreservedHigherRank {
                conflicts_resolved.set(conflicts_resolved.get() + 1);
            }
        };

        // 1. Root project node
        let proj_node_id = track_node(self.upsert_node(
            actor,
            &proj.project_id,
            &UpsertGraphNodeInput {
                entity_kind: GraphEntityKind::Project,
                external_key: &proj.project_id,
                label: &proj.name,
                fact_kind: FactKind::Observed,
                provenance_source: "sqlite:projects",
                provenance_record_id: &proj.project_id,
                confidence: 1.0,
                properties: serde_json::json!({
                    "root_path": proj.root_path,
                    "owner_user_id": proj.owner_user_id,
                    "lifecycle": proj.lifecycle_state,
                }),
                expires_at: None,
            },
        )?);

        // 2. Host environment node
        let host_label = format!("{} ({})", std::env::consts::OS, std::env::consts::ARCH);
        let host_node_id = track_node(self.upsert_node(
            actor,
            &proj.project_id,
            &UpsertGraphNodeInput {
                entity_kind: GraphEntityKind::Host,
                external_key: &host_label,
                label: &host_label,
                fact_kind: FactKind::Observed,
                provenance_source: "runtime:std_env",
                provenance_record_id: "local_host",
                confidence: 1.0,
                properties: serde_json::json!({
                    "os": std::env::consts::OS,
                    "arch": std::env::consts::ARCH,
                }),
                expires_at: None,
            },
        )?);
        track_edge(self.upsert_edge(
            actor,
            &proj.project_id,
            &UpsertGraphEdgeInput {
                from_node_id: &proj_node_id,
                to_node_id: &host_node_id,
                rel_type: "hosted_on",
                edge_version: 1,
                fact_kind: FactKind::Observed,
                provenance_source: "runtime:std_env",
                provenance_record_id: "local_host",
                confidence: 1.0,
                properties: serde_json::json!({}),
                expires_at: None,
            },
        )?);

        // 3. Memberships -> User + Role nodes
        let mut m_stmt = self
            .conn
            .prepare("SELECT principal_id, role FROM project_memberships WHERE project_id = ?1")?;
        let members = m_stmt
            .query_map(params![proj.project_id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        for (uid, role) in members {
            let unode = track_node(self.upsert_node(
                actor,
                &proj.project_id,
                &UpsertGraphNodeInput {
                    entity_kind: GraphEntityKind::User,
                    external_key: &uid,
                    label: &uid,
                    fact_kind: FactKind::Observed,
                    provenance_source: "sqlite:project_memberships",
                    provenance_record_id: &uid,
                    confidence: 1.0,
                    properties: serde_json::json!({}),
                    expires_at: None,
                },
            )?);
            let rnode = track_node(self.upsert_node(
                actor,
                &proj.project_id,
                &UpsertGraphNodeInput {
                    entity_kind: GraphEntityKind::Role,
                    external_key: &role,
                    label: &role,
                    fact_kind: FactKind::Declared,
                    provenance_source: "sqlite:project_memberships",
                    provenance_record_id: &role,
                    confidence: 1.0,
                    properties: serde_json::json!({}),
                    expires_at: None,
                },
            )?);
            track_edge(self.upsert_edge(
                actor,
                &proj.project_id,
                &UpsertGraphEdgeInput {
                    from_node_id: &unode,
                    to_node_id: &proj_node_id,
                    rel_type: "member_of",
                    edge_version: 1,
                    fact_kind: FactKind::Observed,
                    provenance_source: "sqlite:project_memberships",
                    provenance_record_id: &uid,
                    confidence: 1.0,
                    properties: serde_json::json!({ "role": role }),
                    expires_at: None,
                },
            )?);
            track_edge(self.upsert_edge(
                actor,
                &proj.project_id,
                &UpsertGraphEdgeInput {
                    from_node_id: &unode,
                    to_node_id: &rnode,
                    rel_type: "holds_role",
                    edge_version: 1,
                    fact_kind: FactKind::Observed,
                    provenance_source: "sqlite:project_memberships",
                    provenance_record_id: &role,
                    confidence: 1.0,
                    properties: serde_json::json!({}),
                    expires_at: None,
                },
            )?);
        }

        // 4. Associated tools & dependency edges from registry
        for tool_id in &proj.associated_tools {
            if let Ok(tool) = registry.get_tool(tool_id) {
                let tnode = track_node(self.upsert_node(
                    actor,
                    &proj.project_id,
                    &UpsertGraphNodeInput {
                        entity_kind: GraphEntityKind::Tool,
                        external_key: &tool.tool_id,
                        label: &tool.name,
                        fact_kind: FactKind::Declared,
                        provenance_source: "registry:electronics-tools.json",
                        provenance_record_id: &tool.tool_id,
                        confidence: 1.0,
                        properties: serde_json::json!({
                            "subcategory": tool.subcategory,
                            "purpose": tool.purpose,
                        }),
                        expires_at: None,
                    },
                )?);
                track_edge(self.upsert_edge(
                    actor,
                    &proj.project_id,
                    &UpsertGraphEdgeInput {
                        from_node_id: &proj_node_id,
                        to_node_id: &tnode,
                        rel_type: "uses_tool",
                        edge_version: 1,
                        fact_kind: FactKind::Declared,
                        provenance_source: "sqlite:project_tools",
                        provenance_record_id: &tool.tool_id,
                        confidence: 1.0,
                        properties: serde_json::json!({}),
                        expires_at: None,
                    },
                )?);
                for dep in &tool.dependencies {
                    let dnode = track_node(self.upsert_node(
                        actor,
                        &proj.project_id,
                        &UpsertGraphNodeInput {
                            entity_kind: GraphEntityKind::Dependency,
                            external_key: dep,
                            label: dep,
                            fact_kind: FactKind::Declared,
                            provenance_source: "registry:dependencies",
                            provenance_record_id: dep,
                            confidence: 1.0,
                            properties: serde_json::json!({}),
                            expires_at: None,
                        },
                    )?);
                    track_edge(self.upsert_edge(
                        actor,
                        &proj.project_id,
                        &UpsertGraphEdgeInput {
                            from_node_id: &tnode,
                            to_node_id: &dnode,
                            rel_type: "depends_on",
                            edge_version: 1,
                            fact_kind: FactKind::Declared,
                            provenance_source: "registry:dependencies",
                            provenance_record_id: &tool.tool_id,
                            confidence: 1.0,
                            properties: serde_json::json!({}),
                            expires_at: None,
                        },
                    )?);
                }
            }
        }

        // 5. Workspace repository & bounded file scan
        let ws_path = if proj.root_path.as_os_str().is_empty() {
            layout.projects_root.join(&proj.project_id)
        } else {
            proj.root_path.clone()
        };
        if ws_path.exists() {
            let repo_node = track_node(self.upsert_node(
                actor,
                &proj.project_id,
                &UpsertGraphNodeInput {
                    entity_kind: GraphEntityKind::Repository,
                    external_key: &ws_path.to_string_lossy(),
                    label: &proj.name,
                    fact_kind: FactKind::Observed,
                    provenance_source: "filesystem:workspace",
                    provenance_record_id: &proj.project_id,
                    confidence: 1.0,
                    properties: serde_json::json!({ "root": ws_path.to_string_lossy() }),
                    expires_at: None,
                },
            )?);
            track_edge(self.upsert_edge(
                actor,
                &proj.project_id,
                &UpsertGraphEdgeInput {
                    from_node_id: &proj_node_id,
                    to_node_id: &repo_node,
                    rel_type: "contains_repo",
                    edge_version: 1,
                    fact_kind: FactKind::Observed,
                    provenance_source: "filesystem:workspace",
                    provenance_record_id: &proj.project_id,
                    confidence: 1.0,
                    properties: serde_json::json!({}),
                    expires_at: None,
                },
            )?);

            let mut file_count = 0usize;
            if let Ok(entries) = std::fs::read_dir(&ws_path) {
                for ent in entries.flatten() {
                    if file_count >= MAX_WORKSPACE_FILE_INGEST {
                        break;
                    }
                    let path = ent.path();
                    if path.is_file() {
                        let fname = ent.file_name().to_string_lossy().to_string();
                        let fnode = track_node(self.upsert_node(
                            actor,
                            &proj.project_id,
                            &UpsertGraphNodeInput {
                                entity_kind: GraphEntityKind::File,
                                external_key: &fname,
                                label: &fname,
                                fact_kind: FactKind::Observed,
                                provenance_source: "filesystem:workspace",
                                provenance_record_id: &fname,
                                confidence: 1.0,
                                properties: serde_json::json!({}),
                                expires_at: None,
                            },
                        )?);
                        track_edge(self.upsert_edge(
                            actor,
                            &proj.project_id,
                            &UpsertGraphEdgeInput {
                                from_node_id: &repo_node,
                                to_node_id: &fnode,
                                rel_type: "contains_file",
                                edge_version: 1,
                                fact_kind: FactKind::Observed,
                                provenance_source: "filesystem:workspace",
                                provenance_record_id: &fname,
                                confidence: 1.0,
                                properties: serde_json::json!({}),
                                expires_at: None,
                            },
                        )?);
                        file_count += 1;
                    }
                }
            }
        }

        let stale_pruned = self.purge_expired_and_tombstoned(actor, &proj.project_id)?;
        let duration_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
        let run_id = format!("grun_{}", Uuid::new_v4().simple());
        let now = Timestamp::now().to_string();
        self.conn.execute(
            "INSERT INTO graph_reconcile_runs (
                run_id, project_id, actor, nodes_upserted, edges_upserted,
                conflicts_resolved, stale_pruned, duration_ms, status, detail, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'ok', 'incremental_reconcile', ?9)",
            params![
                run_id,
                proj.project_id,
                actor,
                i64::try_from(nodes_upserted.get()).unwrap_or(i64::MAX),
                i64::try_from(edges_upserted.get()).unwrap_or(i64::MAX),
                i64::try_from(conflicts_resolved.get()).unwrap_or(i64::MAX),
                i64::try_from(stale_pruned).unwrap_or(i64::MAX),
                i64::try_from(duration_ms).unwrap_or(i64::MAX),
                now,
            ],
        )?;

        Ok(GraphReconcileReport {
            run_id,
            project_id: proj.project_id,
            nodes_upserted: nodes_upserted.get(),
            edges_upserted: edges_upserted.get(),
            conflicts_resolved: conflicts_resolved.get(),
            stale_pruned,
            duration_ms,
        })
    }
}

impl<'a> GraphContextBackend for SqliteGraphContextStore<'a> {
    fn backend_name(&self) -> &'static str {
        "sqlite_property_graph_v15"
    }

    fn upsert_node(
        &self,
        actor: &str,
        project_name_or_id: &str,
        input: &UpsertGraphNodeInput<'_>,
    ) -> Result<(GraphNodeRecord, ConflictOutcome), GraphContextError> {
        let proj = resolve_authorized_project(self.conn, actor, Some(project_name_or_id))?;
        if input.external_key.trim().is_empty() || input.label.trim().is_empty() {
            return Err(GraphContextError::InvalidInput(
                "external_key and label cannot be empty".into(),
            ));
        }
        let now = Timestamp::now().to_string();
        let node_id =
            deterministic_node_id(&proj.project_id, input.entity_kind, input.external_key);
        let safe_label = scrub_str(input.label);
        let safe_props = serde_json::to_string(&scrub_json(&input.properties))?;
        let conf = input.confidence.clamp(0.0, 1.0);

        let existing: Option<(String, f64, Option<String>, Option<String>)> = self
            .conn
            .query_row(
                "SELECT fact_kind, confidence, expires_at, tombstoned_at FROM graph_nodes WHERE node_id = ?1",
                params![node_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;

        let outcome = if let Some((ex_fact_s, ex_conf, ex_exp, ex_tomb)) = existing {
            let ex_fact = FactKind::parse(&ex_fact_s).unwrap_or(FactKind::Unknown);
            let ex_live = ex_tomb.is_none() && !is_expired(ex_exp.as_deref(), &now);
            let wins = !ex_live
                || input.fact_kind.rank() > ex_fact.rank()
                || (input.fact_kind.rank() == ex_fact.rank() && conf >= ex_conf);
            if !wins {
                let kept = self.conn.query_row(
                    "SELECT node_id, project_id, entity_kind, external_key, label, fact_kind,
                            provenance_source, provenance_record_id, confidence, properties_json,
                            schema_version, expires_at, tombstoned_at, created_at, updated_at
                     FROM graph_nodes WHERE node_id = ?1",
                    params![node_id],
                    row_to_node,
                )?;
                return Ok((kept, ConflictOutcome::PreservedHigherRank));
            }
            self.conn.execute(
                "UPDATE graph_nodes SET
                    label = ?2, fact_kind = ?3, provenance_source = ?4, provenance_record_id = ?5,
                    confidence = ?6, properties_json = ?7, expires_at = ?8, tombstoned_at = NULL,
                    updated_at = ?9
                 WHERE node_id = ?1",
                params![
                    node_id,
                    safe_label,
                    input.fact_kind.as_str(),
                    scrub_str(input.provenance_source),
                    scrub_str(input.provenance_record_id),
                    conf,
                    safe_props,
                    input.expires_at,
                    now,
                ],
            )?;
            ConflictOutcome::Updated
        } else {
            self.conn.execute(
                "INSERT INTO graph_nodes (
                    node_id, project_id, entity_kind, external_key, label, fact_kind,
                    provenance_source, provenance_record_id, confidence, properties_json,
                    schema_version, expires_at, tombstoned_at, created_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, NULL, ?13, ?13)",
                params![
                    node_id,
                    proj.project_id,
                    input.entity_kind.as_str(),
                    input.external_key,
                    safe_label,
                    input.fact_kind.as_str(),
                    scrub_str(input.provenance_source),
                    scrub_str(input.provenance_record_id),
                    conf,
                    safe_props,
                    i64::try_from(GRAPH_SCHEMA_VERSION).unwrap_or(1),
                    input.expires_at,
                    now,
                ],
            )?;
            ConflictOutcome::Inserted
        };

        let rec = self.conn.query_row(
            "SELECT node_id, project_id, entity_kind, external_key, label, fact_kind,
                    provenance_source, provenance_record_id, confidence, properties_json,
                    schema_version, expires_at, tombstoned_at, created_at, updated_at
             FROM graph_nodes WHERE node_id = ?1",
            params![node_id],
            row_to_node,
        )?;
        Ok((rec, outcome))
    }

    fn upsert_edge(
        &self,
        actor: &str,
        project_name_or_id: &str,
        input: &UpsertGraphEdgeInput<'_>,
    ) -> Result<(GraphEdgeRecord, ConflictOutcome), GraphContextError> {
        let proj = resolve_authorized_project(self.conn, actor, Some(project_name_or_id))?;
        if input.rel_type.trim().is_empty() {
            return Err(GraphContextError::InvalidInput(
                "rel_type cannot be empty".into(),
            ));
        }

        // Strict cross-project isolation guard: both endpoints must belong to `proj.project_id`.
        let from_pid: Option<String> = self
            .conn
            .query_row(
                "SELECT project_id FROM graph_nodes WHERE node_id = ?1",
                params![input.from_node_id],
                |r| r.get(0),
            )
            .optional()?;
        let to_pid: Option<String> = self
            .conn
            .query_row(
                "SELECT project_id FROM graph_nodes WHERE node_id = ?1",
                params![input.to_node_id],
                |r| r.get(0),
            )
            .optional()?;
        if from_pid.as_deref() != Some(proj.project_id.as_str())
            || to_pid.as_deref() != Some(proj.project_id.as_str())
        {
            return Err(GraphContextError::AccessDenied(
                proj.project_id,
                "cross-project or missing endpoint node rejected".into(),
            ));
        }

        let ver = input.edge_version.max(1);
        let edge_id = deterministic_edge_id(
            &proj.project_id,
            input.from_node_id,
            input.to_node_id,
            input.rel_type,
            ver,
        );
        let now = Timestamp::now().to_string();
        let safe_props = serde_json::to_string(&scrub_json(&input.properties))?;
        let conf = input.confidence.clamp(0.0, 1.0);

        let existing: Option<(String, f64, Option<String>, Option<String>)> = self
            .conn
            .query_row(
                "SELECT fact_kind, confidence, expires_at, tombstoned_at FROM graph_edges WHERE edge_id = ?1",
                params![edge_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;

        let outcome = if let Some((ex_fact_s, ex_conf, ex_exp, ex_tomb)) = existing {
            let ex_fact = FactKind::parse(&ex_fact_s).unwrap_or(FactKind::Unknown);
            let ex_live = ex_tomb.is_none() && !is_expired(ex_exp.as_deref(), &now);
            let wins = !ex_live
                || input.fact_kind.rank() > ex_fact.rank()
                || (input.fact_kind.rank() == ex_fact.rank() && conf >= ex_conf);
            if !wins {
                let kept = self.conn.query_row(
                    "SELECT edge_id, project_id, from_node_id, to_node_id, rel_type, edge_version,
                            fact_kind, provenance_source, provenance_record_id, confidence,
                            properties_json, expires_at, tombstoned_at, created_at, updated_at
                     FROM graph_edges WHERE edge_id = ?1",
                    params![edge_id],
                    row_to_edge,
                )?;
                return Ok((kept, ConflictOutcome::PreservedHigherRank));
            }
            self.conn.execute(
                "UPDATE graph_edges SET
                    fact_kind = ?2, provenance_source = ?3, provenance_record_id = ?4,
                    confidence = ?5, properties_json = ?6, expires_at = ?7, tombstoned_at = NULL,
                    updated_at = ?8
                 WHERE edge_id = ?1",
                params![
                    edge_id,
                    input.fact_kind.as_str(),
                    scrub_str(input.provenance_source),
                    scrub_str(input.provenance_record_id),
                    conf,
                    safe_props,
                    input.expires_at,
                    now,
                ],
            )?;
            ConflictOutcome::Updated
        } else {
            self.conn.execute(
                "INSERT INTO graph_edges (
                    edge_id, project_id, from_node_id, to_node_id, rel_type, edge_version,
                    fact_kind, provenance_source, provenance_record_id, confidence,
                    properties_json, expires_at, tombstoned_at, created_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, NULL, ?13, ?13)",
                params![
                    edge_id,
                    proj.project_id,
                    input.from_node_id,
                    input.to_node_id,
                    input.rel_type,
                    i64::try_from(ver).unwrap_or(1),
                    input.fact_kind.as_str(),
                    scrub_str(input.provenance_source),
                    scrub_str(input.provenance_record_id),
                    conf,
                    safe_props,
                    input.expires_at,
                    now,
                ],
            )?;
            ConflictOutcome::Inserted
        };

        let rec = self.conn.query_row(
            "SELECT edge_id, project_id, from_node_id, to_node_id, rel_type, edge_version,
                    fact_kind, provenance_source, provenance_record_id, confidence,
                    properties_json, expires_at, tombstoned_at, created_at, updated_at
             FROM graph_edges WHERE edge_id = ?1",
            params![edge_id],
            row_to_edge,
        )?;
        Ok((rec, outcome))
    }

    fn query_nodes(
        &self,
        actor: &str,
        project_name_or_id: Option<&str>,
        entity_kind: Option<GraphEntityKind>,
        label_contains: Option<&str>,
        include_stale: bool,
        limit: usize,
    ) -> Result<Vec<GraphNodeRecord>, GraphContextError> {
        let proj = resolve_authorized_project(self.conn, actor, project_name_or_id)?;
        let now = Timestamp::now().to_string();
        let cap = i64::try_from(limit.clamp(1, 500)).unwrap_or(500);
        let kind_filter = entity_kind.map(|k| k.as_str().to_string());
        let needle = label_contains.map(|s| s.to_ascii_lowercase());

        let mut stmt = self.conn.prepare(
            "SELECT node_id, project_id, entity_kind, external_key, label, fact_kind,
                    provenance_source, provenance_record_id, confidence, properties_json,
                    schema_version, expires_at, tombstoned_at, created_at, updated_at
             FROM graph_nodes
             WHERE project_id = ?1
               AND tombstoned_at IS NULL
               AND (?2 IS NULL OR entity_kind = ?2)
               AND (?3 = 1 OR expires_at IS NULL OR expires_at > ?4)
             ORDER BY updated_at DESC, node_id ASC
             LIMIT ?5",
        )?;
        let rows = stmt
            .query_map(
                params![
                    proj.project_id,
                    kind_filter,
                    if include_stale { 1i64 } else { 0i64 },
                    now,
                    cap
                ],
                row_to_node,
            )?
            .collect::<Result<Vec<_>, _>>()?;
        if let Some(q) = needle {
            Ok(rows
                .into_iter()
                .filter(|n| {
                    n.label.to_ascii_lowercase().contains(&q)
                        || n.external_key.to_ascii_lowercase().contains(&q)
                })
                .collect())
        } else {
            Ok(rows)
        }
    }

    fn traverse(
        &self,
        actor: &str,
        project_name_or_id: Option<&str>,
        start_node_id: &str,
        max_depth: usize,
        rel_type_filter: Option<&str>,
    ) -> Result<GraphTraversalResult, GraphContextError> {
        let start = Instant::now();
        let proj = resolve_authorized_project(self.conn, actor, project_name_or_id)?;
        let now = Timestamp::now().to_string();
        let bounded_depth = max_depth.clamp(1, 8);

        let root_node: GraphNodeRecord = self
            .conn
            .query_row(
                "SELECT node_id, project_id, entity_kind, external_key, label, fact_kind,
                        provenance_source, provenance_record_id, confidence, properties_json,
                        schema_version, expires_at, tombstoned_at, created_at, updated_at
                 FROM graph_nodes
                 WHERE node_id = ?1 AND project_id = ?2 AND tombstoned_at IS NULL
                   AND (expires_at IS NULL OR expires_at > ?3)",
                params![start_node_id, proj.project_id, now],
                row_to_node,
            )
            .optional()?
            .ok_or_else(|| {
                GraphContextError::AccessDenied(
                    proj.project_id.clone(),
                    format!("root node `{start_node_id}` not accessible in project scope"),
                )
            })?;

        let mut visited_nodes: HashSet<String> = HashSet::from([root_node.node_id.clone()]);
        let mut nodes_out = vec![root_node];
        let mut edges_out: Vec<GraphEdgeRecord> = Vec::new();
        let mut seen_edges: HashSet<String> = HashSet::new();
        let mut queue: VecDeque<(String, usize)> = VecDeque::from([(start_node_id.to_string(), 0)]);

        while let Some((cur_id, depth)) = queue.pop_front() {
            if depth >= bounded_depth {
                continue;
            }
            let mut e_stmt = self.conn.prepare(
                "SELECT edge_id, project_id, from_node_id, to_node_id, rel_type, edge_version,
                        fact_kind, provenance_source, provenance_record_id, confidence,
                        properties_json, expires_at, tombstoned_at, created_at, updated_at
                 FROM graph_edges
                 WHERE project_id = ?1 AND from_node_id = ?2 AND tombstoned_at IS NULL
                   AND (expires_at IS NULL OR expires_at > ?3)
                   AND (?4 IS NULL OR rel_type = ?4)",
            )?;
            let adj_edges = e_stmt
                .query_map(
                    params![proj.project_id, cur_id, now, rel_type_filter],
                    row_to_edge,
                )?
                .collect::<Result<Vec<_>, _>>()?;

            for edge in adj_edges {
                let neighbor_opt: Option<GraphNodeRecord> = self
                    .conn
                    .query_row(
                        "SELECT node_id, project_id, entity_kind, external_key, label, fact_kind,
                                provenance_source, provenance_record_id, confidence, properties_json,
                                schema_version, expires_at, tombstoned_at, created_at, updated_at
                         FROM graph_nodes
                         WHERE node_id = ?1 AND project_id = ?2 AND tombstoned_at IS NULL
                           AND (expires_at IS NULL OR expires_at > ?3)",
                        params![edge.to_node_id, proj.project_id, now],
                        row_to_node,
                    )
                    .optional()?;
                if let Some(nbr) = neighbor_opt {
                    if seen_edges.insert(edge.edge_id.clone()) {
                        edges_out.push(edge);
                    }
                    if visited_nodes.insert(nbr.node_id.clone()) {
                        let next_id = nbr.node_id.clone();
                        nodes_out.push(nbr);
                        queue.push_back((next_id, depth + 1));
                    }
                }
            }
        }

        Ok(GraphTraversalResult {
            project_id: proj.project_id,
            root_node_id: start_node_id.to_string(),
            max_depth: bounded_depth,
            nodes: nodes_out,
            edges: edges_out,
            duration_ms: u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX),
        })
    }

    fn tombstone_node(
        &self,
        actor: &str,
        project_name_or_id: &str,
        node_id: &str,
    ) -> Result<(), GraphContextError> {
        let proj = resolve_authorized_project(self.conn, actor, Some(project_name_or_id))?;
        let now = Timestamp::now().to_string();
        let tx = self.conn.unchecked_transaction()?;
        let affected = tx.execute(
            "UPDATE graph_nodes SET tombstoned_at = ?3, updated_at = ?3 WHERE node_id = ?1 AND project_id = ?2 AND tombstoned_at IS NULL",
            params![node_id, proj.project_id, now],
        )?;
        if affected == 0 {
            return Err(GraphContextError::AccessDenied(
                proj.project_id,
                format!("node `{node_id}` not found in project scope"),
            ));
        }
        tx.execute(
            "UPDATE graph_edges SET tombstoned_at = ?3, updated_at = ?3
             WHERE project_id = ?2 AND (from_node_id = ?1 OR to_node_id = ?1) AND tombstoned_at IS NULL",
            params![node_id, proj.project_id, now],
        )?;
        tx.commit()?;
        Ok(())
    }

    fn purge_expired_and_tombstoned(
        &self,
        actor: &str,
        project_name_or_id: &str,
    ) -> Result<u64, GraphContextError> {
        let proj = resolve_authorized_project(self.conn, actor, Some(project_name_or_id))?;
        let now = Timestamp::now().to_string();
        let tx = self.conn.unchecked_transaction()?;
        let e_del = tx.execute(
            "DELETE FROM graph_edges WHERE project_id = ?1 AND (tombstoned_at IS NOT NULL OR (expires_at IS NOT NULL AND expires_at <= ?2))",
            params![proj.project_id, now],
        )?;
        let n_del = tx.execute(
            "DELETE FROM graph_nodes WHERE project_id = ?1 AND (tombstoned_at IS NOT NULL OR (expires_at IS NOT NULL AND expires_at <= ?2))",
            params![proj.project_id, now],
        )?;
        tx.commit()?;
        Ok(u64::try_from(e_del + n_del).unwrap_or(0))
    }
}
