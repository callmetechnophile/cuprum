//! Controller-local SQLite persistence (`ADR-011`, `H5`).
//!
//! Enforces non-NFS local block storage, SQLite WAL mode, `PRAGMA foreign_keys = ON`,
//! mTLS identity/revocation state, monotonic heartbeat tracking, stale-node exclusion
//! from allocatable inventory, and command idempotency replay protection.

use crate::ControlPlaneError;
use environment_engine::{classify_filesystem_type, StorageClass};
use hpc_contracts::{
    validate_monotonic_sequence, AgentHealth, AgentRpcMethod, CommandEnvelope, CommandStatus,
    HostRole,
};
use jiff::Timestamp;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::{Arc, Mutex};
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct AgentEnrollmentParams<'a> {
    pub cluster_id: Uuid,
    pub node_id: Uuid,
    pub hostname: &'a str,
    pub token_id: Uuid,
    pub agent_id: Uuid,
    pub cert_sha256: &'a str,
    pub expires_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClusterSummary {
    pub cluster_id: Uuid,
    pub cluster_name: String,
    pub ca_fingerprint_sha256: String,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditEventView {
    pub id: i64,
    pub cluster_id: Uuid,
    pub event_type: String,
    pub actor: String,
    pub detail: String,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeControllerView {
    pub node_id: Uuid,
    pub cluster_id: Uuid,
    pub hostname: String,
    pub role: HostRole,
    pub allocatable: bool,
    pub health: AgentHealth,
    pub last_heartbeat_at: Option<Timestamp>,
    pub boot_id: Option<Uuid>,
    pub last_sequence_number: u64,
    pub capability_generation: u64,
    pub stale: bool,
}

#[derive(Debug, Clone)]
pub struct ControllerStore {
    conn: Arc<Mutex<Connection>>,
}

/// Checks `/proc/mounts` read-only to guarantee the controller DB path does not reside on NFS/Lustre/GPFS.
pub fn verify_local_controller_db_path(db_path: &Path) -> Result<(), ControlPlaneError> {
    let probe_dir = if db_path == Path::new(":memory:") {
        return Ok(());
    } else if db_path.exists() {
        db_path
            .canonicalize()
            .unwrap_or_else(|_| db_path.to_path_buf())
    } else if let Some(parent) = db_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        parent
            .canonicalize()
            .unwrap_or_else(|_| parent.to_path_buf())
    } else {
        Path::new(".").to_path_buf()
    };

    if let Ok(mounts_raw) = std::fs::read_to_string("/proc/mounts") {
        let target_str = probe_dir.to_string_lossy();
        let mut best: Option<(usize, &str)> = None;
        for line in mounts_raw.lines() {
            let cols: Vec<&str> = line.split_whitespace().collect();
            if cols.len() < 3 {
                continue;
            }
            let mp = cols[1];
            let fstype = cols[2];
            if (mp == "/" || *target_str == *mp || target_str.starts_with(&format!("{mp}/")))
                && best.is_none_or(|(len, _)| mp.len() > len)
            {
                best = Some((mp.len(), fstype));
            }
        }
        if let Some((_, fstype)) = best {
            if classify_filesystem_type(Some(fstype)) == StorageClass::NetworkFs {
                return Err(ControlPlaneError::UnsupportedControllerStorage(
                    fstype.to_string(),
                ));
            }
        }
    }
    Ok(())
}

impl ControllerStore {
    /// Opens/initializes the controller SQLite database with WAL + FK enforcement.
    pub fn open(db_path: &Path) -> Result<Self, ControlPlaneError> {
        verify_local_controller_db_path(db_path)?;
        if let Some(parent) = db_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty() && *p != Path::new(":memory:"))
        {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(db_path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "busy_timeout", 5000)?;
        Self::migrate(&conn)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    pub fn open_in_memory() -> Result<Self, ControlPlaneError> {
        Self::open(Path::new(":memory:"))
    }

    fn migrate(conn: &Connection) -> Result<(), ControlPlaneError> {
        conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS clusters (
                cluster_id TEXT PRIMARY KEY,
                cluster_name TEXT NOT NULL,
                ca_fingerprint_sha256 TEXT NOT NULL,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS nodes (
                node_id TEXT PRIMARY KEY,
                cluster_id TEXT NOT NULL REFERENCES clusters(cluster_id),
                hostname TEXT NOT NULL UNIQUE,
                role TEXT NOT NULL,
                allocatable INTEGER NOT NULL DEFAULT 0,
                health TEXT NOT NULL DEFAULT 'unknown',
                last_heartbeat_at TEXT,
                boot_id TEXT,
                last_sequence_number INTEGER NOT NULL DEFAULT 0,
                capability_generation INTEGER NOT NULL DEFAULT 0
            );

            CREATE TABLE IF NOT EXISTS bootstrap_tokens (
                token_id TEXT PRIMARY KEY,
                cluster_id TEXT NOT NULL REFERENCES clusters(cluster_id),
                node_id TEXT NOT NULL REFERENCES nodes(node_id),
                expected_hostname TEXT NOT NULL,
                consumed_at TEXT
            );

            CREATE TABLE IF NOT EXISTS agent_identities (
                agent_id TEXT PRIMARY KEY,
                node_id TEXT NOT NULL REFERENCES nodes(node_id),
                cert_sha256 TEXT NOT NULL UNIQUE,
                expires_at TEXT NOT NULL,
                revoked_at TEXT,
                revocation_reason TEXT
            );

            CREATE TABLE IF NOT EXISTS node_capabilities (
                node_id TEXT PRIMARY KEY REFERENCES nodes(node_id),
                capability_generation INTEGER NOT NULL,
                inventory_json TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS command_idempotency (
                idempotency_key TEXT PRIMARY KEY,
                command_id TEXT NOT NULL,
                target_agent_id TEXT NOT NULL,
                rpc_method TEXT NOT NULL,
                status TEXT NOT NULL,
                issued_at TEXT NOT NULL,
                expires_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS audit_events (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                cluster_id TEXT NOT NULL,
                event_type TEXT NOT NULL,
                actor TEXT NOT NULL,
                detail TEXT NOT NULL,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS service_requests (
                request_id TEXT PRIMARY KEY,
                source TEXT NOT NULL,
                requester TEXT NOT NULL,
                project_id TEXT,
                tool_id TEXT NOT NULL,
                action TEXT NOT NULL,
                requested_resources_json TEXT NOT NULL,
                status TEXT NOT NULL,
                reason TEXT,
                job_id TEXT,
                decided_by TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            ",
        )?;
        Ok(())
    }

    pub fn register_cluster(
        &self,
        cluster_id: Uuid,
        cluster_name: &str,
        ca_fingerprint_sha256: &str,
        now: Timestamp,
    ) -> Result<(), ControlPlaneError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR IGNORE INTO clusters (cluster_id, cluster_name, ca_fingerprint_sha256, created_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![
                cluster_id.to_string(),
                cluster_name,
                ca_fingerprint_sha256,
                now.to_string()
            ],
        )?;
        Ok(())
    }

    pub fn register_node_and_token(
        &self,
        cluster_id: Uuid,
        node_id: Uuid,
        hostname: &str,
        role: HostRole,
        token_id: Uuid,
    ) -> Result<(), ControlPlaneError> {
        let role_str = match role {
            HostRole::Control => "control",
            HostRole::Login => "login",
            HostRole::Execution => "execution",
        };
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT OR IGNORE INTO nodes (node_id, cluster_id, hostname, role)
             VALUES (?1, ?2, ?3, ?4)",
            params![
                node_id.to_string(),
                cluster_id.to_string(),
                hostname,
                role_str
            ],
        )?;
        tx.execute(
            "INSERT OR REPLACE INTO bootstrap_tokens (token_id, cluster_id, node_id, expected_hostname, consumed_at)
             VALUES (?1, ?2, ?3, ?4, NULL)",
            params![
                token_id.to_string(),
                cluster_id.to_string(),
                node_id.to_string(),
                hostname
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn enroll_agent(
        &self,
        params_rec: &AgentEnrollmentParams<'_>,
        now: Timestamp,
    ) -> Result<(), ControlPlaneError> {
        let cluster_id = params_rec.cluster_id;
        let node_id = params_rec.node_id;
        let hostname = params_rec.hostname;
        let token_id = params_rec.token_id;
        let agent_id = params_rec.agent_id;
        let cert_sha256 = params_rec.cert_sha256;
        let expires_at = params_rec.expires_at;
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let row: Option<(String, String, String, Option<String>)> = tx
            .query_row(
                "SELECT cluster_id, node_id, expected_hostname, consumed_at
                 FROM bootstrap_tokens WHERE token_id = ?1",
                params![token_id.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;

        let Some((tok_cluster, tok_node, tok_host, consumed)) = row else {
            return Err(ControlPlaneError::Auth(format!(
                "unknown bootstrap token `{token_id}`"
            )));
        };
        if consumed.is_some() {
            return Err(ControlPlaneError::Auth(format!(
                "bootstrap token `{token_id}` already consumed"
            )));
        }
        if tok_cluster != cluster_id.to_string()
            || tok_node != node_id.to_string()
            || tok_host != hostname
        {
            return Err(ControlPlaneError::Auth(
                "bootstrap token node_id, cluster_id, or hostname mismatch".into(),
            ));
        }

        tx.execute(
            "UPDATE bootstrap_tokens SET consumed_at = ?2 WHERE token_id = ?1",
            params![token_id.to_string(), now.to_string()],
        )?;
        tx.execute(
            "INSERT INTO agent_identities (agent_id, node_id, cert_sha256, expires_at, revoked_at, revocation_reason)
             VALUES (?1, ?2, ?3, ?4, NULL, NULL)",
            params![
                agent_id.to_string(),
                node_id.to_string(),
                cert_sha256,
                expires_at.to_string()
            ],
        )?;
        tx.execute(
            "INSERT INTO audit_events (cluster_id, event_type, actor, detail, created_at)
             VALUES (?1, 'agent_enrolled', ?2, ?3, ?4)",
            params![
                cluster_id.to_string(),
                agent_id.to_string(),
                format!("node={node_id} hostname={hostname} cert={cert_sha256}"),
                now.to_string()
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn authenticate_peer_cert(
        &self,
        cert_sha256: &str,
        now: Timestamp,
    ) -> Result<(Uuid, Uuid), ControlPlaneError> {
        let conn = self.conn.lock().unwrap();
        let row: Option<(String, String, String, Option<String>)> = conn
            .query_row(
                "SELECT agent_id, node_id, expires_at, revoked_at
                 FROM agent_identities WHERE cert_sha256 = ?1",
                params![cert_sha256],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        let Some((agent_s, node_s, exp_s, revoked_at)) = row else {
            return Err(ControlPlaneError::Auth(format!(
                "unrecognized client certificate `{cert_sha256}`"
            )));
        };
        if revoked_at.is_some() {
            return Err(ControlPlaneError::Auth(format!(
                "revoked client certificate `{cert_sha256}` rejected"
            )));
        }
        let exp: Timestamp = exp_s.parse().map_err(|_| {
            ControlPlaneError::Auth("stored agent certificate expiry unparseable".into())
        })?;
        if now >= exp {
            return Err(ControlPlaneError::Auth(format!(
                "expired client certificate `{cert_sha256}`"
            )));
        }
        let agent_id = Uuid::parse_str(&agent_s)
            .map_err(|_| ControlPlaneError::Auth("invalid stored agent_id".into()))?;
        let node_id = Uuid::parse_str(&node_s)
            .map_err(|_| ControlPlaneError::Auth("invalid stored node_id".into()))?;
        Ok((agent_id, node_id))
    }

    pub fn rotate_agent_cert(
        &self,
        agent_id: Uuid,
        node_id: Uuid,
        current_cert_sha256: &str,
        new_cert_sha256: &str,
        new_expires_at: Timestamp,
        now: Timestamp,
    ) -> Result<(), ControlPlaneError> {
        let (auth_agent, auth_node) = self.authenticate_peer_cert(current_cert_sha256, now)?;
        if auth_agent != agent_id || auth_node != node_id {
            return Err(ControlPlaneError::Auth(
                "rotation identity mismatch against active mTLS certificate".into(),
            ));
        }
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE agent_identities SET cert_sha256 = ?2, expires_at = ?3
             WHERE agent_id = ?1 AND revoked_at IS NULL",
            params![
                agent_id.to_string(),
                new_cert_sha256,
                new_expires_at.to_string()
            ],
        )?;
        Ok(())
    }

    pub fn revoke_agent_cert(
        &self,
        cluster_id: Uuid,
        agent_id: Uuid,
        reason: &str,
        now: Timestamp,
    ) -> Result<(), ControlPlaneError> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let node_id: Option<String> = tx
            .query_row(
                "SELECT node_id FROM agent_identities WHERE agent_id = ?1",
                params![agent_id.to_string()],
                |r| r.get(0),
            )
            .optional()?;
        let Some(node_s) = node_id else {
            return Err(ControlPlaneError::Auth(format!(
                "unknown agent `{agent_id}` for revocation"
            )));
        };
        tx.execute(
            "UPDATE agent_identities SET revoked_at = ?2, revocation_reason = ?3
             WHERE agent_id = ?1",
            params![agent_id.to_string(), now.to_string(), reason],
        )?;
        tx.execute(
            "UPDATE nodes SET allocatable = 0, health = 'unknown' WHERE node_id = ?1",
            params![node_s],
        )?;
        tx.execute(
            "INSERT INTO audit_events (cluster_id, event_type, actor, detail, created_at)
             VALUES (?1, 'agent_revoked', ?2, ?3, ?4)",
            params![
                cluster_id.to_string(),
                agent_id.to_string(),
                reason,
                now.to_string()
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn record_heartbeat(
        &self,
        node_id: Uuid,
        boot_id: Uuid,
        sequence_number: u64,
        capability_generation: u64,
        health: AgentHealth,
        now: Timestamp,
    ) -> Result<bool, ControlPlaneError> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let prev: Option<(Option<String>, i64)> = tx
            .query_row(
                "SELECT boot_id, last_sequence_number FROM nodes WHERE node_id = ?1",
                params![node_id.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((prev_boot_str, prev_seq_i64)) = prev else {
            return Err(ControlPlaneError::Auth(format!(
                "heartbeat for unknown node `{node_id}`"
            )));
        };
        let prev_boot = prev_boot_str.and_then(|s| Uuid::parse_str(&s).ok());
        let prev_seq = (prev_seq_i64 > 0).then_some(prev_seq_i64 as u64);
        let gap = validate_monotonic_sequence(prev_boot, prev_seq, boot_id, sequence_number)?;

        let health_str = match health {
            AgentHealth::Healthy => "healthy",
            AgentHealth::Degraded => "degraded",
            AgentHealth::Stale => "stale",
            AgentHealth::Unknown => "unknown",
        };
        let allocatable = i64::from(health == AgentHealth::Healthy);
        tx.execute(
            "UPDATE nodes
             SET health = ?2, allocatable = ?3, last_heartbeat_at = ?4, boot_id = ?5,
                 last_sequence_number = ?6, capability_generation = ?7
             WHERE node_id = ?1",
            params![
                node_id.to_string(),
                health_str,
                allocatable,
                now.to_string(),
                boot_id.to_string(),
                sequence_number as i64,
                capability_generation as i64
            ],
        )?;
        tx.commit()?;
        Ok(gap)
    }

    pub fn record_node_inventory(
        &self,
        node_id: Uuid,
        capability_generation: u64,
        inventory_json: &str,
        now: Timestamp,
    ) -> Result<(), ControlPlaneError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO node_capabilities (node_id, capability_generation, inventory_json, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(node_id) DO UPDATE SET
               capability_generation = excluded.capability_generation,
               inventory_json = excluded.inventory_json,
               updated_at = excluded.updated_at",
            params![
                node_id.to_string(),
                capability_generation as i64,
                inventory_json,
                now.to_string()
            ],
        )?;
        Ok(())
    }

    /// Evaluates node staleness against `now - stale_after_secs`; stale nodes are never allocatable.
    pub fn list_nodes_with_staleness(
        &self,
        now: Timestamp,
        stale_after_secs: i64,
    ) -> Result<Vec<NodeControllerView>, ControlPlaneError> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let mut stmt = tx.prepare(
            "SELECT node_id, cluster_id, hostname, role, allocatable, health, last_heartbeat_at,
                    boot_id, last_sequence_number, capability_generation
             FROM nodes ORDER BY hostname ASC",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, Option<String>>(6)?,
                    r.get::<_, Option<String>>(7)?,
                    r.get::<_, i64>(8)?,
                    r.get::<_, i64>(9)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        drop(stmt);

        let mut out = Vec::with_capacity(rows.len());
        let mut stale_ids = Vec::new();
        for (nid_s, cid_s, hostname, role_s, alloc_i, health_s, hb_s, boot_s, seq_i, gen_i) in rows
        {
            let node_id = Uuid::parse_str(&nid_s)
                .map_err(|_| ControlPlaneError::Auth("invalid node_id UUID".into()))?;
            let cluster_id = Uuid::parse_str(&cid_s)
                .map_err(|_| ControlPlaneError::Auth("invalid cluster_id UUID".into()))?;
            let last_hb = hb_s.as_deref().and_then(|s| s.parse::<Timestamp>().ok());
            let is_stale = match last_hb {
                Some(ts) => now.duration_since(ts).as_secs() > stale_after_secs,
                None => true,
            };
            if is_stale && alloc_i != 0 {
                stale_ids.push(nid_s);
            }
            let role = match role_s.as_str() {
                "control" => HostRole::Control,
                "login" => HostRole::Login,
                _ => HostRole::Execution,
            };
            let health = if is_stale {
                AgentHealth::Stale
            } else {
                match health_s.as_str() {
                    "healthy" => AgentHealth::Healthy,
                    "degraded" => AgentHealth::Degraded,
                    "stale" => AgentHealth::Stale,
                    _ => AgentHealth::Unknown,
                }
            };
            out.push(NodeControllerView {
                node_id,
                cluster_id,
                hostname,
                role,
                allocatable: !is_stale && alloc_i != 0 && health == AgentHealth::Healthy,
                health,
                last_heartbeat_at: last_hb,
                boot_id: boot_s.as_deref().and_then(|s| Uuid::parse_str(s).ok()),
                last_sequence_number: seq_i.max(0) as u64,
                capability_generation: gen_i.max(0) as u64,
                stale: is_stale,
            });
        }
        for stale_nid in stale_ids {
            tx.execute(
                "UPDATE nodes SET allocatable = 0, health = 'stale' WHERE node_id = ?1",
                params![stale_nid],
            )?;
        }
        tx.commit()?;
        Ok(out)
    }

    pub fn record_command_if_new(
        &self,
        cmd: &CommandEnvelope,
        now: Timestamp,
    ) -> Result<(), ControlPlaneError> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let mut existing = std::collections::HashSet::new();
        let key = cmd.idempotency_key.as_str();
        let seen: Option<String> = tx
            .query_row(
                "SELECT idempotency_key FROM command_idempotency WHERE idempotency_key = ?1",
                params![key],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(s) = seen {
            existing.insert(s);
        }
        cmd.validate_freshness(now, &existing)?;

        let rpc_name = match cmd.rpc_method {
            AgentRpcMethod::CollectInventory => "collect_inventory",
            AgentRpcMethod::QueryHealth => "query_health",
            AgentRpcMethod::InspectRuntime => "inspect_runtime",
            AgentRpcMethod::PrepareStaging => "prepare_staging",
            AgentRpcMethod::CheckAllocationUsage => "check_allocation_usage",
            AgentRpcMethod::CleanupOrphanedContainer => "cleanup_orphaned_container",
        };
        tx.execute(
            "INSERT INTO command_idempotency (idempotency_key, command_id, target_agent_id, rpc_method, status, issued_at, expires_at)
             VALUES (?1, ?2, ?3, ?4, 'dispatched', ?5, ?6)",
            params![
                key,
                cmd.command_id.to_string(),
                cmd.target_agent_id.to_string(),
                rpc_name,
                cmd.issued_at.to_string(),
                cmd.expires_at.to_string()
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn complete_command_status(
        &self,
        command_id: Uuid,
        status: CommandStatus,
    ) -> Result<(), ControlPlaneError> {
        let status_str = match status {
            CommandStatus::Succeeded => "succeeded",
            CommandStatus::Rejected => "rejected",
            CommandStatus::Expired => "expired",
            CommandStatus::Failed => "failed",
        };
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE command_idempotency SET status = ?2 WHERE command_id = ?1",
            params![command_id.to_string(), status_str],
        )?;
        Ok(())
    }

    pub fn list_clusters(&self) -> Result<Vec<ClusterSummary>, ControlPlaneError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT cluster_id, cluster_name, ca_fingerprint_sha256, created_at
             FROM clusters ORDER BY created_at ASC",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mut out = Vec::with_capacity(rows.len());
        for (cid_s, name, fp, created_at) in rows {
            let cluster_id = Uuid::parse_str(&cid_s)
                .map_err(|_| ControlPlaneError::Auth("invalid cluster_id UUID".into()))?;
            out.push(ClusterSummary {
                cluster_id,
                cluster_name: name,
                ca_fingerprint_sha256: fp,
                created_at,
            });
        }
        Ok(out)
    }

    pub fn get_node_capability_json(
        &self,
        node_id: Uuid,
    ) -> Result<Option<(u64, String, String)>, ControlPlaneError> {
        let conn = self.conn.lock().unwrap();
        let row = conn
            .query_row(
                "SELECT capability_generation, inventory_json, updated_at
                 FROM node_capabilities WHERE node_id = ?1",
                params![node_id.to_string()],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()?;
        Ok(row.map(|(g, j, ts)| (g.max(0) as u64, j, ts)))
    }

    pub fn record_audit_event(
        &self,
        cluster_id: Uuid,
        event_type: &str,
        actor: &str,
        detail: &str,
        now: Timestamp,
    ) -> Result<(), ControlPlaneError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO audit_events (cluster_id, event_type, actor, detail, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                cluster_id.to_string(),
                event_type,
                actor,
                detail,
                now.to_string(),
            ],
        )?;
        Ok(())
    }

    pub fn list_audit_events(
        &self,
        cluster_id: Option<Uuid>,
        limit: usize,
    ) -> Result<Vec<AuditEventView>, ControlPlaneError> {
        let conn = self.conn.lock().unwrap();
        let cap = i64::try_from(limit.clamp(1, 500)).unwrap_or(500);
        let mapper = |r: &rusqlite::Row<'_>| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
            ))
        };
        let rows: Vec<_> = match cluster_id {
            Some(cid) => {
                let mut stmt = conn.prepare(
                    "SELECT id, cluster_id, event_type, actor, detail, created_at
                     FROM audit_events WHERE cluster_id = ?1 ORDER BY id DESC LIMIT ?2",
                )?;
                let collected = stmt
                    .query_map(params![cid.to_string(), cap], mapper)?
                    .collect::<Result<Vec<_>, _>>()?;
                collected
            }
            None => {
                let mut stmt = conn.prepare(
                    "SELECT id, cluster_id, event_type, actor, detail, created_at
                     FROM audit_events ORDER BY id DESC LIMIT ?1",
                )?;
                let collected = stmt
                    .query_map(params![cap], mapper)?
                    .collect::<Result<Vec<_>, _>>()?;
                collected
            }
        };
        let mut out = Vec::with_capacity(rows.len());
        for (id, cid_s, event_type, actor, detail, created_at) in rows {
            let cid = Uuid::parse_str(&cid_s)
                .map_err(|_| ControlPlaneError::Auth("invalid audit cluster_id UUID".into()))?;
            out.push(AuditEventView {
                id,
                cluster_id: cid,
                event_type,
                actor,
                detail,
                created_at,
            });
        }
        Ok(out)
    }

    /// Creates a new client/CIRCUIT/ADK service request in `pending` state.
    pub fn create_service_request(
        &self,
        req: &NewServiceRequest,
        now: Timestamp,
    ) -> Result<ServiceRequestView, ControlPlaneError> {
        if req.requester.trim().is_empty()
            || req.tool_id.trim().is_empty()
            || req.action.trim().is_empty()
        {
            return Err(ControlPlaneError::Auth(
                "requester, tool_id, and action are required".into(),
            ));
        }
        let request_id = Uuid::new_v4();
        let ts = now.to_string();
        let resources_json = if req.requested_resources_json.trim().is_empty() {
            "{}".to_string()
        } else {
            req.requested_resources_json.clone()
        };
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO service_requests
                (request_id, source, requester, project_id, tool_id, action,
                 requested_resources_json, status, reason, job_id, decided_by, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'pending', ?8, NULL, NULL, ?9, ?9)",
            params![
                request_id.to_string(),
                req.source.as_str(),
                req.requester.trim(),
                req.project_id.as_deref(),
                req.tool_id.trim(),
                req.action.trim(),
                resources_json,
                req.reason.as_deref(),
                ts,
            ],
        )?;
        Ok(ServiceRequestView {
            request_id,
            source: req.source,
            requester: req.requester.trim().to_string(),
            project_id: req.project_id.clone(),
            tool_id: req.tool_id.trim().to_string(),
            action: req.action.trim().to_string(),
            requested_resources_json: resources_json,
            status: ServiceRequestStatus::Pending,
            reason: req.reason.clone(),
            job_id: None,
            decided_by: None,
            created_at: ts.clone(),
            updated_at: ts,
        })
    }

    /// Lists stored service requests (newest first) with optional status/source filters.
    pub fn list_service_requests(
        &self,
        status_filter: Option<ServiceRequestStatus>,
        source_filter: Option<ServiceRequestSource>,
        limit: usize,
    ) -> Result<Vec<ServiceRequestView>, ControlPlaneError> {
        let cap = i64::try_from(limit.clamp(1, 500)).unwrap_or(500);
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT request_id, source, requester, project_id, tool_id, action,
                    requested_resources_json, status, reason, job_id, decided_by,
                    created_at, updated_at
             FROM service_requests
             ORDER BY created_at DESC, rowid DESC
             LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![cap], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, String>(7)?,
                r.get::<_, Option<String>>(8)?,
                r.get::<_, Option<String>>(9)?,
                r.get::<_, Option<String>>(10)?,
                r.get::<_, String>(11)?,
                r.get::<_, String>(12)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (
                id_s,
                src_s,
                requester,
                project_id,
                tool_id,
                action,
                requested_resources_json,
                status_s,
                reason,
                job_id,
                decided_by,
                created_at,
                updated_at,
            ) = row?;
            let source = ServiceRequestSource::parse(&src_s);
            let status = ServiceRequestStatus::parse(&status_s);
            if let Some(sf) = status_filter {
                if status != sf {
                    continue;
                }
            }
            if let Some(srcf) = source_filter {
                if source != srcf {
                    continue;
                }
            }
            let request_id = Uuid::parse_str(&id_s)
                .map_err(|_| ControlPlaneError::Auth("invalid service request UUID".into()))?;
            out.push(ServiceRequestView {
                request_id,
                source,
                requester,
                project_id,
                tool_id,
                action,
                requested_resources_json,
                status,
                reason,
                job_id,
                decided_by,
                created_at,
                updated_at,
            });
        }
        Ok(out)
    }

    /// Transitions a `pending` service request to `approved` or `rejected` with audit info.
    pub fn decide_service_request(
        &self,
        request_id: Uuid,
        decision: ServiceRequestStatus,
        decided_by: &str,
        reason: Option<&str>,
        now: Timestamp,
    ) -> Result<ServiceRequestView, ControlPlaneError> {
        if !matches!(
            decision,
            ServiceRequestStatus::Approved | ServiceRequestStatus::Rejected
        ) {
            return Err(ControlPlaneError::Auth(
                "decision must be `approved` or `rejected`".into(),
            ));
        }
        let ts = now.to_string();
        let conn = self.conn.lock().unwrap();
        let updated = conn.execute(
            "UPDATE service_requests
             SET status = ?1, decided_by = ?2, reason = COALESCE(?3, reason), updated_at = ?4
             WHERE request_id = ?5 AND status = 'pending'",
            params![
                decision.as_str(),
                decided_by.trim(),
                reason,
                ts,
                request_id.to_string(),
            ],
        )?;
        if updated == 0 {
            return Err(ControlPlaneError::Auth(format!(
                "service request `{request_id}` not found or not pending"
            )));
        }
        drop(conn);
        self.list_service_requests(None, None, 500)?
            .into_iter()
            .find(|r| r.request_id == request_id)
            .ok_or_else(|| {
                ControlPlaneError::Auth(format!("service request `{request_id}` missing"))
            })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceRequestSource {
    Client,
    Circuit,
    AdkAgent,
}

impl ServiceRequestSource {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Client => "client",
            Self::Circuit => "circuit",
            Self::AdkAgent => "adk_agent",
        }
    }

    #[must_use]
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "circuit" => Self::Circuit,
            "adk_agent" | "adk" => Self::AdkAgent,
            _ => Self::Client,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceRequestStatus {
    Pending,
    Approved,
    Rejected,
    Running,
    Completed,
    Failed,
}

impl ServiceRequestStatus {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Approved => "approved",
            Self::Rejected => "rejected",
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Failed => "failed",
        }
    }

    #[must_use]
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "approved" => Self::Approved,
            "rejected" => Self::Rejected,
            "running" => Self::Running,
            "completed" => Self::Completed,
            "failed" => Self::Failed,
            _ => Self::Pending,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewServiceRequest {
    pub source: ServiceRequestSource,
    pub requester: String,
    #[serde(default)]
    pub project_id: Option<String>,
    pub tool_id: String,
    pub action: String,
    #[serde(default)]
    pub requested_resources_json: String,
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceRequestView {
    pub request_id: Uuid,
    pub source: ServiceRequestSource,
    pub requester: String,
    pub project_id: Option<String>,
    pub tool_id: String,
    pub action: String,
    pub requested_resources_json: String,
    pub status: ServiceRequestStatus,
    pub reason: Option<String>,
    pub job_id: Option<String>,
    pub decided_by: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}
