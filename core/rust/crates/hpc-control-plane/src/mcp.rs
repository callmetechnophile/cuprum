//! H7 Model Context Protocol (MCP) Controlled Interface (`ADR-008`, `ADR-009`, `§7`).
//!
//! Exposes typed read-only cluster/node/queue/job/resource/provenance/tool-registry
//! inspection tools first, plus policy/ACL/quota/approval/idempotency-gated workload
//! estimation, validation, submission, and cancellation.
//!
//! Supports both newline-delimited JSON-RPC 2.0 and `Content-Length:` LSP-framed stdio
//! transports so independent MCP clients interoperate cleanly while all responses are
//! secret-redacted and byte-bounded (`MAX_MCP_TOOL_OUTPUT_BYTES`).

use crate::accounting::{AccountingLedger, RecordAttemptProvenanceInput, RegisterWorkloadInput};
use crate::store::{verify_local_controller_db_path, ControllerStore};
use crate::{ControlPlaneError, DEFAULT_HEARTBEAT_STALE_SECS};
use hpc_contracts::{
    is_valid_sha256_ref, ContractError, HpcJobState, HpcJobSubmissionSpec, NetworkMode,
    ResourceQuality, ResourceVector, RootlessPodmanJobPolicy, SchedulerAdapter, SchedulerJobId,
    SubmissionIdempotencyKey,
};
use jiff::Timestamp;
use registry_engine::ToolRegistry;
use rusqlite::{params, Connection, OptionalExtension};
use scheduler_engine::openpbs::validate_submitting_user;
use security_manager::redact_secrets;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};
use uuid::Uuid;

/// Maximum serialized UTF-8 byte length returned by any single MCP `tools/call` response.
pub const MAX_MCP_TOOL_OUTPUT_BYTES: usize = 65_536;

/// MCP protocol version advertised during `initialize`.
pub const MCP_PROTOCOL_VERSION: &str = "2024-11-05";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpScope {
    ReadOnly,
    Submit,
    Admin,
}

impl McpScope {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read_only",
            Self::Submit => "submit",
            Self::Admin => "admin",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, ControlPlaneError> {
        match raw {
            "read_only" => Ok(Self::ReadOnly),
            "submit" => Ok(Self::Submit),
            "admin" => Ok(Self::Admin),
            other => Err(ControlPlaneError::Auth(format!(
                "unknown MCP client scope `{other}`"
            ))),
        }
    }

    #[must_use]
    pub const fn can_mutate(self) -> bool {
        matches!(self, Self::Submit | Self::Admin)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpClientRecord {
    pub client_id: Uuid,
    pub actor: String,
    pub scope: McpScope,
    pub allowed_clusters: Vec<Uuid>,
    pub revoked_at: Option<String>,
    pub revocation_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpUserQuota {
    pub actor: String,
    pub max_cpu_cores: u64,
    pub max_memory_bytes: u64,
    pub max_gpu_count: u64,
    pub max_concurrent_jobs: u64,
}

#[derive(Debug, Clone)]
pub struct RegisterMcpClientInput<'a> {
    pub client_id: Uuid,
    pub actor: &'a str,
    pub scope: McpScope,
    pub allowed_clusters: &'a [Uuid],
    pub created_at: Timestamp,
}

#[derive(Debug, Clone)]
pub struct GrantMcpApprovalInput<'a> {
    pub approval_id: &'a str,
    pub actor: &'a str,
    pub operation: &'a str,
    pub target_id: &'a str,
    pub approved_by: &'a str,
    pub expires_at: Timestamp,
}

/// Persistent SQLite authorization, quota, approval, and idempotency store for MCP.
#[derive(Debug, Clone)]
pub struct McpAuthStore {
    conn: Arc<Mutex<Connection>>,
}

impl McpAuthStore {
    pub fn open(db_path: &Path) -> Result<Self, ControlPlaneError> {
        verify_local_controller_db_path(db_path)?;
        if let Some(parent) = db_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty() && *p != Path::new(":memory:"))
        {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(db_path)?;
        Self::from_connection(conn)
    }

    pub fn open_in_memory() -> Result<Self, ControlPlaneError> {
        let conn = Connection::open_in_memory()?;
        Self::from_connection(conn)
    }

