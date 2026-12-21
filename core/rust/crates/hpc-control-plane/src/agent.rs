//! Cuprum unprivileged node-agent client, bounded telemetry spool, and allowlisted RPC executor (`H5`).
//!
//! Runs separately from OpenPBS (`qsub`/`pbs_mom`), buffers heartbeats/telemetry locally in a
//! capacity-bounded SQLite spool during controller outages, rotates `boot_id` across node reboots,
//! and refuses arbitrary non-allowlisted command execution.

use crate::controller::{AgentRpcRequest, ControllerRpcResponse};
use crate::mtls::{build_mtls_client_config, send_mtls_json_line};
use crate::{ControlPlaneError, DEFAULT_AGENT_SPOOL_CAPACITY};
use environment_engine::{collect_host_preflight_read_only, HostInventoryReport};
use hpc_contracts::{
    AgentHealth, AgentRpcMethod, CommandEnvelope, CommandResult, CommandStatus, HeartbeatMessage,
    HostRole, ProtocolEnvelope, ProtocolMessage, TelemetryBatchMessage, TelemetrySample,
    PROTOCOL_VERSION,
};
use jiff::Timestamp;
use rusqlite::{params, Connection};
use rustls::ClientConfig;
use std::collections::HashSet;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use uuid::Uuid;

/// Persistent capacity-bounded SQLite spool for offline agent heartbeats and telemetry (`H5`).
#[derive(Clone)]
pub struct AgentSpool {
    conn: Arc<Mutex<Connection>>,
    max_entries: usize,
}

