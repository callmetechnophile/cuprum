//! Cuprum HPC single-cluster controller and separate unprivileged node-agent runtime (`H5`).
//!
//! Keeps workstation local Unix-socket IPC (`ipc-server` / `cuprumd`) completely separate,
//! enforces mTLS identity + certificate revocation, preserves OpenPBS as scheduler of record,
//! bounds telemetry spooling, and enforces strictly allowlisted idempotent RPCs.

pub mod accounting;
pub mod admin;
pub mod agent;
pub mod bootstrap;
pub mod controller;
pub mod event_bus;
pub mod mcp;
pub mod mtls;
pub mod store;

use hpc_contracts::ContractError;
use thiserror::Error;

/// Maximum queued telemetry/heartbeat envelopes in node-agent local spool (`H5`).
pub const DEFAULT_AGENT_SPOOL_CAPACITY: usize = 1024;

/// Default staleness timeout after which quiet nodes are excluded from allocatable capacity.
pub const DEFAULT_HEARTBEAT_STALE_SECS: i64 = 90;

#[derive(Debug, Error)]
pub enum ControlPlaneError {
    #[error("SQLite control-plane storage error: {0}")]
    Sqlite(#[from] rusqlite::Error),

    #[error("non-local controller database storage rejected (`{0}`, ADR-011)")]
    UnsupportedControllerStorage(String),

    #[error("mTLS transport error: {0}")]
    Mtls(String),

    #[error("authentication or certificate error: {0}")]
    Auth(String),

    #[error("protocol or contract violation: {0}")]
    Contract(#[from] ContractError),

    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}