    fn from_connection(conn: Connection) -> Result<Self, ControlPlaneError> {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "busy_timeout", 5000)?;
        Self::migrate(&conn)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    fn migrate(conn: &Connection) -> Result<(), ControlPlaneError> {
        conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS mcp_clients (
                client_id TEXT PRIMARY KEY,
                actor TEXT NOT NULL,
                scope TEXT NOT NULL,
                allowed_clusters_json TEXT NOT NULL,
                revoked_at TEXT,
                revocation_reason TEXT,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS mcp_quotas (
                actor TEXT PRIMARY KEY,
                max_cpu_cores INTEGER NOT NULL,
                max_memory_bytes INTEGER NOT NULL,
                max_gpu_count INTEGER NOT NULL,
                max_concurrent_jobs INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS mcp_approvals (
                approval_id TEXT PRIMARY KEY,
                actor TEXT NOT NULL,
                operation TEXT NOT NULL,
                target_id TEXT NOT NULL,
                approved_by TEXT NOT NULL,
                expires_at TEXT NOT NULL,
                consumed_at TEXT
            );

            CREATE TABLE IF NOT EXISTS mcp_submission_keys (
                idempotency_key TEXT PRIMARY KEY,
                actor TEXT NOT NULL,
                workload_id TEXT NOT NULL,
                pbs_job_id TEXT NOT NULL,
                created_at TEXT NOT NULL
            );
            ",
        )?;
        Ok(())
    }

    pub fn register_client(
        &self,
        input: &RegisterMcpClientInput<'_>,
    ) -> Result<(), ControlPlaneError> {
        if input.actor.trim().is_empty() {
            return Err(ControlPlaneError::Auth("MCP actor cannot be empty".into()));
        }
        let clusters_json = serde_json::to_string(input.allowed_clusters)?;
        let conn = self.conn.lock().expect("mcp auth lock poisoned");
        conn.execute(
            "INSERT INTO mcp_clients (client_id, actor, scope, allowed_clusters_json, revoked_at, revocation_reason, created_at)
             VALUES (?1, ?2, ?3, ?4, NULL, NULL, ?5)
             ON CONFLICT(client_id) DO UPDATE SET
               actor = excluded.actor,
               scope = excluded.scope,
               allowed_clusters_json = excluded.allowed_clusters_json",
            params![
                input.client_id.to_string(),
                input.actor,
                input.scope.as_str(),
                clusters_json,
                input.created_at.to_string(),
            ],
        )?;
        Ok(())
    }

    pub fn revoke_client(
        &self,
        client_id: Uuid,
        reason: &str,
        now: Timestamp,
    ) -> Result<(), ControlPlaneError> {
        let conn = self.conn.lock().expect("mcp auth lock poisoned");
        let updated = conn.execute(
            "UPDATE mcp_clients SET revoked_at = ?2, revocation_reason = ?3 WHERE client_id = ?1",
            params![client_id.to_string(), now.to_string(), reason],
        )?;
        if updated == 0 {
            return Err(ControlPlaneError::Auth(format!(
                "unknown MCP client `{client_id}`"
            )));
        }
        Ok(())
    }

    pub fn get_client(
        &self,
        client_id: Uuid,
    ) -> Result<Option<McpClientRecord>, ControlPlaneError> {
        let conn = self.conn.lock().expect("mcp auth lock poisoned");
        let row = conn
            .query_row(
                "SELECT client_id, actor, scope, allowed_clusters_json, revoked_at, revocation_reason
                 FROM mcp_clients WHERE client_id = ?1",
                params![client_id.to_string()],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, Option<String>>(4)?,
                        r.get::<_, Option<String>>(5)?,
                    ))
                },
            )
            .optional()?;
        let Some((cid_s, actor, scope_s, clusters_s, revoked_at, revocation_reason)) = row else {
            return Ok(None);
        };
        Ok(Some(McpClientRecord {
            client_id: Uuid::parse_str(&cid_s)
                .map_err(|_| ControlPlaneError::Auth("invalid client_id UUID".into()))?,
            actor,
            scope: McpScope::parse(&scope_s)?,
            allowed_clusters: serde_json::from_str(&clusters_s)?,
            revoked_at,
            revocation_reason,
        }))
    }

    pub fn set_quota(&self, quota: &McpUserQuota) -> Result<(), ControlPlaneError> {
        let conn = self.conn.lock().expect("mcp auth lock poisoned");
        conn.execute(
            "INSERT INTO mcp_quotas (actor, max_cpu_cores, max_memory_bytes, max_gpu_count, max_concurrent_jobs)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(actor) DO UPDATE SET
               max_cpu_cores = excluded.max_cpu_cores,
               max_memory_bytes = excluded.max_memory_bytes,
               max_gpu_count = excluded.max_gpu_count,
               max_concurrent_jobs = excluded.max_concurrent_jobs",
            params![
                quota.actor,
                i64::try_from(quota.max_cpu_cores).unwrap_or(i64::MAX),
                i64::try_from(quota.max_memory_bytes).unwrap_or(i64::MAX),
                i64::try_from(quota.max_gpu_count).unwrap_or(i64::MAX),
                i64::try_from(quota.max_concurrent_jobs).unwrap_or(i64::MAX),
            ],
        )?;
        Ok(())
    }

    pub fn get_quota(&self, actor: &str) -> Result<Option<McpUserQuota>, ControlPlaneError> {
        let conn = self.conn.lock().expect("mcp auth lock poisoned");
        let row = conn
            .query_row(
                "SELECT max_cpu_cores, max_memory_bytes, max_gpu_count, max_concurrent_jobs
                 FROM mcp_quotas WHERE actor = ?1",
                params![actor],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, i64>(3)?,
                    ))
                },
            )
            .optional()?;
        Ok(row.map(|(c, m, g, j)| McpUserQuota {
            actor: actor.to_string(),
            max_cpu_cores: c.max(0) as u64,
            max_memory_bytes: m.max(0) as u64,
            max_gpu_count: g.max(0) as u64,
            max_concurrent_jobs: j.max(0) as u64,
        }))
    }

    pub fn grant_approval(
        &self,
        input: &GrantMcpApprovalInput<'_>,
    ) -> Result<(), ControlPlaneError> {
        if input.approval_id.trim().is_empty() || input.approved_by.trim().is_empty() {
            return Err(ControlPlaneError::Auth(
                "approval_id and approved_by must be non-empty".into(),
            ));
        }
        let conn = self.conn.lock().expect("mcp auth lock poisoned");
        conn.execute(
            "INSERT INTO mcp_approvals (approval_id, actor, operation, target_id, approved_by, expires_at, consumed_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL)
             ON CONFLICT(approval_id) DO UPDATE SET
               actor = excluded.actor,
               operation = excluded.operation,
               target_id = excluded.target_id,
               approved_by = excluded.approved_by,
               expires_at = excluded.expires_at,
               consumed_at = NULL",
            params![
                input.approval_id,
                input.actor,
                input.operation,
                input.target_id,
                input.approved_by,
                input.expires_at.to_string(),
            ],
        )?;
        Ok(())
    }

    fn consume_valid_approval(
        &self,
        approval_id: &str,
        actor: &str,
        operation: &str,
        target_id: &str,
        now: Timestamp,
    ) -> Result<String, ControlPlaneError> {
        let mut conn = self.conn.lock().expect("mcp auth lock poisoned");
        let tx = conn.transaction()?;
        let row = tx
            .query_row(
                "SELECT actor, operation, target_id, approved_by, expires_at, consumed_at
                 FROM mcp_approvals WHERE approval_id = ?1",
                params![approval_id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, Option<String>>(5)?,
                    ))
                },
            )
            .optional()?;
        let Some((ap_actor, ap_op, ap_target, approved_by, expires_s, consumed)) = row else {
            return Err(ControlPlaneError::Auth(format!(
                "missing or unknown approval `{approval_id}` for `{operation}`"
            )));
        };
        if consumed.is_some() {
            return Err(ControlPlaneError::Auth(format!(
                "approval `{approval_id}` already consumed"
            )));
        }
        if ap_actor != actor || ap_op != operation || (ap_target != "*" && ap_target != target_id) {
            return Err(ControlPlaneError::Auth(format!(
                "approval `{approval_id}` does not match actor `{actor}`, op `{operation}`, or target `{target_id}`"
            )));
        }
        let exp: Timestamp = expires_s
            .parse()
            .map_err(|_| ControlPlaneError::Auth("invalid approval expires_at timestamp".into()))?;
        if now >= exp {
            return Err(ControlPlaneError::Auth(format!(
                "approval `{approval_id}` expired at {expires_s}"
            )));
        }
        tx.execute(
            "UPDATE mcp_approvals SET consumed_at = ?2 WHERE approval_id = ?1",
            params![approval_id, now.to_string()],
        )?;
        tx.commit()?;
        Ok(approved_by)
    }

    fn lookup_submission_key(
        &self,
        idempotency_key: &str,
    ) -> Result<Option<(String, Uuid, String)>, ControlPlaneError> {
        let conn = self.conn.lock().expect("mcp auth lock poisoned");
        let row = conn
            .query_row(
                "SELECT actor, workload_id, pbs_job_id FROM mcp_submission_keys WHERE idempotency_key = ?1",
                params![idempotency_key],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)),
            )
            .optional()?;
        let Some((actor, wid_s, pbs_job_id)) = row else {
            return Ok(None);
        };
        let wid = Uuid::parse_str(&wid_s)
            .map_err(|_| ControlPlaneError::Auth("invalid recorded workload_id".into()))?;
        Ok(Some((actor, wid, pbs_job_id)))
    }

    fn record_submission_key(
        &self,
        idempotency_key: &str,
        actor: &str,
        workload_id: Uuid,
        pbs_job_id: &str,
        now: Timestamp,
    ) -> Result<(), ControlPlaneError> {
        let conn = self.conn.lock().expect("mcp auth lock poisoned");
        conn.execute(
            "INSERT INTO mcp_submission_keys (idempotency_key, actor, workload_id, pbs_job_id, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                idempotency_key,
                actor,
                workload_id.to_string(),
                pbs_job_id,
                now.to_string(),
            ],
        )?;
        Ok(())
    }
}