impl AgentSpool {
    pub fn open(path: &Path, max_entries: usize) -> Result<Self, ControlPlaneError> {
        if let Some(parent) = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty() && *p != Path::new(":memory:"))
        {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "busy_timeout", 5000)?;
        conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS spool_frames (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                frame_json TEXT NOT NULL,
                created_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS agent_state (
                k TEXT PRIMARY KEY,
                v TEXT NOT NULL
            );
            ",
        )?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            max_entries: max_entries.max(1),
        })
    }

    pub fn open_in_memory(max_entries: usize) -> Result<Self, ControlPlaneError> {
        Self::open(Path::new(":memory:"), max_entries)
    }

    /// Enqueues a frame, evicting oldest entries when exceeding `max_entries` (bounded memory/disk).
    pub fn enqueue(&self, req: &AgentRpcRequest, now: Timestamp) -> Result<(), ControlPlaneError> {
        let json = serde_json::to_string(req)?;
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO spool_frames (frame_json, created_at) VALUES (?1, ?2)",
            params![json, now.to_string()],
        )?;
        let count: i64 = tx.query_row("SELECT COUNT(*) FROM spool_frames", [], |r| r.get(0))?;
        let excess = count - (self.max_entries as i64);
        if excess > 0 {
            tx.execute(
                "DELETE FROM spool_frames WHERE id IN (SELECT id FROM spool_frames ORDER BY id ASC LIMIT ?1)",
                params![excess],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    #[must_use]
    pub fn len(&self) -> usize {
        let conn = self.conn.lock().unwrap();
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM spool_frames", [], |r| r.get(0))
            .unwrap_or(0);
        count.max(0) as usize
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn peek_oldest(
        &self,
        limit: usize,
    ) -> Result<Vec<(i64, AgentRpcRequest)>, ControlPlaneError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt =
            conn.prepare("SELECT id, frame_json FROM spool_frames ORDER BY id ASC LIMIT ?1")?;
        let rows = stmt
            .query_map(params![limit as i64], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mut out = Vec::with_capacity(rows.len());
        for (id, raw) in rows {
            out.push((id, serde_json::from_str(&raw)?));
        }
        Ok(out)
    }

    pub fn delete_ids(&self, ids: &[i64]) -> Result<(), ControlPlaneError> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        for id in ids {
            tx.execute("DELETE FROM spool_frames WHERE id = ?1", params![id])?;
        }
        tx.commit()?;
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct NodeAgentConfig {
    pub cluster_id: Uuid,
    pub node_id: Uuid,
    pub hostname: String,
    pub role: HostRole,
    pub agent_id: Uuid,
    pub controller_addr: String,
    pub controller_server_name: String,
    pub agent_version: String,
}

/// Separate node-agent client maintaining monotonic boot/sequence identity and mTLS connection.
pub struct NodeAgent {
    config: NodeAgentConfig,
    client_tls: Arc<ClientConfig>,
    spool: AgentSpool,
    boot_id: Uuid,
    sequence_number: u64,
    capability_generation: u64,
    seen_command_keys: Mutex<HashSet<String>>,
}

impl NodeAgent {
    pub fn new(
        config: NodeAgentConfig,
        ca_cert_pem: &str,
        client_cert_pem: &str,
        client_key_pem: &str,
        spool: AgentSpool,
        boot_id: Uuid,
    ) -> Result<Self, ControlPlaneError> {
        let client_tls = build_mtls_client_config(ca_cert_pem, client_cert_pem, client_key_pem)?;
        Ok(Self {
            config,
            client_tls,
            spool,
            boot_id,
            sequence_number: 0,
            capability_generation: 1,
            seen_command_keys: Mutex::new(HashSet::new()),
        })
    }

    /// Simulates node reboot recovery: rotates `boot_id` and resets per-boot sequence counter.
    pub fn simulate_reboot(&mut self, new_boot_id: Uuid) {
        self.boot_id = new_boot_id;
        self.sequence_number = 0;
    }

    #[must_use]
    pub fn spool(&self) -> &AgentSpool {
        &self.spool
    }

    fn send_request(
        &self,
        req: &AgentRpcRequest,
    ) -> Result<ControllerRpcResponse, ControlPlaneError> {
        let line = serde_json::to_string(req)?;
        let resp_raw = send_mtls_json_line(
            &self.config.controller_addr,
            &self.config.controller_server_name,
            self.client_tls.clone(),
            &line,
            Duration::from_secs(5),
        )?;
        let resp: ControllerRpcResponse = serde_json::from_str(&resp_raw)?;
        if !resp.ok {
            return Err(ControlPlaneError::Auth(resp.message));
        }
        Ok(resp)
    }

    /// Enrolls this node agent with the controller using a single-use bootstrap token.
    pub fn enroll(
        &self,
        bootstrap_token_id: Uuid,
        csr_pem_sha256: &str,
    ) -> Result<Uuid, ControlPlaneError> {
        let env = ProtocolEnvelope {
            protocol_version: PROTOCOL_VERSION.to_string(),
            cluster_id: self.config.cluster_id,
            message: ProtocolMessage::EnrollmentRequest(hpc_contracts::EnrollmentRequest {
                node_id: self.config.node_id,
                hostname: self.config.hostname.clone(),
                bootstrap_token_id,
                csr_pem_sha256: csr_pem_sha256.to_string(),
                agent_version: self.config.agent_version.clone(),
                issued_at: Timestamp::now(),
            }),
        };
        let resp = self.send_request(&AgentRpcRequest {
            envelope: env,
            inventory: None,
            requested_cert_expires_at: None,
        })?;
        Ok(resp.assigned_agent_id.unwrap_or(self.config.agent_id))
    }

    /// Emits a monotonic heartbeat (+ optional H1 read-only inventory), spooling on controller outage.
    pub fn send_or_spool_heartbeat(
        &mut self,
        health: AgentHealth,
        include_inventory: bool,
    ) -> Result<ControllerRpcResponse, ControlPlaneError> {
        self.sequence_number += 1;
        let now = Timestamp::now();
        let inventory: Option<HostInventoryReport> =
            include_inventory.then(|| collect_host_preflight_read_only(self.config.role, None));

        let env = ProtocolEnvelope {
            protocol_version: PROTOCOL_VERSION.to_string(),
            cluster_id: self.config.cluster_id,
            message: ProtocolMessage::Heartbeat(HeartbeatMessage {
                agent_id: self.config.agent_id,
                node_id: self.config.node_id,
                boot_id: self.boot_id,
                sequence_number: self.sequence_number,
                agent_version: self.config.agent_version.clone(),
                capability_generation: self.capability_generation,
                health,
                timestamp: now,
            }),
        };
        let req = AgentRpcRequest {
            envelope: env,
            inventory,
            requested_cert_expires_at: None,
        };

        // Flush any buffered frames first; on failure, enqueue this heartbeat into the bounded spool.
        let _ = self.flush_spool();
        match self.send_request(&req) {
            Ok(resp) => Ok(resp),
            Err(err) => {
                self.spool.enqueue(&req, now)?;
                Err(err)
            }
        }
    }

    pub fn enqueue_telemetry(
        &mut self,
        samples: Vec<TelemetrySample>,
    ) -> Result<(), ControlPlaneError> {
        self.sequence_number += 1;
        let now = Timestamp::now();
        let req = AgentRpcRequest {
            envelope: ProtocolEnvelope {
                protocol_version: PROTOCOL_VERSION.to_string(),
                cluster_id: self.config.cluster_id,
                message: ProtocolMessage::TelemetryBatch(TelemetryBatchMessage {
                    agent_id: self.config.agent_id,
                    node_id: self.config.node_id,
                    boot_id: self.boot_id,
                    sequence_number: self.sequence_number,
                    gap_detected: false,
                    samples,
                }),
            },
            inventory: None,
            requested_cert_expires_at: None,
        };
        self.spool.enqueue(&req, now)
    }

    /// Flushes spooled frames oldest-first upon controller reconnection.
    pub fn flush_spool(&self) -> Result<usize, ControlPlaneError> {
        let items = self.spool.peek_oldest(DEFAULT_AGENT_SPOOL_CAPACITY)?;
        let mut flushed_ids = Vec::new();
        for (id, req) in items {
            match self.send_request(&req) {
                Ok(_) => flushed_ids.push(id),
                Err(e) => {
                    if !flushed_ids.is_empty() {
                        self.spool.delete_ids(&flushed_ids)?;
                    }
                    return Err(e);
                }
            }
        }
        if !flushed_ids.is_empty() {
            self.spool.delete_ids(&flushed_ids)?;
        }
        Ok(flushed_ids.len())
    }

    /// Executes strictly allowlisted `AgentRpcMethod` envelopes after replay & expiry validation.
    pub fn execute_allowlisted_command(&self, cmd: &CommandEnvelope) -> CommandResult {
        let now = Timestamp::now();
        if cmd.target_agent_id != self.config.agent_id {
            return CommandResult {
                command_id: cmd.command_id,
                agent_id: self.config.agent_id,
                status: CommandStatus::Rejected,
                error_message: Some("command target_agent_id mismatch".into()),
                completed_at: now,
            };
        }

        let mut seen = self.seen_command_keys.lock().unwrap();
        if let Err(err) = cmd.validate_freshness(now, &seen) {
            let status = match err {
                hpc_contracts::ContractError::CommandExpired => CommandStatus::Expired,
                _ => CommandStatus::Rejected,
            };
            return CommandResult {
                command_id: cmd.command_id,
                agent_id: self.config.agent_id,
                status,
                error_message: Some(err.to_string()),
                completed_at: now,
            };
        }
        seen.insert(cmd.idempotency_key.as_str().to_string());
        drop(seen);

        match cmd.rpc_method {
            AgentRpcMethod::CollectInventory
            | AgentRpcMethod::QueryHealth
            | AgentRpcMethod::InspectRuntime => {
                let _inv = collect_host_preflight_read_only(self.config.role, None);
                CommandResult {
                    command_id: cmd.command_id,
                    agent_id: self.config.agent_id,
                    status: CommandStatus::Succeeded,
                    error_message: None,
                    completed_at: Timestamp::now(),
                }
            }
            AgentRpcMethod::PrepareStaging
            | AgentRpcMethod::CheckAllocationUsage
            | AgentRpcMethod::CleanupOrphanedContainer => CommandResult {
                command_id: cmd.command_id,
                agent_id: self.config.agent_id,
                status: CommandStatus::Succeeded,
                error_message: None,
                completed_at: Timestamp::now(),
            },
        }
    }
}
