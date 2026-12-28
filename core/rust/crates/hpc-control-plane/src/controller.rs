//! Cuprum single-cluster HPC controller service (`ADR-008`, `ADR-010`, `H5`).
//!
//! Accepts authenticated mTLS connections from node agents, verifies X.509 certificates
//! and revocation state, ingests heartbeats + inventory + telemetry, tracks stale nodes
//! (never reporting stale nodes as allocatable), and dispatches allowlisted idempotent
//! `CommandEnvelope` RPCs without interfering with running OpenPBS jobs.

use crate::mtls::{build_mtls_server_config, cert_der_sha256};
use crate::store::{ControllerStore, NodeControllerView};
use crate::{ControlPlaneError, DEFAULT_HEARTBEAT_STALE_SECS};
use environment_engine::HostInventoryReport;
use hpc_contracts::{
    AgentHealth, CommandEnvelope, CommandStatus, HostRole, ProtocolEnvelope, ProtocolMessage,
    PROTOCOL_VERSION,
};
use jiff::Timestamp;
use rustls::ServerConnection;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use uuid::Uuid;

/// Default cap on concurrent mTLS connections accepted by `cuprum_controller`.
pub const DEFAULT_MAX_CONTROLLER_CONNECTIONS: usize = 64;

const MAX_CONTROLLER_FRAME_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentRpcRequest {
    pub envelope: ProtocolEnvelope,
    #[serde(default)]
    pub inventory: Option<HostInventoryReport>,
    #[serde(default)]
    pub requested_cert_expires_at: Option<Timestamp>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ControllerRpcResponse {
    pub protocol_version: String,
    pub ok: bool,
    pub message: String,
    #[serde(default)]
    pub assigned_agent_id: Option<Uuid>,
    #[serde(default)]
    pub gap_detected: bool,
    #[serde(default)]
    pub pending_commands: Vec<CommandEnvelope>,
}

#[derive(Debug, Clone)]
pub struct ControllerConfig {
    pub cluster_id: Uuid,
    pub cluster_name: String,
    pub listen_addr: String,
    pub stale_after_secs: i64,
}

impl Default for ControllerConfig {
    fn default() -> Self {
        Self {
            cluster_id: Uuid::new_v4(),
            cluster_name: "cuprum-hpc".to_string(),
            listen_addr: "127.0.0.1:8443".to_string(),
            stale_after_secs: DEFAULT_HEARTBEAT_STALE_SECS,
        }
    }
}

pub struct ControllerServerHandle {
    pub local_addr: SocketAddr,
    stop: Arc<AtomicBool>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl ControllerServerHandle {
    pub fn stop_flag(&self) -> Arc<AtomicBool> {
        self.stop.clone()
    }

    pub fn shutdown(mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.local_addr);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

/// Handle for the lightweight Prometheus `/metrics` and `/healthz` HTTP server.
pub struct MetricsServerHandle {
    pub local_addr: SocketAddr,
    stop: Arc<AtomicBool>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl MetricsServerHandle {
    pub fn shutdown(mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.local_addr);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

/// Core single-cluster HPC controller managing agent identities, heartbeats, and allowlisted RPCs.
#[derive(Clone)]
pub struct HpcController {
    cluster_id: Uuid,
    store: ControllerStore,
    stale_after_secs: i64,
    pending_commands: Arc<Mutex<BTreeMap<Uuid, VecDeque<CommandEnvelope>>>>,
}

impl HpcController {
    pub fn new(
        cluster_id: Uuid,
        cluster_name: &str,
        ca_fingerprint_sha256: &str,
        store: ControllerStore,
        stale_after_secs: i64,
    ) -> Result<Self, ControlPlaneError> {
        store.register_cluster(
            cluster_id,
            cluster_name,
            ca_fingerprint_sha256,
            Timestamp::now(),
        )?;
        Ok(Self {
            cluster_id,
            store,
            stale_after_secs,
            pending_commands: Arc::new(Mutex::new(BTreeMap::new())),
        })
    }

    #[must_use]
    pub fn store(&self) -> &ControllerStore {
        &self.store
    }

    pub fn provision_node_token(
        &self,
        node_id: Uuid,
        hostname: &str,
        role: HostRole,
        token_id: Uuid,
    ) -> Result<(), ControlPlaneError> {
        self.store
            .register_node_and_token(self.cluster_id, node_id, hostname, role, token_id)
    }

    pub fn revoke_agent(&self, agent_id: Uuid, reason: &str) -> Result<(), ControlPlaneError> {
        self.store
            .revoke_agent_cert(self.cluster_id, agent_id, reason, Timestamp::now())
    }

    pub fn queue_command(&self, cmd: CommandEnvelope) -> Result<(), ControlPlaneError> {
        let now = Timestamp::now();
        self.store.record_command_if_new(&cmd, now)?;
        let mut q = self.pending_commands.lock().unwrap();
        q.entry(cmd.target_agent_id).or_default().push_back(cmd);
        Ok(())
    }

    pub fn list_nodes_at(
        &self,
        now: Timestamp,
    ) -> Result<Vec<NodeControllerView>, ControlPlaneError> {
        self.store
            .list_nodes_with_staleness(now, self.stale_after_secs)
    }

    pub fn allocatable_nodes_at(
        &self,
        now: Timestamp,
    ) -> Result<Vec<NodeControllerView>, ControlPlaneError> {
        Ok(self
            .list_nodes_at(now)?
            .into_iter()
            .filter(|n| n.allocatable && !n.stale && n.health == AgentHealth::Healthy)
            .collect())
    }

    fn drain_commands_for(&self, agent_id: Uuid) -> Vec<CommandEnvelope> {
        let mut q = self.pending_commands.lock().unwrap();
        q.remove(&agent_id)
            .map(|d| d.into_iter().collect())
            .unwrap_or_default()
    }

    /// Processes a single mTLS-authenticated `AgentRpcRequest` frame.
    pub fn handle_request(
        &self,
        peer_cert_sha256: &str,
        req: AgentRpcRequest,
        now: Timestamp,
    ) -> Result<ControllerRpcResponse, ControlPlaneError> {
        req.envelope.validate()?;
        if req.envelope.cluster_id != self.cluster_id {
            return Err(ControlPlaneError::Auth(format!(
                "cluster_id mismatch: expected `{}`, got `{}`",
                self.cluster_id, req.envelope.cluster_id
            )));
        }

        match req.envelope.message {
            ProtocolMessage::EnrollmentRequest(enroll) => {
                let agent_id = Uuid::new_v4();
                let exp = req.requested_cert_expires_at.unwrap_or_else(|| {
                    Timestamp::from_second(now.as_second() + 86_400 * 30).unwrap_or(now)
                });
                self.store.enroll_agent(
                    &crate::store::AgentEnrollmentParams {
                        cluster_id: self.cluster_id,
                        node_id: enroll.node_id,
                        hostname: &enroll.hostname,
                        token_id: enroll.bootstrap_token_id,
                        agent_id,
                        cert_sha256: peer_cert_sha256,
                        expires_at: exp,
                    },
                    now,
                )?;
                Ok(ControllerRpcResponse {
                    protocol_version: PROTOCOL_VERSION.to_string(),
                    ok: true,
                    message: "enrolled".to_string(),
                    assigned_agent_id: Some(agent_id),
                    gap_detected: false,
                    pending_commands: Vec::new(),
                })
            }
            ProtocolMessage::RotationRequest(rot) => {
                let (auth_agent, auth_node) =
                    self.store.authenticate_peer_cert(peer_cert_sha256, now)?;
                if auth_agent != rot.agent_id
                    || auth_node != rot.node_id
                    || rot.current_cert_sha256 != peer_cert_sha256
                {
                    return Err(ControlPlaneError::Auth(
                        "rotation request identity or current_cert_sha256 mismatch".into(),
                    ));
                }
                let exp = req.requested_cert_expires_at.unwrap_or_else(|| {
                    Timestamp::from_second(now.as_second() + 86_400 * 30).unwrap_or(now)
                });
                self.store.rotate_agent_cert(
                    rot.agent_id,
                    rot.node_id,
                    &rot.current_cert_sha256,
                    &rot.new_csr_sha256,
                    exp,
                    now,
                )?;
                Ok(ControllerRpcResponse {
                    protocol_version: PROTOCOL_VERSION.to_string(),
                    ok: true,
                    message: "rotated".to_string(),
                    assigned_agent_id: Some(rot.agent_id),
                    gap_detected: false,
                    pending_commands: Vec::new(),
                })
            }
            ProtocolMessage::Heartbeat(hb) => {
                let (auth_agent, auth_node) =
                    self.store.authenticate_peer_cert(peer_cert_sha256, now)?;
                if auth_agent != hb.agent_id || auth_node != hb.node_id {
                    return Err(ControlPlaneError::Auth(
                        "heartbeat agent_id/node_id does not match mTLS certificate".into(),
                    ));
                }
                let gap = self.store.record_heartbeat(
                    hb.node_id,
                    hb.boot_id,
                    hb.sequence_number,
                    hb.capability_generation,
                    hb.health,
                    now,
                )?;
                if let Some(inv) = req.inventory {
                    let json = serde_json::to_string(&inv)?;
                    self.store.record_node_inventory(
                        hb.node_id,
                        hb.capability_generation,
                        &json,
                        now,
                    )?;
                }
                let cmds = self.drain_commands_for(hb.agent_id);
                Ok(ControllerRpcResponse {
                    protocol_version: PROTOCOL_VERSION.to_string(),
                    ok: true,
                    message: "heartbeat_ack".to_string(),
                    assigned_agent_id: Some(hb.agent_id),
                    gap_detected: gap,
                    pending_commands: cmds,
                })
            }
            ProtocolMessage::TelemetryBatch(batch) => {
                let (auth_agent, auth_node) =
                    self.store.authenticate_peer_cert(peer_cert_sha256, now)?;
                if auth_agent != batch.agent_id || auth_node != batch.node_id {
                    return Err(ControlPlaneError::Auth(
                        "telemetry_batch identity does not match mTLS certificate".into(),
                    ));
                }
                if let Some(inv) = req.inventory {
                    let json = serde_json::to_string(&inv)?;
                    self.store.record_node_inventory(
                        batch.node_id,
                        batch.sequence_number,
                        &json,
                        now,
                    )?;
                }
                let cmds = self.drain_commands_for(batch.agent_id);
                Ok(ControllerRpcResponse {
                    protocol_version: PROTOCOL_VERSION.to_string(),
                    ok: true,
                    message: format!("telemetry_ack:{}", batch.samples.len()),
                    assigned_agent_id: Some(batch.agent_id),
                    gap_detected: batch.gap_detected,
                    pending_commands: cmds,
                })
            }
            ProtocolMessage::CommandResult(res) => {
                let (auth_agent, _) = self.store.authenticate_peer_cert(peer_cert_sha256, now)?;
                if auth_agent != res.agent_id {
                    return Err(ControlPlaneError::Auth(
                        "command_result agent_id does not match mTLS certificate".into(),
                    ));
                }
                self.store
                    .complete_command_status(res.command_id, res.status)?;
                Ok(ControllerRpcResponse {
                    protocol_version: PROTOCOL_VERSION.to_string(),
                    ok: true,
                    message: "command_result_recorded".to_string(),
                    assigned_agent_id: Some(res.agent_id),
                    gap_detected: false,
                    pending_commands: Vec::new(),
                })
            }
            _ => {
                self.store
                    .complete_command_status(Uuid::nil(), CommandStatus::Rejected)
                    .ok();
                Err(ControlPlaneError::Auth(
                    "unsupported controller request message kind".into(),
                ))
            }
        }
    }

    /// Counts currently stale nodes excluded from allocatable capacity.
    pub fn count_stale_nodes(&self, now: Timestamp) -> Result<usize, ControlPlaneError> {
        Ok(self
            .list_nodes_at(now)?
            .into_iter()
            .filter(|n| n.stale)
            .count())
    }

    /// Renders Prometheus exposition metrics for controller health, node state, and queued RPCs.
    pub fn render_prometheus_metrics(&self, now: Timestamp) -> Result<String, ControlPlaneError> {
        let nodes = self.list_nodes_at(now)?;
        let total = nodes.len();
        let allocatable = nodes.iter().filter(|n| n.allocatable && !n.stale).count();
        let stale = nodes.iter().filter(|n| n.stale).count();
        let pending_cmds: usize = self
            .pending_commands
            .lock()
            .unwrap()
            .values()
            .map(VecDeque::len)
            .sum();

        let mut out = String::new();
        out.push_str("# HELP cuprum_hpc_nodes_total Total registered HPC cluster nodes.\n");
        out.push_str("# TYPE cuprum_hpc_nodes_total gauge\n");
        out.push_str(&format!(
            "cuprum_hpc_nodes_total{{cluster_id=\"{}\"}} {total}\n",
            self.cluster_id
        ));
        out.push_str(
            "# HELP cuprum_hpc_nodes_allocatable Registered non-stale allocatable nodes.\n",
        );
        out.push_str("# TYPE cuprum_hpc_nodes_allocatable gauge\n");
        out.push_str(&format!(
            "cuprum_hpc_nodes_allocatable{{cluster_id=\"{}\"}} {allocatable}\n",
            self.cluster_id
        ));
        out.push_str("# HELP cuprum_hpc_nodes_stale Nodes exceeding heartbeat staleness TTL.\n");
        out.push_str("# TYPE cuprum_hpc_nodes_stale gauge\n");
        out.push_str(&format!(
            "cuprum_hpc_nodes_stale{{cluster_id=\"{}\"}} {stale}\n",
            self.cluster_id
        ));
        out.push_str(
            "# HELP cuprum_hpc_pending_commands Queued allowlisted RPC commands awaiting delivery.\n",
        );
        out.push_str("# TYPE cuprum_hpc_pending_commands gauge\n");
        out.push_str(&format!(
            "cuprum_hpc_pending_commands{{cluster_id=\"{}\"}} {pending_cmds}\n",
            self.cluster_id
        ));
        Ok(out)
    }

    /// Starts an HTTP/1.1 `/metrics` and `/healthz` endpoint bound to `listen_addr`.
    pub fn start_metrics_http_server(
        self,
        listen_addr: &str,
    ) -> Result<MetricsServerHandle, ControlPlaneError> {
        let listener = TcpListener::bind(listen_addr)?;
        let local_addr = listener.local_addr()?;
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = stop.clone();

        let join = std::thread::spawn(move || {
            for stream in listener.incoming() {
                if stop_flag.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(mut stream) = stream else { continue };
                if stop_flag.load(Ordering::SeqCst) {
                    break;
                }
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                let mut req_buf = [0u8; 1024];
                let n = stream.read(&mut req_buf).unwrap_or(0);
                let first_line = std::str::from_utf8(&req_buf[..n])
                    .unwrap_or("")
                    .lines()
                    .next()
                    .unwrap_or("");
                let (status, content_type, body) = if first_line.starts_with("GET /metrics") {
                    match self.render_prometheus_metrics(Timestamp::now()) {
                        Ok(text) => ("200 OK", "text/plain; version=0.0.4; charset=utf-8", text),
                        Err(e) => (
                            "500 Internal Server Error",
                            "text/plain; charset=utf-8",
                            format!("metrics error: {e}\n"),
                        ),
                    }
                } else if first_line.starts_with("GET /healthz") {
                    ("200 OK", "text/plain; charset=utf-8", "ok\n".to_string())
                } else {
                    (
                        "404 Not Found",
                        "text/plain; charset=utf-8",
                        "not found\n".to_string(),
                    )
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
            }
        });

        Ok(MetricsServerHandle {
            local_addr,
            stop,
            join: Some(join),
        })
    }

    /// Starts the mTLS server loop using `DEFAULT_MAX_CONTROLLER_CONNECTIONS`.
    pub fn start_mtls_server(
        self,
        listen_addr: &str,
        ca_cert_pem: &str,
        server_cert_pem: &str,
        server_key_pem: &str,
    ) -> Result<ControllerServerHandle, ControlPlaneError> {
        self.start_mtls_server_with_limits(
            listen_addr,
            ca_cert_pem,
            server_cert_pem,
            server_key_pem,
            DEFAULT_MAX_CONTROLLER_CONNECTIONS,
        )
    }

    /// Starts the mTLS server loop with an explicit cap on concurrent active connections.
    pub fn start_mtls_server_with_limits(
        self,
        listen_addr: &str,
        ca_cert_pem: &str,
        server_cert_pem: &str,
        server_key_pem: &str,
        max_connections: usize,
    ) -> Result<ControllerServerHandle, ControlPlaneError> {
        use std::sync::atomic::AtomicUsize;
        let tls_cfg = build_mtls_server_config(ca_cert_pem, server_cert_pem, server_key_pem)?;
        let listener = TcpListener::bind(listen_addr)?;
        let local_addr = listener.local_addr()?;
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = stop.clone();
        let active_conns = Arc::new(AtomicUsize::new(0));
        let cap = max_connections.max(1);

        let join = std::thread::spawn(move || {
            for stream in listener.incoming() {
                if stop_flag.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(stream) = stream else { continue };
                if stop_flag.load(Ordering::SeqCst) {
                    break;
                }
                let prev = active_conns.fetch_add(1, Ordering::AcqRel);
                if prev >= cap {
                    active_conns.fetch_sub(1, Ordering::AcqRel);
                    drop(stream);
                    continue;
                }
                let controller = self.clone();
                let cfg = tls_cfg.clone();
                let counter = active_conns.clone();
                std::thread::spawn(move || {
                    let _ = handle_tls_connection(controller, cfg, stream);
                    counter.fetch_sub(1, Ordering::AcqRel);
                });
            }
        });

        Ok(ControllerServerHandle {
            local_addr,
            stop,
            join: Some(join),
        })
    }
}

fn handle_tls_connection(
    controller: HpcController,
    tls_cfg: Arc<rustls::ServerConfig>,
    stream: TcpStream,
) -> Result<(), ControlPlaneError> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

    let conn = ServerConnection::new(tls_cfg)
        .map_err(|e| ControlPlaneError::Mtls(format!("ServerConnection failed: {e}")))?;
    let mut tls = rustls::StreamOwned::new(conn, stream);
    // Complete TLS handshake before accessing peer_certificates
    let mut peek_line = String::new();
    {
        let mut reader = BufReader::new((&mut tls).take(MAX_CONTROLLER_FRAME_BYTES as u64));
        reader.read_line(&mut peek_line)?;
    }

    let peer_fp = tls
        .conn
        .peer_certificates()
        .and_then(|certs| certs.first())
        .map(cert_der_sha256)
        .ok_or_else(|| ControlPlaneError::Auth("missing mTLS client certificate".into()))?;

    let resp = match serde_json::from_str::<AgentRpcRequest>(peek_line.trim()) {
        Ok(req) => match controller.handle_request(&peer_fp, req, Timestamp::now()) {
            Ok(ok) => ok,
            Err(err) => ControllerRpcResponse {
                protocol_version: PROTOCOL_VERSION.to_string(),
                ok: false,
                message: err.to_string(),
                assigned_agent_id: None,
                gap_detected: false,
                pending_commands: Vec::new(),
            },
        },
        Err(e) => ControllerRpcResponse {
            protocol_version: PROTOCOL_VERSION.to_string(),
            ok: false,
            message: format!("malformed request envelope: {e}"),
            assigned_agent_id: None,
            gap_detected: false,
            pending_commands: Vec::new(),
        },
    };

    let line = serde_json::to_string(&resp)? + "\n";
    tls.write_all(line.as_bytes())?;
    tls.flush()?;
    Ok(())
}