/// Sanitizes secrets (OAuth tokens, API keys, passwords, PEM private keys) and enforces output byte bounds.
#[must_use]
pub fn sanitize_and_bound_output(raw_json: &Value, max_bytes: usize) -> (String, bool) {
    let pretty = serde_json::to_string_pretty(raw_json).unwrap_or_else(|_| "{}".to_string());
    let mut scrubbed_lines = Vec::new();
    let mut in_pem = false;
    for line in pretty.lines() {
        if line.contains("BEGIN ") && line.contains("PRIVATE KEY") {
            scrubbed_lines.push("[REDACTED_PEM_PRIVATE_KEY]".to_string());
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
        scrubbed_lines.push(redact_secrets(line));
    }
    let redacted = scrubbed_lines.join("\n");
    if redacted.len() <= max_bytes {
        return (redacted, false);
    }

    let suffix = "\n... [TRUNCATED_TO_MCP_BOUND]";
    let keep = max_bytes.saturating_sub(suffix.len());
    let mut end = keep.min(redacted.len());
    while end > 0 && !redacted.is_char_boundary(end) {
        end -= 1;
    }
    (format!("{}{}", &redacted[..end], suffix), true)
}

#[derive(Debug, Clone, Deserialize)]
struct ValidateOrSubmitArgs {
    cluster_id: Option<Uuid>,
    tool_id: String,
    tool_version: Option<String>,
    image_ref: Option<String>,
    image_digest: String,
    queue: Option<String>,
    walltime_secs: Option<u64>,
    cpu_cores: u64,
    memory_bytes: u64,
    #[serde(default)]
    gpu_count: u64,
    #[serde(default)]
    source_revision: Option<String>,
    #[serde(default)]
    mounts: Vec<hpc_contracts::BindMountSpec>,
    #[serde(default)]
    network_mode: Option<NetworkMode>,
    #[serde(default)]
    privileged: Option<bool>,
    #[serde(default)]
    rootless: Option<bool>,
    #[serde(default)]
    cap_drop_all: Option<bool>,
    #[serde(default)]
    no_new_privileges: Option<bool>,
    #[serde(default)]
    idempotency_key: Option<String>,
    #[serde(default)]
    approval_id: Option<String>,
}

/// Active authenticated context binding the MCP stdio session to an actor, client, and cluster.
#[derive(Debug, Clone)]
pub struct McpServerConfig {
    pub active_client_id: Uuid,
    pub default_cluster_id: Uuid,
    pub max_output_bytes: usize,
}

pub struct McpServer<S: SchedulerAdapter> {
    pub store: ControllerStore,
    pub accounting: AccountingLedger,
    pub auth: McpAuthStore,
    pub scheduler: S,
    pub registry: Option<ToolRegistry>,
    pub config: McpServerConfig,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FramingMode {
    Newline,
    ContentLength,
}

impl<S: SchedulerAdapter> McpServer<S> {
    fn current_timestamp() -> Timestamp {
        Timestamp::now()
    }

    /// Serves JSON-RPC 2.0 MCP requests over stdin/stdout until EOF.
    pub fn serve_stdio<R: BufRead, W: Write>(
        &self,
        mut reader: R,
        mut writer: W,
    ) -> Result<(), ControlPlaneError> {
        let mut detected_framing: Option<FramingMode> = None;

        while let Some((msg_bytes, framing)) = read_next_message(&mut reader)? {
            let mode = *detected_framing.get_or_insert(framing);
            let req: Value = match serde_json::from_slice(&msg_bytes) {
                Ok(v) => v,
                Err(e) => {
                    let err_resp = json!({
                        "jsonrpc": "2.0",
                        "id": Value::Null,
                        "error": { "code": -32700, "message": format!("parse error: {e}") }
                    });
                    write_framed_message(&mut writer, &err_resp, mode)?;
                    continue;
                }
            };

            if let Some(resp) = self.handle_jsonrpc(&req, Self::current_timestamp()) {
                write_framed_message(&mut writer, &resp, mode)?;
            }
        }
        Ok(())
    }

    /// Processes a single JSON-RPC 2.0 request (`None` for notifications with omitted `id`).
    pub fn handle_jsonrpc(&self, req: &Value, now: Timestamp) -> Option<Value> {
        let id = req.get("id").cloned();
        let method = req.get("method").and_then(Value::as_str).unwrap_or("");
        let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

        // Notifications without `id` do not receive a JSON-RPC response.
        if id.is_none() && method.starts_with("notifications/") {
            return None;
        }
        let resp_id = id.unwrap_or(Value::Null);

        let result_or_err: Result<Value, (i64, String)> = match method {
            "initialize" => Ok(json!({
                "protocolVersion": MCP_PROTOCOL_VERSION,
                "capabilities": {
                    "tools": { "listChanged": false }
                },
                "serverInfo": {
                    "name": "cuprum-hpc-mcp",
                    "version": env!("CARGO_PKG_VERSION")
                },
                "instructions": "Cuprum HPC MCP server. Read-only inspection requires read_only scope; submit_workload and cancel_workload require submit/admin scope, cluster ACL, quota, policy, idempotency_key, and explicit approval_id."
            })),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": mcp_tool_catalog() })),
            "tools/call" => self.handle_tools_call(&params, now),
            other => Err((-32601, format!("method `{other}` not found"))),
        };

        Some(match result_or_err {
            Ok(result) => json!({
                "jsonrpc": "2.0",
                "id": resp_id,
                "result": result,
            }),
            Err((code, message)) => json!({
                "jsonrpc": "2.0",
                "id": resp_id,
                "error": {
                    "code": code,
                    "message": sanitize_and_bound_output(&json!({"error": message}), 4096).0,
                }
            }),
        })
    }

    fn authenticate_client(
        &self,
        cluster_id: Option<Uuid>,
        required_mutation: bool,
        op_label: &str,
        now: Timestamp,
    ) -> Result<McpClientRecord, (i64, String)> {
        let client = self
            .auth
            .get_client(self.config.active_client_id)
            .map_err(|e| (-32603, e.to_string()))?
            .ok_or_else(|| {
                let _ = self.store.record_audit_event(
                    self.config.default_cluster_id,
                    "mcp_auth_denied",
                    &self.config.active_client_id.to_string(),
                    &format!("unknown MCP client attempted `{op_label}`"),
                    now,
                );
                (-32001, "unauthorized MCP client".to_string())
            })?;

        if let Some(revoked) = &client.revoked_at {
            let _ = self.store.record_audit_event(
                self.config.default_cluster_id,
                "mcp_auth_denied",
                &client.actor,
                &format!("revoked MCP client attempted `{op_label}` (revoked_at={revoked})"),
                now,
            );
            return Err((
                -32001,
                format!("MCP client `{}` is revoked", client.client_id),
            ));
        }

        if required_mutation && !client.scope.can_mutate() {
            let _ = self.store.record_audit_event(
                cluster_id.unwrap_or(self.config.default_cluster_id),
                "mcp_scope_denied",
                &client.actor,
                &format!("read_only client attempted mutation `{op_label}`"),
                now,
            );
            return Err((
                -32003,
                format!(
                    "permission denied: scope `{}` cannot invoke mutating tool `{op_label}`",
                    client.scope.as_str()
                ),
            ));
        }

        if let Some(target_cluster) = cluster_id {
            if !client.allowed_clusters.contains(&target_cluster) {
                let _ = self.store.record_audit_event(
                    target_cluster,
                    "mcp_acl_denied",
                    &client.actor,
                    &format!("client denied cluster ACL on `{target_cluster}` for `{op_label}`"),
                    now,
                );
                return Err((
                    -32003,
                    format!("cluster ACL denied for cluster `{target_cluster}`"),
                ));
            }
        }

        Ok(client)
    }

    fn handle_tools_call(&self, params: &Value, now: Timestamp) -> Result<Value, (i64, String)> {
        let tool_name = params
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| (-32602, "missing `name` in tools/call".to_string()))?;
        let args = params
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| json!({}));

        let is_mutation = matches!(tool_name, "submit_workload" | "cancel_workload");
        let requested_cluster = args
            .get("cluster_id")
            .and_then(Value::as_str)
            .and_then(|s| Uuid::parse_str(s).ok());
        let client = self.authenticate_client(requested_cluster, is_mutation, tool_name, now)?;

        let tool_res: Result<Value, String> = match tool_name {
            "list_clusters" => self.tool_list_clusters(&client),
            "list_nodes" => self.tool_list_nodes(&args, now),
            "get_node_resources" => self.tool_get_node_resources(&args, now),
            "get_cluster_capacity" => self.tool_get_cluster_capacity(&args, now),
            "list_queues" => self
                .scheduler
                .list_partitions_or_queues()
                .map(|q| json!({ "queues": q }))
                .map_err(|e| e.to_string()),
            "list_jobs" => self.tool_list_jobs(&args),
            "get_job_status" => self.tool_get_job_status(&args),
            "get_job_allocation" => self.tool_get_job_allocation(&args),
            "get_resource_utilization" => self.tool_get_resource_utilization(&args),
            "search_engineering_tools" => self.tool_search_engineering_tools(&args),
            "get_execution_provenance" => self.tool_get_execution_provenance(&args),
            "estimate_workload_requirements" => self.tool_estimate_workload(&args),
            "validate_workload_request" => self.tool_validate_workload(&args, &client),
            "submit_workload" => self.tool_submit_workload(&args, &client, now),
            "cancel_workload" => self.tool_cancel_workload(&args, &client, now),
            unknown => {
                let _ = self.store.record_audit_event(
                    requested_cluster.unwrap_or(self.config.default_cluster_id),
                    "mcp_tool_rejected",
                    &client.actor,
                    &format!("disallowed/unregistered tool `{unknown}` rejected"),
                    now,
                );
                return Err((
                    -32601,
                    format!("tool `{unknown}` is not permitted or does not exist"),
                ));
            }
        };

        let bound = self
            .config
            .max_output_bytes
            .clamp(512, MAX_MCP_TOOL_OUTPUT_BYTES);

        match tool_res {
            Ok(payload) => {
                let (text, truncated) = sanitize_and_bound_output(&payload, bound);
                Ok(json!({
                    "content": [{ "type": "text", "text": text }],
                    "isError": false,
                    "truncated": truncated,
                }))
            }
            Err(err_msg) => {
                let (text, truncated) =
                    sanitize_and_bound_output(&json!({ "error": err_msg }), bound);
                Ok(json!({
                    "content": [{ "type": "text", "text": text }],
                    "isError": true,
                    "truncated": truncated,
                }))
            }
        }
    }

    fn tool_list_clusters(&self, client: &McpClientRecord) -> Result<Value, String> {
        let all = self.store.list_clusters().map_err(|e| e.to_string())?;
        let filtered: Vec<_> = all
            .into_iter()
            .filter(|c| client.allowed_clusters.contains(&c.cluster_id))
            .collect();
        Ok(json!({ "clusters": filtered }))
    }

    fn tool_list_nodes(&self, args: &Value, now: Timestamp) -> Result<Value, String> {
        let cluster_filter = args
            .get("cluster_id")
            .and_then(Value::as_str)
            .map(|s| Uuid::parse_str(s).map_err(|e| format!("invalid cluster_id: {e}")))
            .transpose()?;
        let nodes = self
            .store
            .list_nodes_with_staleness(now, DEFAULT_HEARTBEAT_STALE_SECS)
            .map_err(|e| e.to_string())?;
        let filtered: Vec<_> = nodes
            .into_iter()
            .filter(|n| cluster_filter.is_none_or(|cid| n.cluster_id == cid))
            .collect();
        Ok(json!({ "nodes": filtered }))
    }

    fn tool_get_node_resources(&self, args: &Value, now: Timestamp) -> Result<Value, String> {
        let raw_nid = args
            .get("node_id")
            .and_then(Value::as_str)
            .ok_or_else(|| "missing `node_id`".to_string())?;
        let node_id = Uuid::parse_str(raw_nid).map_err(|e| format!("invalid node_id: {e}"))?;
        let nodes = self
            .store
            .list_nodes_with_staleness(now, DEFAULT_HEARTBEAT_STALE_SECS)
            .map_err(|e| e.to_string())?;
        let node = nodes
            .into_iter()
            .find(|n| n.node_id == node_id)
            .ok_or_else(|| format!("node `{node_id}` not found"))?;
        let cap_opt = self
            .store
            .get_node_capability_json(node_id)
            .map_err(|e| e.to_string())?;
        let samples = self
            .accounting
            .list_samples(Some(node_id))
            .map_err(|e| e.to_string())?;
        let capability = cap_opt.and_then(|(generation, raw_json, updated_at)| {
            serde_json::from_str::<Value>(&raw_json)
                .ok()
                .map(|inv| json!({ "generation": generation, "updated_at": updated_at, "inventory": inv }))
        });
        Ok(json!({
            "node": node,
            "capability": capability,
            "recent_samples": samples,
        }))
    }

    fn tool_get_cluster_capacity(&self, args: &Value, now: Timestamp) -> Result<Value, String> {
        let target_cluster = args
            .get("cluster_id")
            .and_then(Value::as_str)
            .map(|s| Uuid::parse_str(s).map_err(|e| format!("invalid cluster_id: {e}")))
            .transpose()?
            .unwrap_or(self.config.default_cluster_id);
        let nodes = self
            .store
            .list_nodes_with_staleness(now, DEFAULT_HEARTBEAT_STALE_SECS)
            .map_err(|e| e.to_string())?;
        let vnodes = self.scheduler.list_nodes().map_err(|e| e.to_string())?;

        let cluster_nodes: Vec<_> = nodes
            .into_iter()
            .filter(|n| n.cluster_id == target_cluster)
            .collect();
        let allocatable_agents = cluster_nodes.iter().filter(|n| n.allocatable).count();
        let total_vnode_cpus: u32 = vnodes.iter().map(|v| v.cpus).sum();
        let total_vnode_mem_mb: u64 = vnodes.iter().map(|v| v.memory_mb).sum();
        let total_vnode_gpus: u32 = vnodes.iter().map(|v| v.gpus).sum();

        Ok(json!({
            "cluster_id": target_cluster,
            "registered_nodes": cluster_nodes.len(),
            "allocatable_nodes": allocatable_agents,
            "scheduler_vnodes": vnodes.len(),
            "scheduler_capacity": {
                "cpu_cores": total_vnode_cpus,
                "memory_mb": total_vnode_mem_mb,
                "gpu_count": total_vnode_gpus,
                "quality": ResourceQuality::SchedulerConfirmed,
            }
        }))
    }

    fn tool_list_jobs(&self, args: &Value) -> Result<Value, String> {
        let user = args.get("submitting_user").and_then(Value::as_str);
        let jobs = self.scheduler.list_jobs(user).map_err(|e| e.to_string())?;
        Ok(json!({ "jobs": jobs }))
    }

    fn tool_get_job_status(&self, args: &Value) -> Result<Value, String> {
        let pbs_id = args
            .get("pbs_job_id")
            .and_then(Value::as_str)
            .ok_or_else(|| "missing `pbs_job_id`".to_string())?;
        let job = self
            .scheduler
            .get_job(&SchedulerJobId(pbs_id.to_string()))
            .map_err(|e| e.to_string())?;
        serde_json::to_value(&job).map_err(|e| e.to_string())
    }

    fn tool_get_job_allocation(&self, args: &Value) -> Result<Value, String> {
        let pbs_id = args
            .get("pbs_job_id")
            .and_then(Value::as_str)
            .ok_or_else(|| "missing `pbs_job_id`".to_string())?;
        let alloc = self
            .scheduler
            .get_allocation(&SchedulerJobId(pbs_id.to_string()))
            .map_err(|e| e.to_string())?;
        Ok(json!({ "allocation": alloc }))
    }

    fn tool_get_resource_utilization(&self, args: &Value) -> Result<Value, String> {
        let scope_id = args
            .get("scope_id")
            .and_then(Value::as_str)
            .map(|s| Uuid::parse_str(s).map_err(|e| format!("invalid scope_id: {e}")))
            .transpose()?;
        let samples = self
            .accounting
            .list_samples(scope_id)
            .map_err(|e| e.to_string())?;
        Ok(json!({ "samples": samples }))
    }

    fn tool_search_engineering_tools(&self, args: &Value) -> Result<Value, String> {
        let query = args
            .get("query")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let limit = args
            .get("limit")
            .and_then(Value::as_u64)
            .map(|n| usize::try_from(n).unwrap_or(20))
            .unwrap_or(20)
            .clamp(1, 50);

        let Some(reg) = &self.registry else {
            return Ok(json!({ "tools": [], "registry_loaded": false }));
        };
        let mut matches = Vec::new();
        for cat in &reg.categories {
            for t in &cat.tools {
                let hay = format!(
                    "{} {} {} {} {}",
                    t.tool_id, t.name, t.subcategory, t.purpose, cat.category_id
                )
                .to_ascii_lowercase();
                if query.is_empty() || hay.contains(&query) {
                    matches.push(json!({
                        "tool_id": t.tool_id,
                        "name": t.name,
                        "category_id": cat.category_id,
                        "version": t.version.latest_stable,
                        "verification_status": t.verification.status,
                    }));
                    if matches.len() >= limit {
                        break;
                    }
                }
            }
            if matches.len() >= limit {
                break;
            }
        }
        Ok(json!({ "tools": matches, "registry_loaded": true }))
    }

    fn tool_get_execution_provenance(&self, args: &Value) -> Result<Value, String> {
        let raw_wid = args
            .get("workload_id")
            .and_then(Value::as_str)
            .ok_or_else(|| "missing `workload_id`".to_string())?;
        let wid = Uuid::parse_str(raw_wid).map_err(|e| format!("invalid workload_id: {e}"))?;
        let summary = self
            .accounting
            .get_workload_summary(wid)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("workload `{wid}` provenance not found"))?;
        serde_json::to_value(&summary).map_err(|e| e.to_string())
    }

    fn tool_estimate_workload(&self, args: &Value) -> Result<Value, String> {
        let tool_id = args
            .get("tool_id")
            .and_then(Value::as_str)
            .ok_or_else(|| "missing `tool_id`".to_string())?;
        let requested_cpus = args.get("cpu_cores").and_then(Value::as_u64).unwrap_or(2);
        let requested_mem = args
            .get("memory_bytes")
            .and_then(Value::as_u64)
            .unwrap_or(4 * 1024 * 1024 * 1024);

        let reg_hint = self.registry.as_ref().and_then(|reg| {
            reg.categories
                .iter()
                .flat_map(|c| c.tools.iter())
                .find(|t| t.tool_id == tool_id)
                .map(|t| {
                    json!({
                        "minimum_cpu_cores": t.hardware_requirements.minimum_cpu_cores,
                        "recommended_ram_mb": t.hardware_requirements.recommended_ram_mb,
                        "gpu_required": t.hardware_requirements.gpu_required,
                        "version": t.version.latest_stable,
                    })
                })
        });
        Ok(json!({
            "tool_id": tool_id,
            "estimated_resources": {
                "cpu_cores": requested_cpus.max(1),
                "memory_bytes": requested_mem.max(1),
                "gpu_count": 0,
            },
            "quality": ResourceQuality::Estimated,
            "registry_hint": reg_hint,
        }))
    }

    fn parse_and_validate_workload(
        &self,
        args: &Value,
        client: &McpClientRecord,
    ) -> Result<
        (
            Uuid,
            ValidateOrSubmitArgs,
            ResourceVector,
            RootlessPodmanJobPolicy,
        ),
        String,
    > {
        let parsed: ValidateOrSubmitArgs = serde_json::from_value(args.clone())
            .map_err(|e| format!("invalid workload spec: {e}"))?;
        let cluster_id = parsed.cluster_id.unwrap_or(self.config.default_cluster_id);
        if !client.allowed_clusters.contains(&cluster_id) {
            return Err(format!("cluster ACL denied for `{cluster_id}`"));
        }
        validate_submitting_user(&client.actor).map_err(|e| e.to_string())?;
        if parsed.tool_id.trim().is_empty() {
            return Err("tool_id cannot be empty".to_string());
        }
        if !is_valid_sha256_ref(&parsed.image_digest) {
            return Err(format!(
                "image_digest must be pinned `sha256:<64 hex>`, got `{}`",
                parsed.image_digest
            ));
        }

        let requested = ResourceVector {
            cpu_cores: parsed.cpu_cores,
            memory_bytes: parsed.memory_bytes,
            gpu_count: parsed.gpu_count,
            scratch_bytes: None,
        };
        requested.validate().map_err(|e| e.to_string())?;

        let policy = RootlessPodmanJobPolicy {
            rootless: parsed.rootless.unwrap_or(true),
            privileged: parsed.privileged.unwrap_or(false),
            cap_drop_all: parsed.cap_drop_all.unwrap_or(true),
            no_new_privileges: parsed.no_new_privileges.unwrap_or(true),
            network_mode: parsed.network_mode.unwrap_or(NetworkMode::None),
            mounts: parsed.mounts.clone(),
        };
        policy.validate().map_err(|e| e.to_string())?;

        if let Some(quota) = self
            .auth
            .get_quota(&client.actor)
            .map_err(|e| e.to_string())?
        {
            if requested.cpu_cores > quota.max_cpu_cores
                || requested.memory_bytes > quota.max_memory_bytes
                || requested.gpu_count > quota.max_gpu_count
            {
                return Err(format!(
                    "quota exceeded for `{}`: requested=({} cpu, {} bytes, {} gpu), limit=({} cpu, {} bytes, {} gpu)",
                    client.actor,
                    requested.cpu_cores,
                    requested.memory_bytes,
                    requested.gpu_count,
                    quota.max_cpu_cores,
                    quota.max_memory_bytes,
                    quota.max_gpu_count
                ));
            }
            let active_jobs = self
                .scheduler
                .list_jobs(Some(&client.actor))
                .map_err(|e| e.to_string())?
                .into_iter()
                .filter(|j| !j.normalized_state.is_terminal())
                .count() as u64;
            if active_jobs >= quota.max_concurrent_jobs {
                return Err(format!(
                    "concurrent job quota exceeded for `{}` ({active_jobs}/{})",
                    client.actor, quota.max_concurrent_jobs
                ));
            }
        }

        Ok((cluster_id, parsed, requested, policy))
    }

    fn tool_validate_workload(
        &self,
        args: &Value,
        client: &McpClientRecord,
    ) -> Result<Value, String> {
        let (cluster_id, parsed, requested, policy) =
            self.parse_and_validate_workload(args, client)?;
        Ok(json!({
            "valid": true,
            "cluster_id": cluster_id,
            "submitting_user": client.actor,
            "tool_id": parsed.tool_id,
            "image_digest": parsed.image_digest,
            "requested": requested,
            "execution_policy": policy,
        }))
    }

    fn tool_submit_workload(
        &self,
        args: &Value,
        client: &McpClientRecord,
        now: Timestamp,
    ) -> Result<Value, String> {
        let (cluster_id, parsed, requested, _policy) =
            match self.parse_and_validate_workload(args, client) {
                Ok(v) => v,
                Err(reason) => {
                    let _ = self.store.record_audit_event(
                        self.config.default_cluster_id,
                        "mcp_submit_rejected",
                        &client.actor,
                        &reason,
                        now,
                    );
                    return Err(reason);
                }
            };

        let raw_idem = parsed
            .idempotency_key
            .as_deref()
            .ok_or_else(|| "submit_workload requires explicit `idempotency_key`".to_string())?;
        let idem_key = SubmissionIdempotencyKey::new(raw_idem).map_err(|e| e.to_string())?;

        // Check idempotency before consuming approval so safe replays remain idempotent!
        if let Some((prev_actor, prev_wid, prev_pbs_id)) = self
            .auth
            .lookup_submission_key(idem_key.as_str())
            .map_err(|e| e.to_string())?
        {
            if prev_actor != client.actor {
                return Err(format!(
                    "idempotency_key `{}` already owned by another actor",
                    idem_key.as_str()
                ));
            }
            let _ = self.store.record_audit_event(
                cluster_id,
                "mcp_submit_idempotent_replay",
                &client.actor,
                &format!("replayed workload `{prev_wid}` / PBS `{prev_pbs_id}`"),
                now,
            );
            return Ok(json!({
                "idempotent_replay": true,
                "workload_id": prev_wid,
                "pbs_job_id": prev_pbs_id,
                "submitting_user": client.actor,
            }));
        }

        let approval_id = parsed
            .approval_id
            .as_deref()
            .ok_or_else(|| "submit_workload requires explicit `approval_id`".to_string())?;
        let approved_by = match self.auth.consume_valid_approval(
            approval_id,
            &client.actor,
            "submit_workload",
            idem_key.as_str(),
            now,
        ) {
            Ok(by) => by,
            Err(e) => {
                let reason = e.to_string();
                let _ = self.store.record_audit_event(
                    cluster_id,
                    "mcp_approval_denied",
                    &client.actor,
                    &reason,
                    now,
                );
                return Err(reason);
            }
        };

        let workload_id = Uuid::new_v4();
        let queue = parsed.queue.unwrap_or_else(|| "workq".to_string());
        let walltime_secs = parsed.walltime_secs.unwrap_or(1800).clamp(60, 86_400);

        let sub_spec = HpcJobSubmissionSpec {
            workload_id,
            submitting_user: client.actor.clone(),
            idempotency_key: idem_key.clone(),
            queue,
            walltime_secs,
            requested_resources: requested.clone(),
            image_digest: parsed.image_digest.clone(),
        };
        let job_rec = self.scheduler.submit_job(&sub_spec).map_err(|e| {
            let _ = self.store.record_audit_event(
                cluster_id,
                "mcp_submit_scheduler_error",
                &client.actor,
                &e.to_string(),
                now,
            );
            e.to_string()
        })?;
        let pbs_job_id = job_rec
            .pbs_job_id
            .clone()
            .ok_or_else(|| "scheduler returned missing pbs_job_id".to_string())?;

        let tool_version = parsed.tool_version.as_deref().unwrap_or("pinned");
        let source_rev = parsed.source_revision.as_deref().unwrap_or("mcp-submitted");
        let image_ref = parsed.image_ref.as_deref().unwrap_or(&parsed.image_digest);

        self.accounting
            .register_workload(&RegisterWorkloadInput {
                workload_id,
                cluster_id,
                submitting_user: &client.actor,
                idempotency_key: idem_key.as_str(),
                tool_id: &parsed.tool_id,
                tool_version,
                image_digest: &parsed.image_digest,
                source_revision: source_rev,
                requested: &requested,
                created_at: now,
            })
            .map_err(|e| e.to_string())?;

        self.accounting
            .record_attempt_provenance(&RecordAttemptProvenanceInput {
                workload_id,
                cluster_id,
                attempt_number: 1,
                submitting_user: &client.actor,
                pbs_job_id: Some(&pbs_job_id),
                raw_pbs_state: job_rec.raw_pbs_state.as_deref(),
                normalized_state: job_rec.normalized_state,
                assigned_vnodes: &[],
                allocated_resources: None,
                node_id: None,
                image_ref,
                image_digest: &parsed.image_digest,
                tool_id: &parsed.tool_id,
                tool_version,
                source_revision: source_rev,
                artifacts: &[],
                exit_code: None,
                cleanup_executed: false,
                started_at: now,
                completed_at: None,
            })
            .map_err(|e| e.to_string())?;

        self.auth
            .record_submission_key(
                idem_key.as_str(),
                &client.actor,
                workload_id,
                &pbs_job_id,
                now,
            )
            .map_err(|e| e.to_string())?;

        let _ = self.store.record_audit_event(
            cluster_id,
            "mcp_workload_submitted",
            &client.actor,
            &format!(
                "workload `{workload_id}` submitted via OpenPBS job `{pbs_job_id}` (approved_by={approved_by}, approval={approval_id})"
            ),
            now,
        );

        Ok(json!({
            "idempotent_replay": false,
            "workload_id": workload_id,
            "pbs_job_id": pbs_job_id,
            "normalized_state": job_rec.normalized_state,
            "submitting_user": client.actor,
            "approved_by": approved_by,
        }))
    }

    fn tool_cancel_workload(
        &self,
        args: &Value,
        client: &McpClientRecord,
        now: Timestamp,
    ) -> Result<Value, String> {
        let pbs_job_id = args
            .get("pbs_job_id")
            .and_then(Value::as_str)
            .ok_or_else(|| "cancel_workload requires `pbs_job_id`".to_string())?;
        let approval_id = args
            .get("approval_id")
            .and_then(Value::as_str)
            .ok_or_else(|| "cancel_workload requires explicit `approval_id`".to_string())?;

        let approved_by = match self.auth.consume_valid_approval(
            approval_id,
            &client.actor,
            "cancel_workload",
            pbs_job_id,
            now,
        ) {
            Ok(by) => by,
            Err(e) => {
                let reason = e.to_string();
                let _ = self.store.record_audit_event(
                    self.config.default_cluster_id,
                    "mcp_cancel_approval_denied",
                    &client.actor,
                    &reason,
                    now,
                );
                return Err(reason);
            }
        };

        let cancelled = self
            .scheduler
            .cancel_job(&SchedulerJobId(pbs_job_id.to_string()), &client.actor)
            .map_err(|e| e.to_string())?;

        let _ = self.store.record_audit_event(
            self.config.default_cluster_id,
            "mcp_workload_cancelled",
            &client.actor,
            &format!("cancelled PBS job `{pbs_job_id}` (approved_by={approved_by})"),
            now,
        );

        Ok(json!({
            "pbs_job_id": pbs_job_id,
            "normalized_state": cancelled.normalized_state,
            "approved_by": approved_by,
        }))
    }
}

fn read_next_message<R: BufRead>(
    reader: &mut R,
) -> Result<Option<(Vec<u8>, FramingMode)>, ControlPlaneError> {
    loop {
        let mut first_line = String::new();
        let n = reader.read_line(&mut first_line)?;
        if n == 0 {
            return Ok(None);
        }
        let trimmed = first_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some((hdr, val)) = trimmed.split_once(':') {
            if hdr.eq_ignore_ascii_case("Content-Length") {
                let len: usize = val.trim().parse().map_err(|_| {
                    ControlPlaneError::Contract(ContractError::InvalidManifest(
                        "invalid Content-Length header".into(),
                    ))
                })?;
                if len > 4 * 1024 * 1024 {
                    return Err(ControlPlaneError::Contract(ContractError::InvalidManifest(
                        "MCP frame exceeds 4 MiB limit".into(),
                    )));
                }
                loop {
                    let mut hdr_line = String::new();
                    let hn = reader.read_line(&mut hdr_line)?;
                    if hn == 0 || hdr_line.trim().is_empty() {
                        break;
                    }
                }
                let mut buf = vec![0u8; len];
                reader.read_exact(&mut buf)?;
                return Ok(Some((buf, FramingMode::ContentLength)));
            }
        }
        return Ok(Some((trimmed.as_bytes().to_vec(), FramingMode::Newline)));
    }
}

fn write_framed_message<W: Write>(
    writer: &mut W,
    msg: &Value,
    mode: FramingMode,
) -> Result<(), ControlPlaneError> {
    let payload = serde_json::to_vec(msg)?;
    match mode {
        FramingMode::Newline => {
            writer.write_all(&payload)?;
            writer.write_all(b"\n")?;
        }
        FramingMode::ContentLength => {
            write!(writer, "Content-Length: {}\r\n\r\n", payload.len())?;
            writer.write_all(&payload)?;
        }
    }
    writer.flush()?;
    Ok(())
}

/// Returns the versioned MCP tool definitions (`read_only`, `planning`, and `mutation` tools).
#[must_use]
pub fn mcp_tool_catalog() -> Vec<Value> {
    vec![
        tool_def("list_clusters", "List clusters permitted by the actor ACL", json!({"type":"object","additionalProperties":false})),
        tool_def("list_nodes", "List registered cluster nodes with heartbeat staleness", json!({"type":"object","properties":{"cluster_id":{"type":"string"}},"additionalProperties":false})),
        tool_def("get_node_resources", "Inspect node capability inventory and bounded utilization samples", json!({"type":"object","required":["node_id"],"properties":{"node_id":{"type":"string"}},"additionalProperties":false})),
        tool_def("get_cluster_capacity", "Inspect allocatable nodes and OpenPBS scheduler capacity", json!({"type":"object","properties":{"cluster_id":{"type":"string"}},"additionalProperties":false})),
        tool_def("list_queues", "List OpenPBS queues from authoritative scheduler", json!({"type":"object","additionalProperties":false})),
        tool_def("list_jobs", "List OpenPBS jobs (optionally filtered by submitting_user)", json!({"type":"object","properties":{"submitting_user":{"type":"string"}},"additionalProperties":false})),
        tool_def("get_job_status", "Inspect normalized and raw OpenPBS status for a job", json!({"type":"object","required":["pbs_job_id"],"properties":{"pbs_job_id":{"type":"string"}},"additionalProperties":false})),
        tool_def("get_job_allocation", "Inspect scheduler-confirmed allocation and vnodes for a job", json!({"type":"object","required":["pbs_job_id"],"properties":{"pbs_job_id":{"type":"string"}},"additionalProperties":false})),
        tool_def("get_resource_utilization", "Read bounded telemetry samples with explicit Unknown/Stale semantics", json!({"type":"object","properties":{"scope_id":{"type":"string"}},"additionalProperties":false})),
        tool_def("search_engineering_tools", "Search Cuprum engineering tool catalog metadata", json!({"type":"object","properties":{"query":{"type":"string"},"limit":{"type":"integer"}},"additionalProperties":false})),
        tool_def("get_execution_provenance", "Inspect persisted OpenPBS, image digest, tool, and artifact hashes", json!({"type":"object","required":["workload_id"],"properties":{"workload_id":{"type":"string"}},"additionalProperties":false})),
        tool_def("estimate_workload_requirements", "Estimate CPU/memory requirements without scheduling", json!({"type":"object","required":["tool_id"],"properties":{"tool_id":{"type":"string"},"cpu_cores":{"type":"integer"},"memory_bytes":{"type":"integer"}},"additionalProperties":false})),
        tool_def("validate_workload_request", "Validate digest pin, rootless Podman policy, quotas, and cluster ACL without submitting", json!({"type":"object","required":["tool_id","image_digest","cpu_cores","memory_bytes"],"properties":{"cluster_id":{"type":"string"},"tool_id":{"type":"string"},"image_digest":{"type":"string"},"cpu_cores":{"type":"integer"},"memory_bytes":{"type":"integer"},"gpu_count":{"type":"integer"}},"additionalProperties":true})),
        tool_def("submit_workload", "Submit a policy-validated workload to OpenPBS (requires submit/admin scope, quota, idempotency_key, approval_id)", json!({"type":"object","required":["tool_id","image_digest","cpu_cores","memory_bytes","idempotency_key","approval_id"],"properties":{"cluster_id":{"type":"string"},"tool_id":{"type":"string"},"image_digest":{"type":"string"},"cpu_cores":{"type":"integer"},"memory_bytes":{"type":"integer"},"idempotency_key":{"type":"string"},"approval_id":{"type":"string"}},"additionalProperties":true})),
        tool_def("cancel_workload", "Cancel an OpenPBS job (requires submit/admin scope and approval_id)", json!({"type":"object","required":["pbs_job_id","approval_id"],"properties":{"pbs_job_id":{"type":"string"},"approval_id":{"type":"string"}},"additionalProperties":false})),
    ]
}

fn tool_def(name: &str, description: &str, input_schema: Value) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": input_schema,
    })
}

/// Loads `ToolRegistry` JSON if readable (returns `None` cleanly when absent).
#[must_use]
pub fn load_registry_if_present(path: Option<&Path>) -> Option<ToolRegistry> {
    let default_rel = Path::new("registry/data/electronics-tools.json");
    let chosen = path.or_else(|| default_rel.exists().then_some(default_rel))?;
    let raw = std::fs::read_to_string(chosen).ok()?;
    serde_json::from_str(&raw).ok()
}

/// Minimal stateful OpenPBS adapter used only when explicitly requested via `--mock-openpbs`
/// for isolated local/CI qualification where an OpenPBS daemon is not installed.
#[derive(Debug, Default)]
pub struct LocalLabOpenPbsAdapter {
    jobs: Mutex<Vec<hpc_contracts::SchedulerJobRecord>>,
}

impl LocalLabOpenPbsAdapter {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

impl SchedulerAdapter for LocalLabOpenPbsAdapter {
    fn discover_capabilities(&self) -> Result<hpc_contracts::SchedulerCapabilities, ContractError> {
        Ok(hpc_contracts::SchedulerCapabilities {
            scheduler_type: "openpbs".to_string(),
            version: "23.06.06".to_string(),
            supports_per_user_submission: true,
            supports_gpu_resources: false,
        })
    }

    fn list_partitions_or_queues(&self) -> Result<Vec<hpc_contracts::QueueSpec>, ContractError> {
        Ok(vec![hpc_contracts::QueueSpec {
            name: "workq".to_string(),
            enabled: true,
            started: true,
            max_walltime_secs: 86_400,
        }])
    }

    fn list_nodes(&self) -> Result<Vec<hpc_contracts::VnodeSpec>, ContractError> {
        Ok(vec![hpc_contracts::VnodeSpec {
            name: "exec-01".to_string(),
            node_id: Uuid::nil(),
            cpus: 8,
            memory_mb: 16384,
            gpus: 0,
            gpu_labels: None,
        }])
    }

    fn submit_job(
        &self,
        spec: &HpcJobSubmissionSpec,
    ) -> Result<hpc_contracts::SchedulerJobRecord, ContractError> {
        validate_submitting_user(&spec.submitting_user)?;
        let mut guard = self.jobs.lock().expect("lab scheduler lock poisoned");
        let next_num = guard.len() + 1;
        let rec = hpc_contracts::SchedulerJobRecord {
            pbs_job_id: Some(format!("{next_num}.cuprum-lab")),
            raw_pbs_state: Some("Q".to_string()),
            normalized_state: HpcJobState::Pending,
        };
        guard.push(rec.clone());
        Ok(rec)
    }

    fn get_job(
        &self,
        job_id: &SchedulerJobId,
    ) -> Result<hpc_contracts::SchedulerJobRecord, ContractError> {
        let guard = self.jobs.lock().expect("lab scheduler lock poisoned");
        guard
            .iter()
            .find(|j| j.pbs_job_id.as_deref() == Some(job_id.0.as_str()))
            .cloned()
            .ok_or_else(|| ContractError::Scheduler(format!("job `{}` not found", job_id.0)))
    }

    fn list_jobs(
        &self,
        _submitting_user: Option<&str>,
    ) -> Result<Vec<hpc_contracts::SchedulerJobRecord>, ContractError> {
        Ok(self
            .jobs
            .lock()
            .expect("lab scheduler lock poisoned")
            .clone())
    }

    fn cancel_job(
        &self,
        job_id: &SchedulerJobId,
        requesting_user: &str,
    ) -> Result<hpc_contracts::SchedulerJobRecord, ContractError> {
        validate_submitting_user(requesting_user)?;
        let mut guard = self.jobs.lock().expect("lab scheduler lock poisoned");
        let job = guard
            .iter_mut()
            .find(|j| j.pbs_job_id.as_deref() == Some(job_id.0.as_str()))
            .ok_or_else(|| ContractError::Scheduler(format!("job `{}` not found", job_id.0)))?;
        job.raw_pbs_state = Some("X".to_string());
        job.normalized_state = HpcJobState::Cancelled;
        Ok(job.clone())
    }

    fn get_allocation(
        &self,
        job_id: &SchedulerJobId,
    ) -> Result<Option<hpc_contracts::AllocationSpec>, ContractError> {
        let guard = self.jobs.lock().expect("lab scheduler lock poisoned");
        if guard
            .iter()
            .any(|j| j.pbs_job_id.as_deref() == Some(job_id.0.as_str()))
        {
            Ok(None)
        } else {
            Err(ContractError::Scheduler(format!(
                "job `{}` not found",
                job_id.0
            )))
        }
    }

    fn reconcile(
        &self,
        _known_keys: &[SubmissionIdempotencyKey],
    ) -> Result<Vec<hpc_contracts::SchedulerJobRecord>, ContractError> {
        Ok(self
            .jobs
            .lock()
            .expect("lab scheduler lock poisoned")
            .clone())
    }
}
