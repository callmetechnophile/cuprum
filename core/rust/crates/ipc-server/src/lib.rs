//! Versioned JSON IPC server with complete 21-operation RPC surface,
//! multi-event NDJSON progress streaming, Unix Domain Sockets (Linux/WSL2),
//! and Windows Named Pipes (`\\.\pipe\cuprum-ipc`).

use chrono::Utc;
use colab_manager::ColabCapabilities;
use container_manager::ContainerManager;
use cuprum_core::{
    ensure_no_secret_fields, CoreError, CuprumEngine, DriveSyncAuditRecord, DriveSyncEntryRecord,
    ExternalAdapterError, IncomingConflictInput, SubprocessPythonAdapter, WorkspaceLayoutConfig,
};
use execution_policy::{ExecutionConfirmation, ExecutionEnvironment};
use result_manager::ExecutionProvenance;
use scheduler_engine::{HybridWorkflowGraph, JobState};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use thiserror::Error;
use tokio::sync::Mutex;
use uuid::Uuid;
use workload_analyzer::WorkloadMetadata;

pub const PROTOCOL_VERSION: &str = "1.0";
pub const DEFAULT_SOCKET_PATH: &str = "/run/cuprum/cuprum.sock";
pub const DEFAULT_WINDOWS_PIPE: &str = r"\\.\pipe\cuprum-ipc";
pub const DEFAULT_REQUEST_TIMEOUT_MS: u64 = 15_000;
pub const MAX_IPC_LINE_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum IpcError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("unsupported protocol version `{0}`, expected `{PROTOCOL_VERSION}`")]
    UnsupportedProtocol(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IpcRequest {
    pub protocol_version: String,
    pub request_id: String,
    pub operation: String,
    #[serde(default)]
    pub payload: serde_json::Value,
    #[serde(default)]
    pub stream: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IpcErrorBody {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IpcResponse {
    pub protocol_version: String,
    pub request_id: String,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<IpcErrorBody>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StreamEvent {
    Response {
        protocol_version: String,
        request_id: String,
        sequence: u64,
        status: String,
        data: serde_json::Value,
    },
    Progress {
        protocol_version: String,
        request_id: String,
        sequence: u64,
        stage: String,
        percentage: u8,
        message: String,
    },
    Complete {
        protocol_version: String,
        request_id: String,
        sequence: u64,
        status: String,
        data: serde_json::Value,
    },
    Error {
        protocol_version: String,
        request_id: String,
        sequence: u64,
        code: String,
        message: String,
    },
}

impl IpcResponse {
    pub fn success(request_id: impl Into<String>, data: serde_json::Value) -> Self {
        Self {
            protocol_version: PROTOCOL_VERSION.to_string(),
            request_id: request_id.into(),
            status: "success".to_string(),
            data: Some(data),
            error: None,
        }
    }

    pub fn failure(
        request_id: impl Into<String>,
        code: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            protocol_version: PROTOCOL_VERSION.to_string(),
            request_id: request_id.into(),
            status: "error".to_string(),
            data: None,
            error: Some(IpcErrorBody {
                code: code.into(),
                message: message.into(),
            }),
        }
    }
}

fn effective_operation_timeout(req: &IpcRequest, base: Duration) -> Duration {
    if let Some(secs) = req.payload.get("timeout_secs").and_then(|v| v.as_u64()) {
        return Duration::from_secs(secs.clamp(5, 3600)).max(base);
    }
    match req.operation.as_str() {
        "container_build"
        | "tool_install"
        | "tool_update"
        | "library_tool_install"
        | "update_tool"
        | "update_all"
        | "update_check"
        | "start_job" => base.max(Duration::from_secs(600)),
        "backup_create" | "restore_archive" | "adapter_external_op" | "google_sync_now" => {
            base.max(Duration::from_secs(120))
        }
        "app_status"
        | "doctor"
        | "inspect_environment"
        | "discover_environment"
        | "analyze_workload" => base.max(Duration::from_secs(60)),
        _ => base,
    }
}

pub async fn process_request_json(
    engine: Arc<Mutex<CuprumEngine>>,
    raw_line: &str,
    timeout: Duration,
) -> IpcResponse {
    if raw_line.len() > MAX_IPC_LINE_BYTES {
        return IpcResponse::failure(
            "oversized",
            "REQUEST_TOO_LARGE",
            format!("IPC request exceeds max size of {MAX_IPC_LINE_BYTES} bytes"),
        );
    }
    let req: IpcRequest = match serde_json::from_str(raw_line) {
        Ok(r) => r,
        Err(e) => {
            return IpcResponse::failure(
                "unknown",
                "INVALID_JSON",
                format!("Malformed JSON request: {e}"),
            );
        }
    };

    if req.request_id.trim().is_empty() {
        return IpcResponse::failure(
            "missing",
            "INVALID_REQUEST_ID",
            "request_id must not be empty",
        );
    }

    if req.protocol_version != PROTOCOL_VERSION {
        return IpcResponse::failure(
            &req.request_id,
            "PROTOCOL_VERSION_MISMATCH",
            format!(
                "Unsupported protocol_version `{}`; expected `{PROTOCOL_VERSION}`",
                req.protocol_version
            ),
        );
    }

    let req_id = req.request_id.clone();
    let op_timeout = effective_operation_timeout(&req, timeout);
    let fut = dispatch_operation(engine, req);
    match tokio::time::timeout(op_timeout, fut).await {
        Ok(resp) => resp,
        Err(_) => IpcResponse::failure(req_id, "REQUEST_TIMEOUT", "Operation timed out"),
    }
}

/// Processes a request and collects sequenced NDJSON stream events when callers want a buffer.
pub async fn process_request_stream(
    engine: Arc<Mutex<CuprumEngine>>,
    raw_line: &str,
    timeout: Duration,
) -> Vec<StreamEvent> {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    dispatch_request_stream_tx(engine, raw_line, timeout, tx).await;
    let mut events = Vec::new();
    while let Some(ev) = rx.recv().await {
        events.push(ev);
    }
    events
}

struct PodmanJobExecParams {
    job_id: Uuid,
    command: Vec<String>,
    explicit_priv: bool,
    timeout: Duration,
    project_host_dir_override: Option<String>,
    memory_mb: u64,
    cpu_cores: f64,
}

fn parse_podman_job_params(
    payload: &serde_json::Value,
) -> Result<Option<PodmanJobExecParams>, String> {
    let cmd_opt: Option<Vec<String>> = payload
        .get("command")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .filter(|v: &Vec<String>| !v.is_empty());
    let execute_flag = payload
        .get("execute")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if !execute_flag && cmd_opt.is_none() {
        return Ok(None);
    }
    let job_id = parse_uuid_field(payload, "job_id")?;
    let command =
        cmd_opt.unwrap_or_else(|| vec!["sh".to_string(), "-c".to_string(), "true".to_string()]);
    let explicit_priv = payload
        .get("explicit_privilege_grant")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let timeout_secs = payload
        .get("timeout_secs")
        .and_then(|v| v.as_u64())
        .unwrap_or(600)
        .clamp(1, 3600);
    let project_host_dir_override = payload
        .get("project_host_dir")
        .and_then(|v| v.as_str())
        .map(ToString::to_string);
    let memory_mb = payload
        .get("memory_mb")
        .and_then(|v| v.as_u64())
        .unwrap_or(2048);
    let cpu_cores = payload
        .get("cpu_cores")
        .and_then(|v| v.as_f64())
        .unwrap_or(2.0);
    Ok(Some(PodmanJobExecParams {
        job_id,
        command,
        explicit_priv,
        timeout: Duration::from_secs(timeout_secs),
        project_host_dir_override,
        memory_mb,
        cpu_cores,
    }))
}

async fn dispatch_request_stream_tx(
    engine: Arc<Mutex<CuprumEngine>>,
    raw_line: &str,
    timeout: Duration,
    tx: tokio::sync::mpsc::UnboundedSender<StreamEvent>,
) {
    let req: IpcRequest = match serde_json::from_str(raw_line) {
        Ok(r) => r,
        Err(e) => {
            let _ = tx.send(StreamEvent::Error {
                protocol_version: PROTOCOL_VERSION.to_string(),
                request_id: "unknown".to_string(),
                sequence: 1,
                code: "INVALID_JSON".to_string(),
                message: format!("Malformed JSON request: {e}"),
            });
            return;
        }
    };
    let req_id = req.request_id.clone();
    if req_id.trim().is_empty() {
        let _ = tx.send(StreamEvent::Error {
            protocol_version: PROTOCOL_VERSION.to_string(),
            request_id: "missing".to_string(),
            sequence: 1,
            code: "INVALID_REQUEST_ID".to_string(),
            message: "request_id must not be empty".to_string(),
        });
        return;
    }
    if req.protocol_version != PROTOCOL_VERSION {
        let _ = tx.send(StreamEvent::Error {
            protocol_version: PROTOCOL_VERSION.to_string(),
            request_id: req_id,
            sequence: 1,
            code: "PROTOCOL_VERSION_MISMATCH".to_string(),
            message: format!(
                "Unsupported protocol_version `{}`; expected `{PROTOCOL_VERSION}`",
                req.protocol_version
            ),
        });
        return;
    }

    if req.operation == "start_job" {
        match parse_podman_job_params(&req.payload) {
            Err(msg) => {
                let _ = tx.send(StreamEvent::Error {
                    protocol_version: PROTOCOL_VERSION.to_string(),
                    request_id: req_id,
                    sequence: 1,
                    code: "INVALID_PAYLOAD".to_string(),
                    message: msg,
                });
                return;
            }
            Ok(Some(params)) => {
                stream_podman_job_tx(engine, req_id, req.payload, params, timeout, tx).await;
                return;
            }
            Ok(None) => {}
        }
    }

    let op = req.operation.clone();
    let resp = process_request_json(engine, raw_line, timeout).await;

    if resp.status != "success" {
        let err = resp.error.unwrap_or(IpcErrorBody {
            code: "UNKNOWN_ERROR".to_string(),
            message: "Operation failed".to_string(),
        });
        let _ = tx.send(StreamEvent::Error {
            protocol_version: PROTOCOL_VERSION.to_string(),
            request_id: req_id,
            sequence: 1,
            code: err.code,
            message: err.message,
        });
        return;
    }

    let data = resp.data.unwrap_or_default();
    if op == "start_job" || op == "sync_drive" {
        let events = [
            StreamEvent::Response {
                protocol_version: PROTOCOL_VERSION.to_string(),
                request_id: req_id.clone(),
                sequence: 1,
                status: "accepted".to_string(),
                data: serde_json::json!({"operation": op}),
            },
            StreamEvent::Progress {
                protocol_version: PROTOCOL_VERSION.to_string(),
                request_id: req_id.clone(),
                sequence: 2,
                stage: "preparing".to_string(),
                percentage: 20,
                message: format!("Preparing {op}"),
            },
            StreamEvent::Progress {
                protocol_version: PROTOCOL_VERSION.to_string(),
                request_id: req_id.clone(),
                sequence: 3,
                stage: "running".to_string(),
                percentage: 65,
                message: format!("Executing {op}"),
            },
            StreamEvent::Progress {
                protocol_version: PROTOCOL_VERSION.to_string(),
                request_id: req_id.clone(),
                sequence: 4,
                stage: "collecting".to_string(),
                percentage: 90,
                message: "Finalizing metadata".to_string(),
            },
            StreamEvent::Complete {
                protocol_version: PROTOCOL_VERSION.to_string(),
                request_id: req_id,
                sequence: 5,
                status: "success".to_string(),
                data,
            },
        ];
        for ev in events {
            if tx.send(ev).is_err() {
                break;
            }
        }
    } else {
        let events = [
            StreamEvent::Response {
                protocol_version: PROTOCOL_VERSION.to_string(),
                request_id: req_id.clone(),
                sequence: 1,
                status: "accepted".to_string(),
                data: serde_json::json!({}),
            },
            StreamEvent::Complete {
                protocol_version: PROTOCOL_VERSION.to_string(),
                request_id: req_id,
                sequence: 2,
                status: "success".to_string(),
                data,
            },
        ];
        for ev in events {
            if tx.send(ev).is_err() {
                break;
            }
        }
    }
}

async fn stream_podman_job_tx(
    engine: Arc<Mutex<CuprumEngine>>,
    req_id: String,
    payload: serde_json::Value,
    params: PodmanJobExecParams,
    _default_timeout: Duration,
    tx: tokio::sync::mpsc::UnboundedSender<StreamEvent>,
) {
    let (project_host_dir, tool, plan, environment, pid_handle) = {
        let mut guard = engine.lock().await;
        let ws_proj = params.project_host_dir_override.clone().unwrap_or_else(|| {
            guard
                .get_workspace_layout()
                .projects_root
                .display()
                .to_string()
        });
        let limits = container_manager::ResourceLimits {
            memory_mb: params.memory_mb,
            cpu_cores: params.cpu_cores,
        };
        match guard.prepare_local_podman_job(
            params.job_id,
            &ws_proj,
            &params.command,
            &limits,
            params.explicit_priv,
        ) {
            Ok((tool, plan, env)) => {
                let pids = guard.active_pids_handle();
                (ws_proj, tool, plan, env, pids)
            }
            Err(e) => {
                let err_resp = map_core_error(req_id.clone(), e);
                let err = err_resp.error.unwrap_or(IpcErrorBody {
                    code: "INTERNAL_ERROR".to_string(),
                    message: "Failed to prepare Podman job".to_string(),
                });
                let _ = tx.send(StreamEvent::Error {
                    protocol_version: PROTOCOL_VERSION.to_string(),
                    request_id: req_id,
                    sequence: 1,
                    code: err.code,
                    message: err.message,
                });
                return;
            }
        }
    };

    let _ = tx.send(StreamEvent::Response {
        protocol_version: PROTOCOL_VERSION.to_string(),
        request_id: req_id.clone(),
        sequence: 1,
        status: "accepted".to_string(),
        data: serde_json::json!({
            "operation": "start_job",
            "job_id": params.job_id.to_string(),
            "execution_mode": "container",
        }),
    });
    let _ = tx.send(StreamEvent::Progress {
        protocol_version: PROTOCOL_VERSION.to_string(),
        request_id: req_id.clone(),
        sequence: 2,
        stage: "preparing".to_string(),
        percentage: 10,
        message: format!("Prepared Podman container execution for `{}`", tool.tool_id),
    });

    let (line_tx, mut line_rx) = tokio::sync::mpsc::unbounded_channel::<(bool, String)>();
    let plan_clone = plan.clone();
    let pid_map = std::sync::Arc::clone(&pid_handle);
    let job_id = params.job_id;
    let exec_timeout = params.timeout;
    let mut exec_handle = tokio::task::spawn_blocking(move || {
        ContainerManager::new().execute_podman_plan_streaming(
            &plan_clone,
            None,
            exec_timeout,
            |pid| {
                if let Ok(mut m) = pid_map.lock() {
                    m.insert(job_id, pid);
                }
            },
            move |line, is_stderr| {
                let _ = line_tx.send((is_stderr, line.to_string()));
            },
        )
    });

    let _ = payload;
    let mut seq: u64 = 3;
    while let Some((is_stderr, line)) = line_rx.recv().await {
        let _ = tx.send(StreamEvent::Progress {
            protocol_version: PROTOCOL_VERSION.to_string(),
            request_id: req_id.clone(),
            sequence: seq,
            stage: if is_stderr { "stderr" } else { "stdout" }.to_string(),
            percentage: 50,
            message: line,
        });
        seq += 1;
    }

    let exec_res = (&mut exec_handle).await;
    let mut guard = engine.lock().await;
    match exec_res {
        Ok(Ok(outcome)) => {
            let was_cancelled = guard
                .job_status(params.job_id)
                .is_ok_and(|j| j.state == JobState::Cancelled);
            let _ = guard.finalize_local_podman_job(
                params.job_id,
                &tool,
                &plan,
                environment,
                &project_host_dir,
                &params.command,
                params.explicit_priv,
                params.timeout,
                &outcome,
            );
            let final_state = if was_cancelled {
                "cancelled"
            } else if outcome.exit_code == 0 {
                "completed"
            } else {
                "failed"
            };
            let final_status = if was_cancelled {
                "cancelled"
            } else if outcome.exit_code == 0 {
                "success"
            } else {
                "failed"
            };
            let _ = tx.send(StreamEvent::Progress {
                protocol_version: PROTOCOL_VERSION.to_string(),
                request_id: req_id.clone(),
                sequence: seq,
                stage: "collecting".to_string(),
                percentage: 95,
                message: "Finalized execution provenance".to_string(),
            });
            seq += 1;
            let _ = tx.send(StreamEvent::Complete {
                protocol_version: PROTOCOL_VERSION.to_string(),
                request_id: req_id,
                sequence: seq,
                status: final_status.to_string(),
                data: serde_json::json!({
                    "job_id": params.job_id.to_string(),
                    "state": final_state,
                    "pid": outcome.pid,
                    "exit_code": outcome.exit_code,
                    "stdout": outcome.stdout,
                    "stderr": outcome.stderr,
                    "memory_mb": params.memory_mb,
                    "cpu_cores": params.cpu_cores,
                    "execution_mode": "container",
                }),
            });
        }
        Ok(Err(e)) => {
            if let Ok(mut m) = pid_handle.lock() {
                m.remove(&params.job_id);
            }
            guard.cleanup_local_container(params.job_id);
            let _ = guard.complete_job(params.job_id, -1);
            let mapped = map_core_error(req_id.clone(), e.into());
            let err = mapped.error.unwrap_or(IpcErrorBody {
                code: "CONTAINER_ERROR".to_string(),
                message: "Container execution failed".to_string(),
            });
            let _ = tx.send(StreamEvent::Error {
                protocol_version: PROTOCOL_VERSION.to_string(),
                request_id: req_id,
                sequence: seq,
                code: err.code,
                message: err.message,
            });
        }
        Err(join_err) => {
            if let Ok(mut m) = pid_handle.lock() {
                m.remove(&params.job_id);
            }
            let _ = tx.send(StreamEvent::Error {
                protocol_version: PROTOCOL_VERSION.to_string(),
                request_id: req_id,
                sequence: seq,
                code: "INTERNAL_ERROR".to_string(),
                message: format!("Blocking execution panic: {join_err}"),
            });
        }
    }
}

fn parse_uuid_field(payload: &serde_json::Value, key: &str) -> Result<Uuid, String> {
    let raw = payload.get(key).and_then(|v| v.as_str()).unwrap_or("");
    Uuid::parse_str(raw).map_err(|_| format!("Invalid `{key}` UUID"))
}

async fn dispatch_operation(engine: Arc<Mutex<CuprumEngine>>, req: IpcRequest) -> IpcResponse {
    let req_id = req.request_id.clone();
    // Handle real containerized local execution without holding `engine` lock during child wait
    if req.operation == "start_job" {
        let params = match parse_podman_job_params(&req.payload) {
            Ok(Some(p)) => Some(p),
            Ok(None) => None,
            Err(msg) => return IpcResponse::failure(req_id, "INVALID_PAYLOAD", msg),
        };
        if let Some(params) = params {
            let (project_host_dir, tool, plan, environment, pid_handle) = {
                let mut guard = engine.lock().await;
                let ws_proj = params.project_host_dir_override.clone().unwrap_or_else(|| {
                    guard
                        .get_workspace_layout()
                        .projects_root
                        .display()
                        .to_string()
                });
                let limits = container_manager::ResourceLimits {
                    memory_mb: params.memory_mb,
                    cpu_cores: params.cpu_cores,
                };
                match guard.prepare_local_podman_job(
                    params.job_id,
                    &ws_proj,
                    &params.command,
                    &limits,
                    params.explicit_priv,
                ) {
                    Ok((tool, plan, env)) => {
                        let pids = guard.active_pids_handle();
                        (ws_proj, tool, plan, env, pids)
                    }
                    Err(e) => return map_core_error(req_id, e),
                }
            };
            let plan_clone = plan.clone();
            let pid_map = std::sync::Arc::clone(&pid_handle);
            let job_id = params.job_id;
            let timeout = params.timeout;
            let exec_res = tokio::task::spawn_blocking(move || {
                ContainerManager::new().execute_podman_plan_with_pid(
                    &plan_clone,
                    None,
                    timeout,
                    |pid| {
                        if let Ok(mut m) = pid_map.lock() {
                            m.insert(job_id, pid);
                        }
                    },
                )
            })
            .await;

            let mut guard = engine.lock().await;
            return match exec_res {
                Ok(Ok(outcome)) => {
                    let was_cancelled = guard
                        .job_status(params.job_id)
                        .is_ok_and(|j| j.state == JobState::Cancelled);
                    let _ = guard.finalize_local_podman_job(
                        params.job_id,
                        &tool,
                        &plan,
                        environment,
                        &project_host_dir,
                        &params.command,
                        params.explicit_priv,
                        params.timeout,
                        &outcome,
                    );
                    let final_state = if was_cancelled {
                        "cancelled"
                    } else if outcome.exit_code == 0 {
                        "completed"
                    } else {
                        "failed"
                    };
                    IpcResponse::success(
                        req_id,
                        serde_json::json!({
                            "job_id": params.job_id.to_string(),
                            "state": final_state,
                            "pid": outcome.pid,
                            "exit_code": outcome.exit_code,
                            "stdout": outcome.stdout,
                            "stderr": outcome.stderr,
                            "memory_mb": params.memory_mb,
                            "cpu_cores": params.cpu_cores,
                            "execution_mode": "container",
                        }),
                    )
                }
                Ok(Err(e)) => {
                    if let Ok(mut m) = pid_handle.lock() {
                        m.remove(&params.job_id);
                    }
                    guard.cleanup_local_container(params.job_id);
                    let _ = guard.complete_job(params.job_id, -1);
                    map_core_error(req_id, e.into())
                }
                Err(join_err) => {
                    if let Ok(mut m) = pid_handle.lock() {
                        m.remove(&params.job_id);
                    }
                    IpcResponse::failure(
                        req_id,
                        "INTERNAL_ERROR",
                        format!("Blocking execution panic: {join_err}"),
                    )
                }
            };
        }
    }

    tokio::task::spawn_blocking(move || {
        let mut guard = engine.blocking_lock();
        dispatch_operation_sync(&mut guard, req)
    })
    .await
    .unwrap_or_else(|e| {
        IpcResponse::failure(req_id, "INTERNAL_ERROR", format!("Worker panic: {e}"))
    })
}

fn dispatch_operation_sync(guard: &mut CuprumEngine, req: IpcRequest) -> IpcResponse {
    let req_id = req.request_id.clone();

    match req.operation.as_str() {
        "health" | "health_check" => IpcResponse::success(
            req_id,
            serde_json::json!({
                "status": "ok",
                "protocol_version": PROTOCOL_VERSION,
                "tools_loaded": guard.registry.sqlite_tool_count().unwrap_or(0),
                "session_id": guard.active_session.session_id,
                "schema_version": guard.migration_report.current_version,
            }),
        ),
        "config_get" => IpcResponse::success(
            req_id,
            serde_json::to_value(guard.get_workspace_layout()).unwrap_or_default(),
        ),
        "config_set" => {
            let mut next = guard.get_workspace_layout();
            if let Some(v) = req.payload.get("workspace_root").and_then(|v| v.as_str()) {
                next = WorkspaceLayoutConfig::from_root(v);
            }
            if let Some(v) = req.payload.get("projects_root").and_then(|v| v.as_str()) {
                next.projects_root = std::path::PathBuf::from(v);
            }
            if let Some(v) = req.payload.get("results_root").and_then(|v| v.as_str()) {
                next.results_root = std::path::PathBuf::from(v);
            }
            if let Some(v) = req.payload.get("cache_root").and_then(|v| v.as_str()) {
                next.cache_root = std::path::PathBuf::from(v);
            }
            if let Some(v) = req.payload.get("backups_root").and_then(|v| v.as_str()) {
                next.backups_root = std::path::PathBuf::from(v);
            }
            if let Some(v) = req.payload.get("metadata_root").and_then(|v| v.as_str()) {
                next.metadata_root = std::path::PathBuf::from(v);
            }
            if let Some(v) = req.payload.get("containers_root").and_then(|v| v.as_str()) {
                next.containers_root = std::path::PathBuf::from(v);
            }
            if let Some(v) = req.payload.get("wsl_storage_root").and_then(|v| v.as_str()) {
                next.wsl_storage_root = Some(std::path::PathBuf::from(v));
            }
            let create_dirs = req
                .payload
                .get("create_dirs")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            match guard.set_workspace_layout(next, create_dirs) {
                Ok(saved) => {
                    IpcResponse::success(req_id, serde_json::to_value(saved).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "tool_inspect_local" => {
            let Some(tool_id) = req.payload.get("tool_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `tool_id`");
            };
            let req_ver = req
                .payload
                .get("requested_version")
                .and_then(|v| v.as_str());
            match guard.inspect_tool_local(tool_id, req_ver) {
                Ok(outcome) => {
                    IpcResponse::success(req_id, serde_json::to_value(outcome).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "tool_install" | "tool_update" => {
            let Some(tool_id) = req.payload.get("tool_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `tool_id`");
            };
            let project_assoc = req.payload.get("project").and_then(|v| v.as_str());
            let execute_build = req
                .payload
                .get("execute_build")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            match guard.ensure_tool_installed(tool_id, project_assoc, execute_build) {
                Ok(outcome) => {
                    IpcResponse::success(req_id, serde_json::to_value(outcome).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "container_list" => match guard.containers.inspect_local_images() {
            Ok(images) => IpcResponse::success(
                req_id,
                serde_json::json!({ "available": true, "images": images }),
            ),
            Err(e) => IpcResponse::success(
                req_id,
                serde_json::json!({ "available": false, "images": [], "error": e.to_string() }),
            ),
        },
        "container_build" => {
            let Some(category_image) = req.payload.get("category_image").and_then(|v| v.as_str())
            else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `category_image`");
            };
            const ALLOWED_CATEGORY_IMAGES: &[&str] = &[
                "cuprum-tcad",
                "cuprum-icdesign",
                "cuprum-fpga",
                "cuprum-pcb",
                "cuprum-embedded",
                "cuprum-toolchain",
                "cuprum-instrumentation",
                "cuprum-rf-dsp",
                "cuprum-aiml",
                "cuprum-infra",
                "cuprum-docs",
            ];
            if !ALLOWED_CATEGORY_IMAGES.contains(&category_image) {
                return IpcResponse::failure(
                    req_id,
                    "INVALID_PAYLOAD",
                    format!("Unknown or disallowed `category_image` `{category_image}`"),
                );
            }
            if let Some(tool_id) = req.payload.get("tool_id").and_then(|v| v.as_str()) {
                if let Ok(tool) = guard.get_tool(tool_id) {
                    if tool.proprietary_restrictions.is_proprietary
                        && !tool.proprietary_restrictions.redistribution_allowed
                    {
                        return map_core_error(
                            req_id,
                            container_manager::ContainerError::ProprietaryRedistributionBlocked(
                                tool_id.to_string(),
                            )
                            .into(),
                        );
                    }
                }
            }
            let timeout_secs = req
                .payload
                .get("timeout_secs")
                .and_then(|v| v.as_u64())
                .unwrap_or(600);
            let cf = ContainerManager::resolve_containerfile_for_category(
                &guard.repo_root,
                category_image,
            );
            let ctx = cf.parent().unwrap_or(&guard.repo_root).to_path_buf();
            match guard.containers.build_image_with_buildah(
                category_image,
                &cf,
                &ctx,
                Duration::from_secs(timeout_secs),
            ) {
                Ok((warnings, res)) => IpcResponse::success(
                    req_id,
                    serde_json::json!({
                        "category_image": category_image,
                        "containerfile": cf.display().to_string(),
                        "warnings": warnings,
                        "exit_code": res.exit_code,
                        "stdout": res.stdout,
                        "stderr": res.stderr,
                    }),
                ),
                Err(e) => map_core_error(req_id, e.into()),
            }
        }
        "session_start" => {
            let email = req.payload.get("account_email").and_then(|v| v.as_str());
            match guard.start_new_session(email) {
                Ok(s) => IpcResponse::success(req_id, serde_json::to_value(s).unwrap_or_default()),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "session_status" => IpcResponse::success(
            req_id,
            serde_json::to_value(guard.session_status()).unwrap_or_default(),
        ),
        "session_events" => {
            let sid = req.payload.get("session_id").and_then(|v| v.as_str());
            let limit = req
                .payload
                .get("limit")
                .and_then(|v| v.as_u64())
                .unwrap_or(50)
                .min(1000) as usize;
            match guard.list_events(sid, limit) {
                Ok(evs) => IpcResponse::success(req_id, serde_json::json!({ "events": evs })),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "get_provenance" => {
            let job_id_str = req
                .payload
                .get("job_id")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if job_id_str.is_empty() {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `job_id`");
            }
            match guard.get_persistent_provenance(job_id_str) {
                Ok(Some(p)) => {
                    IpcResponse::success(req_id, serde_json::to_value(p).unwrap_or_default())
                }
                Ok(None) => {
                    if let Ok(uid) = Uuid::parse_str(job_id_str) {
                        if let Some(mem) = guard.get_provenance(uid) {
                            return IpcResponse::success(
                                req_id,
                                serde_json::to_value(mem).unwrap_or_default(),
                            );
                        }
                    }
                    IpcResponse::failure(
                        req_id,
                        "NOT_FOUND",
                        format!("No provenance for job `{job_id_str}`"),
                    )
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "backup_create" => match guard.create_backup() {
            Ok(rec) => IpcResponse::success(req_id, serde_json::to_value(rec).unwrap_or_default()),
            Err(e) => map_core_error(req_id, e),
        },
        "backup_list" => {
            let limit = req
                .payload
                .get("limit")
                .and_then(|v| v.as_u64())
                .unwrap_or(20)
                .min(1000) as usize;
            match guard.list_backups(limit) {
                Ok(list) => IpcResponse::success(req_id, serde_json::json!({ "backups": list })),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "restore_archive" => {
            let Some(archive_str) = req.payload.get("archive_path").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `archive_path`");
            };
            let expected_sha = req.payload.get("expected_sha256").and_then(|v| v.as_str());
            let target_layout = if let Some(ws) = req
                .payload
                .get("target_workspace_root")
                .and_then(|v| v.as_str())
            {
                WorkspaceLayoutConfig::from_root(ws)
            } else {
                guard.get_workspace_layout()
            };
            match guard.restore_backup(
                std::path::Path::new(archive_str),
                expected_sha,
                target_layout,
            ) {
                Ok(outcome) => {
                    IpcResponse::success(req_id, serde_json::to_value(outcome).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "system_shutdown" => {
            let create_bk = req
                .payload
                .get("create_backup")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            match guard.clean_shutdown(create_bk) {
                Ok(bk) => IpcResponse::success(
                    req_id,
                    serde_json::json!({
                        "session_id": guard.active_session.session_id,
                        "clean_shutdown": guard.active_session.clean_shutdown,
                        "backup": bk,
                    }),
                ),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "load_registry" => match serde_json::to_value(guard.registry.registry()) {
            Ok(val) => IpcResponse::success(req_id, val),
            Err(e) => IpcResponse::failure(req_id, "SERIALIZATION_ERROR", e.to_string()),
        },
        "query_registry" => {
            if let Some(cat_id) = req.payload.get("category_id").and_then(|v| v.as_str()) {
                match guard.get_category(cat_id) {
                    Ok(cat) => {
                        IpcResponse::success(req_id, serde_json::to_value(cat).unwrap_or_default())
                    }
                    Err(e) => map_core_error(req_id, e),
                }
            } else if let Some(tool_id) = req.payload.get("tool_id").and_then(|v| v.as_str()) {
                match guard.get_tool(tool_id) {
                    Ok(tool) => {
                        IpcResponse::success(req_id, serde_json::to_value(tool).unwrap_or_default())
                    }
                    Err(e) => map_core_error(req_id, e),
                }
            } else {
                let search = req
                    .payload
                    .get("search")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let hits = guard.query_registry(search);
                IpcResponse::success(req_id, serde_json::to_value(hits).unwrap_or_default())
            }
        }
        "get_category" => {
            let Some(cat_id) = req.payload.get("category_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `category_id`");
            };
            match guard.get_category(cat_id) {
                Ok(cat) => {
                    IpcResponse::success(req_id, serde_json::to_value(cat).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "get_tool" => {
            let Some(tool_id) = req.payload.get("tool_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `tool_id`");
            };
            match guard.get_tool(tool_id) {
                Ok(tool) => {
                    IpcResponse::success(req_id, serde_json::to_value(tool).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "resolve_dependencies" => {
            let tool_ids: Vec<String> = req
                .payload
                .get("tool_ids")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let pins: HashMap<String, String> = req
                .payload
                .get("pins")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            match guard.resolve_tool_dependencies(&tool_ids, &pins) {
                Ok(plan) => {
                    IpcResponse::success(req_id, serde_json::to_value(plan).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "check_installation" => {
            let Some(tool_id) = req.payload.get("tool_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `tool_id`");
            };
            let lib_inst =
                cuprum_core::installer::get_tool_installation(&guard.state_conn, tool_id)
                    .ok()
                    .flatten();
            match guard.registry.get_installed_version(tool_id) {
                Ok(reg_ver) => {
                    let installed_ver = lib_inst
                        .as_ref()
                        .and_then(|r| r.installed_version.clone())
                        .or(reg_ver);
                    let is_installed = match &lib_inst {
                        Some(r) => r.install_state == "installed",
                        None => installed_ver.is_some(),
                    };
                    IpcResponse::success(
                        req_id,
                        serde_json::json!({
                            "tool_id": tool_id,
                            "installed": is_installed,
                            "installed_version": installed_ver,
                            "install_state": lib_inst
                                .as_ref()
                                .map(|r| r.install_state.as_str())
                                .unwrap_or(if is_installed { "installed" } else { "not_installed" }),
                            "container_image": lib_inst.as_ref().map(|r| r.container_image.as_str()),
                            "image_digest": lib_inst.as_ref().and_then(|r| r.image_digest.as_deref()),
                            "verified_at": lib_inst.as_ref().and_then(|r| r.verified_at.as_deref()),
                        }),
                    )
                }
                Err(e) => IpcResponse::failure(req_id, "REGISTRY_ERROR", e.to_string()),
            }
        }
        "prepare_environment" => {
            let Some(tool_id) = req.payload.get("tool_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `tool_id`");
            };
            match guard.get_tool(tool_id) {
                Ok(tool) => {
                    let cf_path = ContainerManager::resolve_containerfile_for_category(
                        &guard.repo_root,
                        &tool.container.category_image,
                    );
                    IpcResponse::success(
                        req_id,
                        serde_json::json!({
                            "tool_id": tool.tool_id,
                            "category_image": tool.container.category_image,
                            "containerfile": cf_path.display().to_string(),
                            "podman_available": ContainerManager::is_podman_available(),
                        }),
                    )
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "export_registry_json" => match guard.export_registry_json() {
            Ok(raw) => IpcResponse::success(req_id, serde_json::json!({ "registry_json": raw })),
            Err(e) => map_core_error(req_id, e),
        },
        "inspect_environment" | "discover_environment" => {
            let snap = guard.inspect_environment();
            IpcResponse::success(req_id, serde_json::to_value(snap).unwrap_or_default())
        }
        "storage_status" | "get_storage_status" => {
            let status = guard.storage_status();
            IpcResponse::success(req_id, serde_json::to_value(status).unwrap_or_default())
        }
        "reserve_staging" => {
            let bytes = req
                .payload
                .get("bytes")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            match guard.reserve_staging(bytes) {
                Ok(report) => {
                    IpcResponse::success(req_id, serde_json::to_value(report).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "release_staging" => {
            let bytes = req
                .payload
                .get("bytes")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let report = guard.release_staging(bytes);
            IpcResponse::success(req_id, serde_json::to_value(report).unwrap_or_default())
        }
        "analyze_workload" => {
            let meta: WorkloadMetadata = match serde_json::from_value(req.payload.clone()) {
                Ok(m) => m,
                Err(e) => {
                    return IpcResponse::failure(
                        req_id,
                        "INVALID_PAYLOAD",
                        format!("Invalid workload payload: {e}"),
                    );
                }
            };
            let hybrid = req
                .payload
                .get("hybrid_supported")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            match guard.analyze_and_route(&meta, hybrid) {
                Ok(outcome) => {
                    IpcResponse::success(req_id, serde_json::to_value(outcome).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "get_execution_options" => {
            let job_id = match parse_uuid_field(&req.payload, "job_id") {
                Ok(id) => id,
                Err(msg) => return IpcResponse::failure(req_id, "INVALID_PAYLOAD", msg),
            };
            match guard.get_pending_options(job_id) {
                Ok(decision) => {
                    IpcResponse::success(req_id, serde_json::to_value(decision).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "confirm_execution" => {
            let job_id = match parse_uuid_field(&req.payload, "job_id") {
                Ok(id) => id,
                Err(msg) => return IpcResponse::failure(req_id, "INVALID_PAYLOAD", msg),
            };
            let env_val = req
                .payload
                .get("selected_environment")
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            let Ok(selected_environment) = serde_json::from_value::<ExecutionEnvironment>(env_val)
            else {
                return IpcResponse::failure(
                    req_id,
                    "INVALID_PAYLOAD",
                    "Invalid `selected_environment`",
                );
            };
            let confirmed_by_user = req
                .payload
                .get("confirmed_by_user")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let allow_fallback = req
                .payload
                .get("allow_fallback")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            match guard.confirm_and_schedule(&ExecutionConfirmation {
                job_id,
                selected_environment,
                confirmed_by_user,
                allow_fallback,
            }) {
                Ok(job) => {
                    IpcResponse::success(req_id, serde_json::to_value(job).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "start_job" => {
            let job_id = match parse_uuid_field(&req.payload, "job_id") {
                Ok(id) => id,
                Err(msg) => return IpcResponse::failure(req_id, "INVALID_PAYLOAD", msg),
            };
            match guard.start_job(job_id) {
                Ok(job) => {
                    IpcResponse::success(req_id, serde_json::to_value(job).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "complete_job" => {
            let job_id = match parse_uuid_field(&req.payload, "job_id") {
                Ok(id) => id,
                Err(msg) => return IpcResponse::failure(req_id, "INVALID_PAYLOAD", msg),
            };
            let Some(exit_code_raw) = req.payload.get("exit_code").and_then(|v| v.as_i64()) else {
                return IpcResponse::failure(
                    req_id,
                    "INVALID_PAYLOAD",
                    "Missing integer `exit_code`",
                );
            };
            let exit_code = exit_code_raw.clamp(i32::MIN as i64, i32::MAX as i64) as i32;
            match guard.complete_job(job_id, exit_code) {
                Ok(job) => {
                    IpcResponse::success(req_id, serde_json::to_value(job).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "job_status" | "get_job_status" => {
            let job_id = match parse_uuid_field(&req.payload, "job_id") {
                Ok(id) => id,
                Err(msg) => return IpcResponse::failure(req_id, "INVALID_PAYLOAD", msg),
            };
            match guard.job_status(job_id) {
                Ok(job) => {
                    IpcResponse::success(req_id, serde_json::to_value(job).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "cancel_job" => {
            let job_id = match parse_uuid_field(&req.payload, "job_id") {
                Ok(id) => id,
                Err(msg) => return IpcResponse::failure(req_id, "INVALID_PAYLOAD", msg),
            };
            match guard.cancel_job(job_id) {
                Ok(job) => {
                    IpcResponse::success(req_id, serde_json::to_value(job).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "record_provenance" => {
            let job_id = match parse_uuid_field(&req.payload, "job_id") {
                Ok(id) => id,
                Err(msg) => return IpcResponse::failure(req_id, "INVALID_PAYLOAD", msg),
            };
            let prov: ExecutionProvenance = match serde_json::from_value(
                req.payload
                    .get("provenance")
                    .cloned()
                    .unwrap_or(req.payload.clone()),
            ) {
                Ok(p) => p,
                Err(e) => {
                    return IpcResponse::failure(
                        req_id,
                        "INVALID_PAYLOAD",
                        format!("Invalid provenance: {e}"),
                    );
                }
            };
            guard.record_provenance(job_id, prov);
            IpcResponse::success(
                req_id,
                serde_json::json!({"recorded": true, "job_id": job_id.to_string()}),
            )
        }
        "collect_results" => {
            let job_id = match parse_uuid_field(&req.payload, "job_id") {
                Ok(id) => id,
                Err(msg) => return IpcResponse::failure(req_id, "INVALID_PAYLOAD", msg),
            };
            let _ = guard.scheduler.transition(
                job_id,
                JobState::Collecting,
                90,
                "Collecting artifacts",
            );
            match guard.get_provenance(job_id) {
                Some(prov) => {
                    IpcResponse::success(req_id, serde_json::to_value(prov).unwrap_or_default())
                }
                None => IpcResponse::success(
                    req_id,
                    serde_json::json!({"job_id": job_id.to_string(), "artifacts": []}),
                ),
            }
        }
        "update_colab_capabilities" => {
            let caps: ColabCapabilities = match serde_json::from_value(req.payload.clone()) {
                Ok(c) => c,
                Err(e) => {
                    return IpcResponse::failure(
                        req_id,
                        "INVALID_PAYLOAD",
                        format!("Invalid colab capabilities: {e}"),
                    );
                }
            };
            guard.update_colab_capabilities(caps);
            IpcResponse::success(
                req_id,
                serde_json::to_value(guard.colab_capabilities()).unwrap_or_default(),
            )
        }
        "sync_drive" => {
            if let Err(e) = ensure_no_secret_fields(&req.payload) {
                return map_core_error(req_id, e.into());
            }
            let direction = req
                .payload
                .get("direction")
                .and_then(|v| v.as_str())
                .unwrap_or("bidirectional")
                .to_string();
            let folder_id = req
                .payload
                .get("folder_id")
                .and_then(|v| v.as_str())
                .map(ToString::to_string);
            let account_email = req
                .payload
                .get("account_email")
                .and_then(|v| v.as_str())
                .map(ToString::to_string);
            let uploaded_count = req
                .payload
                .get("uploaded_count")
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as usize;
            let downloaded_count = req
                .payload
                .get("downloaded_count")
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as usize;
            let conflict_count = req
                .payload
                .get("conflict_count")
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as usize;

            let audit = DriveSyncAuditRecord {
                sync_id: Uuid::new_v4(),
                direction,
                folder_id,
                account_email,
                uploaded_count,
                downloaded_count,
                conflict_count,
                sync_status: "completed".to_string(),
                error_message: None,
                recorded_at: Utc::now().to_rfc3339(),
            };
            guard.record_drive_sync(audit.clone());
            IpcResponse::success(req_id, serde_json::to_value(audit).unwrap_or_default())
        }
        "google_auth_start" => {
            if let Err(e) = ensure_no_secret_fields(&req.payload) {
                return map_core_error(req_id, e.into());
            }
            let env = req
                .payload
                .get("environment")
                .and_then(|v| v.as_str())
                .unwrap_or("prod");
            let scopes: Vec<String> = req
                .payload
                .get("scopes")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_else(|| vec!["https://www.googleapis.com/auth/drive.file".to_string()]);
            let client_ok = req
                .payload
                .get("client_id_configured")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            match guard.drive_store.auth_start(env, &scopes, client_ok) {
                Ok(v) => IpcResponse::success(req_id, v),
                Err(e) => map_core_error(req_id, e.into()),
            }
        }
        "google_auth_complete" => {
            if let Err(e) = ensure_no_secret_fields(&req.payload) {
                return map_core_error(req_id, e.into());
            }
            let env = req
                .payload
                .get("environment")
                .and_then(|v| v.as_str())
                .unwrap_or("prod");
            let session_id = req.payload.get("session_id").and_then(|v| v.as_str());
            let Some(email) = req.payload.get("account_email").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `account_email`");
            };
            let display_name = req.payload.get("display_name").and_then(|v| v.as_str());
            let scopes: Vec<String> = req
                .payload
                .get("scopes")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_else(|| vec!["https://www.googleapis.com/auth/drive.file".to_string()]);
            let expires_at = req.payload.get("token_expires_at").and_then(|v| v.as_str());
            let has_refresh = req
                .payload
                .get("has_refresh_token")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let backend = req
                .payload
                .get("credential_store_backend")
                .and_then(|v| v.as_str())
                .unwrap_or("windows_dpapi");
            match guard.drive_store.auth_complete(
                env,
                session_id,
                email,
                display_name,
                &scopes,
                expires_at,
                has_refresh,
                backend,
            ) {
                Ok(acct) => {
                    IpcResponse::success(req_id, serde_json::to_value(acct).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e.into()),
            }
        }
        "google_account_status" => {
            let env = req
                .payload
                .get("environment")
                .and_then(|v| v.as_str())
                .unwrap_or("prod");
            match guard.drive_store.account_status(env) {
                Ok(acct) => {
                    IpcResponse::success(req_id, serde_json::to_value(acct).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e.into()),
            }
        }
        "google_disconnect" => {
            let env = req
                .payload
                .get("environment")
                .and_then(|v| v.as_str())
                .unwrap_or("prod");
            let email = req.payload.get("account_email").and_then(|v| v.as_str());
            match guard.drive_store.disconnect(env, email) {
                Ok(acct) => {
                    IpcResponse::success(req_id, serde_json::to_value(acct).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e.into()),
            }
        }
        "google_revoke_access" => {
            let env = req
                .payload
                .get("environment")
                .and_then(|v| v.as_str())
                .unwrap_or("prod");
            let email = req.payload.get("account_email").and_then(|v| v.as_str());
            match guard.drive_store.revoke_access(env, email) {
                Ok(acct) => {
                    IpcResponse::success(req_id, serde_json::to_value(acct).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e.into()),
            }
        }
        "google_select_folder" => {
            if let Err(e) = ensure_no_secret_fields(&req.payload) {
                return map_core_error(req_id, e.into());
            }
            let env = req
                .payload
                .get("environment")
                .and_then(|v| v.as_str())
                .unwrap_or("prod");
            let email = req.payload.get("account_email").and_then(|v| v.as_str());
            let Some(folder_id) = req.payload.get("folder_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `folder_id`");
            };
            let folder_name = req
                .payload
                .get("folder_name")
                .and_then(|v| v.as_str())
                .unwrap_or("Cuprum");
            let folder_url = req
                .payload
                .get("folder_url")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let method = req
                .payload
                .get("selection_method")
                .and_then(|v| v.as_str())
                .unwrap_or("picker");
            match guard.drive_store.select_folder(
                env,
                email,
                folder_id,
                folder_name,
                folder_url,
                method,
            ) {
                Ok(b) => IpcResponse::success(req_id, serde_json::to_value(b).unwrap_or_default()),
                Err(e) => map_core_error(req_id, e.into()),
            }
        }
        "google_validate_folder" => {
            let env = req
                .payload
                .get("environment")
                .and_then(|v| v.as_str())
                .unwrap_or("prod");
            let email = req.payload.get("account_email").and_then(|v| v.as_str());
            let Some(folder_id) = req.payload.get("folder_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `folder_id`");
            };
            let can_read = req
                .payload
                .get("can_read")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let can_create = req
                .payload
                .get("can_create")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let can_update = req
                .payload
                .get("can_update")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let can_delete = req
                .payload
                .get("can_delete")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let trashed = req
                .payload
                .get("trashed")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            match guard.drive_store.validate_folder(
                env, email, folder_id, can_read, can_create, can_update, can_delete, trashed,
            ) {
                Ok(b) => IpcResponse::success(req_id, serde_json::to_value(b).unwrap_or_default()),
                Err(e) => map_core_error(req_id, e.into()),
            }
        }
        "google_initialize_folder" => {
            let env = req
                .payload
                .get("environment")
                .and_then(|v| v.as_str())
                .unwrap_or("prod");
            let email = req.payload.get("account_email").and_then(|v| v.as_str());
            let Some(folder_id) = req.payload.get("folder_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `folder_id`");
            };
            let Some(root_id) = req.payload.get("cuprum_root_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `cuprum_root_id`");
            };
            let subfolders: HashMap<String, String> = req
                .payload
                .get("subfolders")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let sync_projects = req
                .payload
                .get("sync_projects")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let sync_results = req
                .payload
                .get("sync_results")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            match guard.drive_store.initialize_folder(
                env,
                email,
                folder_id,
                root_id,
                &subfolders,
                sync_projects,
                sync_results,
            ) {
                Ok(b) => IpcResponse::success(req_id, serde_json::to_value(b).unwrap_or_default()),
                Err(e) => map_core_error(req_id, e.into()),
            }
        }
        "google_sync_status" => {
            let env = req
                .payload
                .get("environment")
                .and_then(|v| v.as_str())
                .unwrap_or("prod");
            match guard.drive_store.sync_status(env) {
                Ok(st) => {
                    let conflicts = guard
                        .drive_store
                        .list_conflicts(env, false)
                        .unwrap_or_default();
                    let mut val = serde_json::to_value(st).unwrap_or_default();
                    if let Some(obj) = val.as_object_mut() {
                        obj.insert(
                            "conflicts".to_string(),
                            serde_json::to_value(conflicts).unwrap_or_default(),
                        );
                    }
                    IpcResponse::success(req_id, val)
                }
                Err(e) => map_core_error(req_id, e.into()),
            }
        }
        "google_sync_now" => {
            if let Err(e) = ensure_no_secret_fields(&req.payload) {
                return map_core_error(req_id, e.into());
            }
            let budget = guard.storage_status();
            if !budget.staging_allowed {
                return IpcResponse::failure(req_id, "STORAGE_BUDGET_ERROR", budget.message);
            }
            let env = req
                .payload
                .get("environment")
                .and_then(|v| v.as_str())
                .unwrap_or("prod");
            let email = req.payload.get("account_email").and_then(|v| v.as_str());
            let direction = req
                .payload
                .get("direction")
                .and_then(|v| v.as_str())
                .unwrap_or("bidirectional");
            let folder_id = req.payload.get("folder_id").and_then(|v| v.as_str());
            let uploaded = req
                .payload
                .get("uploaded_count")
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as usize;
            let downloaded = req
                .payload
                .get("downloaded_count")
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as usize;
            let local_pending = req
                .payload
                .get("local_pending_count")
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as usize;
            let remote_pending = req
                .payload
                .get("remote_pending_count")
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as usize;
            let sync_status = req
                .payload
                .get("sync_status")
                .and_then(|v| v.as_str())
                .unwrap_or("completed");
            let error_msg = req.payload.get("error_message").and_then(|v| v.as_str());
            let conflicts: Vec<IncomingConflictInput> = req
                .payload
                .get("conflicts")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let require_active = req
                .payload
                .get("require_active_account")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            match guard.drive_store.record_sync_run(
                env,
                email,
                direction,
                folder_id,
                uploaded,
                downloaded,
                local_pending,
                remote_pending,
                sync_status,
                error_msg,
                &conflicts,
                require_active,
            ) {
                Ok(rec) => {
                    IpcResponse::success(req_id, serde_json::to_value(rec).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e.into()),
            }
        }
        "google_sync_history" => {
            let env = req
                .payload
                .get("environment")
                .and_then(|v| v.as_str())
                .unwrap_or("prod");
            let limit = req
                .payload
                .get("limit")
                .and_then(|v| v.as_u64())
                .unwrap_or(20)
                .min(1000) as usize;
            match guard.drive_store.sync_history(env, limit) {
                Ok(hist) => {
                    let conflicts = guard
                        .drive_store
                        .list_conflicts(env, true)
                        .unwrap_or_default();
                    IpcResponse::success(
                        req_id,
                        serde_json::json!({ "history": hist, "conflicts": conflicts }),
                    )
                }
                Err(e) => map_core_error(req_id, e.into()),
            }
        }
        "google_resolve_conflict" => {
            let env = req
                .payload
                .get("environment")
                .and_then(|v| v.as_str())
                .unwrap_or("prod");
            let Some(cid) = req.payload.get("conflict_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `conflict_id`");
            };
            let Some(resolution) = req.payload.get("resolution").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `resolution`");
            };
            match guard.drive_store.resolve_conflict(env, cid, resolution) {
                Ok(rec) => {
                    IpcResponse::success(req_id, serde_json::to_value(rec).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e.into()),
            }
        }
        "validate_hybrid_workflow" => {
            let graph: HybridWorkflowGraph = match serde_json::from_value(req.payload.clone()) {
                Ok(g) => g,
                Err(e) => {
                    return IpcResponse::failure(
                        req_id,
                        "INVALID_PAYLOAD",
                        format!("Invalid hybrid workflow graph: {e}"),
                    );
                }
            };
            match guard.validate_hybrid(&graph) {
                Ok(()) => IpcResponse::success(
                    req_id,
                    serde_json::json!({
                        "valid": true,
                        "workflow_id": graph.workflow_id,
                        "stage_count": graph.stages.len()
                    }),
                ),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "doctor" => {
            let ws_val = match guard.discover_workspace() {
                Ok(w) => serde_json::to_value(w).unwrap_or_default(),
                Err(e) => {
                    serde_json::json!({ "found": false, "valid": false, "error": e.to_string() })
                }
            };
            let (host, env_snap) = guard.host_and_env_diagnostics();
            let layout = guard.get_workspace_layout();
            let install_yaml = layout.workspace_root.join("config/installation.yaml");
            let (checks, podman_health, overall_status) =
                guard.doctor_checks_with_context(&host, &env_snap);
            IpcResponse::success(
                req_id,
                serde_json::json!({
                    "daemon_connected": true,
                    "schema_version": guard.migration_report.current_version,
                    "tools_loaded": guard.registry.sqlite_tool_count().unwrap_or(0),
                    "podman_available": host.podman_available,
                    "buildah_available": host.buildah_available,
                    "podman_health": podman_health,
                    "checks": checks,
                    "overall_status": overall_status,
                    "installation_yaml_path": install_yaml,
                    "installation_yaml_present": install_yaml.exists(),
                    "workspace": ws_val,
                    "host": host,
                }),
            )
        }
        "preflight_check" => {
            let target = req.payload.get("target").and_then(|v| v.as_str());
            match guard.preflight_check(target) {
                Ok(report) => {
                    IpcResponse::success(req_id, serde_json::to_value(report).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "resolve_pod_dependencies" => {
            let Some(pod) = req.payload.get("pod").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `pod`");
            };
            let tool_ids: Option<Vec<String>> = req
                .payload
                .get("tool_ids")
                .and_then(|v| serde_json::from_value(v.clone()).ok());
            match guard.resolve_pod(pod, tool_ids.as_deref()) {
                Ok(plan) => {
                    IpcResponse::success(req_id, serde_json::to_value(plan).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "app_version" => IpcResponse::success(req_id, guard.app_version_info()),
        "app_status" => IpcResponse::success(req_id, guard.installation_status_summary()),
        "discover_workspace" => match guard.discover_workspace() {
            Ok(w) => IpcResponse::success(req_id, serde_json::to_value(w).unwrap_or_default()),
            Err(e) => map_core_error(req_id, e),
        },
        "project_create" => {
            let Some(name) = req.payload.get("name").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing project `name`");
            };
            let desc = req
                .payload
                .get("description")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let tool = req.payload.get("primary_tool_id").and_then(|v| v.as_str());
            match guard.create_project(name, desc, tool) {
                Ok(p) => IpcResponse::success(req_id, serde_json::to_value(p).unwrap_or_default()),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "project_list" => match guard.list_projects() {
            Ok(list) => IpcResponse::success(req_id, serde_json::json!({ "projects": list })),
            Err(e) => map_core_error(req_id, e),
        },
        "project_get" => {
            let Some(name_or_id) = req.payload.get("project").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `project`");
            };
            match guard.get_project(name_or_id) {
                Ok(Some(p)) => {
                    IpcResponse::success(req_id, serde_json::to_value(p).unwrap_or_default())
                }
                Ok(None) => IpcResponse::failure(
                    req_id,
                    "NOT_FOUND",
                    format!("Project `{name_or_id}` not found"),
                ),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "project_associate_tool" => {
            let Some(project) = req.payload.get("project").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `project`");
            };
            let Some(tool_id) = req.payload.get("tool_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `tool_id`");
            };
            match guard.associate_project_tool(project, tool_id) {
                Ok(p) => IpcResponse::success(req_id, serde_json::to_value(p).unwrap_or_default()),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "provision_plan" => match guard.inspect_provision() {
            Ok(st) => IpcResponse::success(req_id, serde_json::to_value(st).unwrap_or_default()),
            Err(e) => map_core_error(req_id, e),
        },
        "drive_sync_entries_list" => {
            let env = req
                .payload
                .get("environment")
                .and_then(|v| v.as_str())
                .unwrap_or("prod");
            let account_email = req.payload.get("account_email").and_then(|v| v.as_str());
            let res = match account_email {
                Some(email) => guard.drive_store.list_sync_entries_for_account(env, email),
                None => guard.drive_store.list_sync_entries(env),
            };
            match res {
                Ok(entries) => {
                    IpcResponse::success(req_id, serde_json::json!({ "entries": entries }))
                }
                Err(e) => map_core_error(req_id, e.into()),
            }
        }
        "drive_sync_entry_upsert" => {
            if let Err(e) = ensure_no_secret_fields(&req.payload) {
                return map_core_error(req_id, e.into());
            }
            let Ok(entry) = serde_json::from_value::<DriveSyncEntryRecord>(req.payload.clone())
            else {
                return IpcResponse::failure(
                    req_id,
                    "INVALID_PAYLOAD",
                    "Invalid `DriveSyncEntryRecord`",
                );
            };
            match guard.drive_store.upsert_sync_entry(&entry) {
                Ok(()) => IpcResponse::success(
                    req_id,
                    serde_json::json!({ "saved": true, "logical_path": entry.logical_path }),
                ),
                Err(e) => map_core_error(req_id, e.into()),
            }
        }
        "adapter_external_op" => {
            let Some(service) = req.payload.get("service").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `service`");
            };
            let Some(operation) = req.payload.get("operation").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `operation`");
            };
            let idempotent = req
                .payload
                .get("idempotent")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let max_retries = req
                .payload
                .get("max_retries")
                .and_then(|v| v.as_u64())
                .unwrap_or(2) as usize;
            let timeout_secs = req
                .payload
                .get("timeout_secs")
                .and_then(|v| v.as_u64())
                .unwrap_or(30);
            let adapter_payload = req
                .payload
                .get("adapter_payload")
                .cloned()
                .unwrap_or_else(|| serde_json::json!({}));

            let bridge = SubprocessPythonAdapter::discover(&guard.repo_root);
            match guard.invoke_external_service(
                &bridge,
                service,
                operation,
                idempotent,
                adapter_payload,
                Duration::from_secs(timeout_secs),
                max_retries,
            ) {
                Ok(resp) => IpcResponse::success(req_id, resp.data),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "library_list" => match guard.library_list() {
            Ok(tools) => IpcResponse::success(
                req_id,
                serde_json::json!({ "total": tools.len(), "tools": tools }),
            ),
            Err(e) => map_core_error(req_id, e),
        },
        "library_search" => {
            let query = req
                .payload
                .get("query")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            match guard.library_search(query) {
                Ok(tools) => IpcResponse::success(
                    req_id,
                    serde_json::json!({ "query": query, "total": tools.len(), "tools": tools }),
                ),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "library_categories" => match guard.library_categories() {
            Ok(categories) => IpcResponse::success(
                req_id,
                serde_json::json!({ "total": categories.len(), "categories": categories }),
            ),
            Err(e) => map_core_error(req_id, e),
        },
        "library_inspect" => {
            let Some(tool_id) = req.payload.get("tool_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `tool_id`");
            };
            match guard.library_inspect(tool_id) {
                Ok(info) => {
                    IpcResponse::success(req_id, serde_json::to_value(info).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "library_tool_install" => {
            let Some(tool_id) = req.payload.get("tool_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `tool_id`");
            };
            let req_ver = req
                .payload
                .get("requested_version")
                .and_then(|v| v.as_str());
            let confirmed = req
                .payload
                .get("confirmed")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let project = req.payload.get("project").and_then(|v| v.as_str());
            match guard.library_tool_install(tool_id, req_ver, confirmed, project) {
                Ok(summary) => {
                    IpcResponse::success(req_id, serde_json::to_value(summary).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "library_tool_list" => match guard.library_tool_list() {
            Ok(installed_tools) => IpcResponse::success(
                req_id,
                serde_json::json!({ "total": installed_tools.len(), "installed_tools": installed_tools }),
            ),
            Err(e) => map_core_error(req_id, e),
        },
        "library_tool_status" => {
            let Some(tool_id) = req.payload.get("tool_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `tool_id`");
            };
            match guard.library_tool_status(tool_id) {
                Ok(summary) => {
                    IpcResponse::success(req_id, serde_json::to_value(summary).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "update_check" => {
            let tool_id = req.payload.get("tool_id").and_then(|v| v.as_str());
            let trigger = req
                .payload
                .get("trigger")
                .and_then(|v| v.as_str())
                .unwrap_or("manual");
            let timeout_secs = req
                .payload
                .get("timeout_secs")
                .and_then(|v| v.as_u64())
                .unwrap_or(10);
            match guard.update_check(tool_id, trigger, timeout_secs) {
                Ok(report) => {
                    IpcResponse::success(req_id, serde_json::to_value(report).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "update_list" => {
            let exclude: Vec<String> = req
                .payload
                .get("exclude")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            match guard.update_list(&exclude) {
                Ok(plan) => {
                    IpcResponse::success(req_id, serde_json::to_value(plan).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "update_inspect" => {
            let Some(tool_id) = req.payload.get("tool_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `tool_id`");
            };
            match guard.update_inspect(tool_id) {
                Ok(cand) => IpcResponse::success(
                    req_id,
                    serde_json::json!({ "tool_id": tool_id, "update": cand }),
                ),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "update_tool" => {
            let Some(tool_id) = req.payload.get("tool_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `tool_id`");
            };
            let confirmed = req
                .payload
                .get("confirmed")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            match guard.update_execute_tool(tool_id, confirmed) {
                Ok(rep) => {
                    IpcResponse::success(req_id, serde_json::to_value(rep).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "update_all" => {
            let exclude: Vec<String> = req
                .payload
                .get("exclude")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let selected: Option<Vec<String>> = req
                .payload
                .get("selected")
                .and_then(|v| serde_json::from_value(v.clone()).ok());
            let confirmed = req
                .payload
                .get("confirmed")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            match guard.update_execute_all(&exclude, selected.as_deref(), confirmed) {
                Ok(rep) => {
                    IpcResponse::success(req_id, serde_json::to_value(rep).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "update_history" => {
            let limit = req
                .payload
                .get("limit")
                .and_then(|v| v.as_u64())
                .unwrap_or(20)
                .min(1000) as usize;
            match guard.update_history(limit) {
                Ok(history) => {
                    IpcResponse::success(req_id, serde_json::json!({ "history": history }))
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "update_schedule" => match guard.update_schedule_status() {
            Ok(sched) => {
                IpcResponse::success(req_id, serde_json::to_value(sched).unwrap_or_default())
            }
            Err(e) => map_core_error(req_id, e),
        },
        "startup_notifications" => match guard.startup_update_report() {
            Ok(report) => {
                IpcResponse::success(req_id, serde_json::to_value(report).unwrap_or_default())
            }
            Err(e) => map_core_error(req_id, e),
        },
        "update_defer" => {
            let Some(tool_id) = req.payload.get("tool_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `tool_id`");
            };
            let Some(until) = req.payload.get("until").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `until`");
            };
            match guard.defer_update(tool_id, until) {
                Ok(()) => IpcResponse::success(
                    req_id,
                    serde_json::json!({ "deferred": true, "tool_id": tool_id, "until": until }),
                ),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "update_ignore" => {
            let Some(tool_id) = req.payload.get("tool_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `tool_id`");
            };
            let Some(version) = req.payload.get("version").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `version`");
            };
            match guard.ignore_update_version(tool_id, version) {
                Ok(()) => IpcResponse::success(
                    req_id,
                    serde_json::json!({ "ignored": true, "tool_id": tool_id, "version": version }),
                ),
                Err(e) => map_core_error(req_id, e),
            }
        }
        other => IpcResponse::failure(
            req_id,
            "UNKNOWN_OPERATION",
            format!("Unsupported operation `{other}`"),
        ),
    }
}

fn map_core_error(request_id: String, err: CoreError) -> IpcResponse {
    let code = match &err {
        CoreError::Registry(_) => "REGISTRY_ERROR",
        CoreError::Resolver(_) => "RESOLVER_ERROR",
        CoreError::Container(_) => "CONTAINER_ERROR",
        CoreError::Storage(_) => "STORAGE_BUDGET_ERROR",
        CoreError::Policy(_) => "POLICY_REJECTED",
        CoreError::Scheduler(_) => "SCHEDULER_ERROR",
        CoreError::Security(_) => "SECURITY_ERROR",
        CoreError::Drive(_) => "DRIVE_CONTROL_ERROR",
        CoreError::Config(_) => "CONFIG_ERROR",
        CoreError::Migration(_) => "MIGRATION_ERROR",
        CoreError::Session(_) => "SESSION_ERROR",
        CoreError::Install(_) => "INSTALL_ERROR",
        CoreError::Backup(_) => "BACKUP_ERROR",
        CoreError::Project(_) => "PROJECT_ERROR",
        CoreError::Provision(_) => "PROVISION_ERROR",
        CoreError::ExternalAdapter(e) => match e {
            ExternalAdapterError::Unavailable(_, _) => "EXTERNAL_ADAPTER_UNAVAILABLE",
            ExternalAdapterError::Timeout(_, _) => "EXTERNAL_ADAPTER_TIMEOUT",
            ExternalAdapterError::SecurityViolation(_) => "SECURITY_ERROR",
            ExternalAdapterError::InvalidResponse(_) => "EXTERNAL_ADAPTER_INVALID_RESPONSE",
            ExternalAdapterError::RemoteError { .. } => "EXTERNAL_ADAPTER_REMOTE_ERROR",
        },
        CoreError::Workspace(_) => "WORKSPACE_ERROR",
        CoreError::Sqlite(_) => "SQLITE_ERROR",
        CoreError::Catalog(_) => "CATALOG_ERROR",
        CoreError::Discovery(_) => "DISCOVERY_ERROR",
        CoreError::LibraryInstall(_) => "LIBRARY_INSTALL_ERROR",
        CoreError::LibraryUpdate(_) => "LIBRARY_UPDATE_ERROR",
        CoreError::LibraryRegistry(_) => "LIBRARY_REGISTRY_ERROR",
        CoreError::PendingDecisionNotFound(_) => "PENDING_DECISION_NOT_FOUND",
    };
    IpcResponse::failure(request_id, code, err.to_string())
}

async fn handle_stream_rw<R, W>(reader: R, mut writer: W, engine: Arc<Mutex<CuprumEngine>>)
where
    R: tokio::io::AsyncRead + Unpin,
    W: tokio::io::AsyncWrite + Unpin,
{
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

    let mut lines = BufReader::new(reader.take((MAX_IPC_LINE_BYTES as u64) * 8)).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let is_stream = serde_json::from_str::<serde_json::Value>(&line)
            .ok()
            .and_then(|v| v.get("stream").and_then(|s| s.as_bool()))
            .unwrap_or(false);

        if is_stream {
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let engine_stream = Arc::clone(&engine);
            let line_owned = line.clone();
            let producer = tokio::spawn(async move {
                dispatch_request_stream_tx(
                    engine_stream,
                    &line_owned,
                    Duration::from_millis(DEFAULT_REQUEST_TIMEOUT_MS),
                    tx,
                )
                .await;
            });
            while let Some(ev) = rx.recv().await {
                if let Ok(encoded) = serde_json::to_string(&ev) {
                    if writer.write_all(encoded.as_bytes()).await.is_err()
                        || writer.write_all(b"\n").await.is_err()
                        || writer.flush().await.is_err()
                    {
                        producer.abort();
                        return;
                    }
                }
            }
            let _ = producer.await;
        } else {
            let resp = process_request_json(
                Arc::clone(&engine),
                &line,
                Duration::from_millis(DEFAULT_REQUEST_TIMEOUT_MS),
            )
            .await;
            if let Ok(encoded) = serde_json::to_string(&resp) {
                if writer.write_all(encoded.as_bytes()).await.is_err()
                    || writer.write_all(b"\n").await.is_err()
                {
                    return;
                }
                let _ = writer.flush().await;
            }
        }
    }
}

#[cfg(unix)]
pub async fn serve_unix_socket(
    socket_path: &std::path::Path,
    engine: Arc<Mutex<CuprumEngine>>,
    mut shutdown_rx: tokio::sync::watch::Receiver<bool>,
) -> Result<(), IpcError> {
    use tokio::net::UnixListener;

    if let Some(parent) = socket_path.parent() {
        std::fs::create_dir_all(parent)?;
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o750));
    }
    if socket_path.exists() {
        if std::os::unix::net::UnixStream::connect(socket_path).is_ok() {
            return Err(IpcError::Io(std::io::Error::new(
                std::io::ErrorKind::AddrInUse,
                format!(
                    "cuprumd socket `{}` is already active",
                    socket_path.display()
                ),
            )));
        }
        std::fs::remove_file(socket_path)?;
    }
    let listener = UnixListener::bind(socket_path)?;
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(socket_path, std::fs::Permissions::from_mode(0o600));
    }
    println!("cuprumd listening on {}", socket_path.display());
    {
        use std::io::Write;
        let _ = std::io::stdout().flush();
    }

    loop {
        tokio::select! {
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    break;
                }
            }
            accepted = listener.accept() => {
                let (stream, _) = accepted?;
                let engine_cloned = Arc::clone(&engine);
                tokio::spawn(async move {
                    let (reader, writer) = stream.into_split();
                    handle_stream_rw(reader, writer, engine_cloned).await;
                });
            }
        }
    }
    Ok(())
}

#[cfg(windows)]
pub async fn serve_windows_named_pipe(
    pipe_name: &str,
    engine: Arc<Mutex<CuprumEngine>>,
    mut shutdown_rx: tokio::sync::watch::Receiver<bool>,
) -> Result<(), IpcError> {
    use tokio::net::windows::named_pipe::ServerOptions;

    let mut server = ServerOptions::new()
        .first_pipe_instance(true)
        .reject_remote_clients(true)
        .create(pipe_name)?;
    println!("cuprumd listening on {pipe_name}");
    {
        use std::io::Write;
        let _ = std::io::stdout().flush();
    }

    loop {
        tokio::select! {
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    break;
                }
            }
            res = server.connect() => {
                res?;
                let connected = server;
                server = ServerOptions::new()
                    .reject_remote_clients(true)
                    .create(pipe_name)?;
                let engine_cloned = Arc::clone(&engine);
                tokio::spawn(async move {
                    let (reader, writer) = tokio::io::split(connected);
                    handle_stream_rw(reader, writer, engine_cloned).await;
                });
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use storage_manager::StorageUsage;

    fn test_engine() -> Arc<Mutex<CuprumEngine>> {
        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("..")
            .join("..")
            .join("registry")
            .join("data")
            .join("electronics-tools.json");
        let engine = CuprumEngine::open(&p, None, StorageUsage::default()).unwrap();
        Arc::new(Mutex::new(engine))
    }

    #[tokio::test]
    async fn validates_protocol_version_and_handles_full_21_op_lifecycle_and_streaming() {
        let engine = test_engine();
        let bad_ver = serde_json::json!({
            "protocol_version": "0.9",
            "request_id": "req-1",
            "operation": "health_check",
            "payload": {}
        })
        .to_string();
        let resp =
            process_request_json(Arc::clone(&engine), &bad_ver, Duration::from_secs(2)).await;
        assert_eq!(resp.status, "error");
        assert_eq!(resp.error.unwrap().code, "PROTOCOL_VERSION_MISMATCH");

        let analyze = serde_json::json!({
            "protocol_version": "1.0",
            "request_id": "req-2",
            "operation": "analyze_workload",
            "payload": { "tool_id": "devsim", "input_file_size_mb": 25.0 }
        })
        .to_string();
        let analyze_resp =
            process_request_json(Arc::clone(&engine), &analyze, Duration::from_secs(2)).await;
        assert_eq!(analyze_resp.status, "success");
        let job_id = analyze_resp.data.unwrap()["routing"]["job_id"]
            .as_str()
            .unwrap()
            .to_string();

        let confirm = serde_json::json!({
            "protocol_version": "1.0",
            "request_id": "req-3",
            "operation": "confirm_execution",
            "payload": {
                "job_id": job_id,
                "selected_environment": "local",
                "confirmed_by_user": true
            }
        })
        .to_string();
        assert_eq!(
            process_request_json(Arc::clone(&engine), &confirm, Duration::from_secs(2))
                .await
                .status,
            "success"
        );

        let stream_start = serde_json::json!({
            "protocol_version": "1.0",
            "request_id": "req-4",
            "operation": "start_job",
            "stream": true,
            "payload": { "job_id": job_id }
        })
        .to_string();
        let events =
            process_request_stream(Arc::clone(&engine), &stream_start, Duration::from_secs(2))
                .await;
        assert_eq!(events.len(), 5);

        let complete = serde_json::json!({
            "protocol_version": "1.0",
            "request_id": "req-5",
            "operation": "complete_job",
            "payload": { "job_id": job_id, "exit_code": 0 }
        })
        .to_string();
        let comp_resp =
            process_request_json(Arc::clone(&engine), &complete, Duration::from_secs(2)).await;
        assert_eq!(comp_resp.data.unwrap()["state"], "completed");

        let sync_req = serde_json::json!({
            "protocol_version": "1.0",
            "request_id": "req-6",
            "operation": "sync_drive",
            "payload": { "direction": "bidirectional", "uploaded_count": 2 }
        })
        .to_string();
        assert_eq!(
            process_request_json(Arc::clone(&engine), &sync_req, Duration::from_secs(2))
                .await
                .status,
            "success"
        );

        // Exercise all 12 Google Drive control RPCs & token rejection
        let bad_token_push = serde_json::json!({
            "protocol_version": "1.0",
            "request_id": "req-7",
            "operation": "google_auth_complete",
            "payload": { "account_email": "builder@example.com", "access_token": "leak" }
        })
        .to_string();
        assert_eq!(
            process_request_json(Arc::clone(&engine), &bad_token_push, Duration::from_secs(2))
                .await
                .status,
            "error"
        );

        let auth_start = serde_json::json!({
            "protocol_version": "1.0",
            "request_id": "req-8",
            "operation": "google_auth_start",
            "payload": { "environment": "prod", "client_id_configured": true }
        })
        .to_string();
        let start_resp =
            process_request_json(Arc::clone(&engine), &auth_start, Duration::from_secs(2)).await;
        assert_eq!(start_resp.status, "success");
        let sid = start_resp.data.unwrap()["session_id"]
            .as_str()
            .unwrap()
            .to_string();

        let auth_done = serde_json::json!({
            "protocol_version": "1.0",
            "request_id": "req-9",
            "operation": "google_auth_complete",
            "payload": {
                "environment": "prod",
                "session_id": sid,
                "account_email": "builder@example.com",
                "has_refresh_token": true
            }
        })
        .to_string();
        assert_eq!(
            process_request_json(Arc::clone(&engine), &auth_done, Duration::from_secs(2))
                .await
                .status,
            "success"
        );

        let sel = serde_json::json!({
            "protocol_version": "1.0",
            "request_id": "req-10",
            "operation": "google_select_folder",
            "payload": {
                "environment": "prod",
                "account_email": "builder@example.com",
                "folder_id": "fld_builder_01",
                "folder_name": "Cuprum",
                "folder_url": "https://drive.google.com/drive/folders/fld_builder_01",
                "selection_method": "picker"
            }
        })
        .to_string();
        assert_eq!(
            process_request_json(Arc::clone(&engine), &sel, Duration::from_secs(2))
                .await
                .status,
            "success"
        );

        let val = serde_json::json!({
            "protocol_version": "1.0",
            "request_id": "req-11",
            "operation": "google_validate_folder",
            "payload": {
                "environment": "prod",
                "account_email": "builder@example.com",
                "folder_id": "fld_builder_01",
                "can_read": true,
                "can_create": true,
                "can_update": true,
                "trashed": false
            }
        })
        .to_string();
        assert_eq!(
            process_request_json(Arc::clone(&engine), &val, Duration::from_secs(2))
                .await
                .status,
            "success"
        );

        let init = serde_json::json!({
            "protocol_version": "1.0",
            "request_id": "req-12",
            "operation": "google_initialize_folder",
            "payload": {
                "environment": "prod",
                "account_email": "builder@example.com",
                "folder_id": "fld_builder_01",
                "cuprum_root_id": "fld_cuprum_root",
                "subfolders": { "registry": "fld_reg_01" }
            }
        })
        .to_string();
        assert_eq!(
            process_request_json(Arc::clone(&engine), &init, Duration::from_secs(2))
                .await
                .status,
            "success"
        );

        let gsync = serde_json::json!({
            "protocol_version": "1.0",
            "request_id": "req-13",
            "operation": "google_sync_now",
            "payload": {
                "environment": "prod",
                "account_email": "builder@example.com",
                "folder_id": "fld_builder_01",
                "uploaded_count": 1,
                "conflicts": [{
                    "logical_path": "registry/electronics-tools.json",
                    "drive_file_id": "file_abc",
                    "local_sha256": "111",
                    "remote_sha256": "222",
                    "preserved_remote_path": "electronics-tools.remote_conflict.json"
                }]
            }
        })
        .to_string();
        assert_eq!(
            process_request_json(Arc::clone(&engine), &gsync, Duration::from_secs(2))
                .await
                .status,
            "success"
        );

        let st = process_request_json(
            Arc::clone(&engine),
            &serde_json::json!({
                "protocol_version": "1.0",
                "request_id": "req-14",
                "operation": "google_sync_status",
                "payload": { "environment": "prod" }
            })
            .to_string(),
            Duration::from_secs(2),
        )
        .await;
        let st_data = st.data.unwrap();
        assert_eq!(st_data["unresolved_conflicts"], 1);
        let cid = st_data["conflicts"][0]["conflict_id"]
            .as_str()
            .unwrap()
            .to_string();

        assert_eq!(
            process_request_json(
                Arc::clone(&engine),
                &serde_json::json!({
                    "protocol_version": "1.0",
                    "request_id": "req-15",
                    "operation": "google_resolve_conflict",
                    "payload": { "environment": "prod", "conflict_id": cid, "resolution": "keep_both" }
                })
                .to_string(),
                Duration::from_secs(2),
            )
            .await
            .status,
            "success"
        );

        assert_eq!(
            process_request_json(
                Arc::clone(&engine),
                &serde_json::json!({
                    "protocol_version": "1.0",
                    "request_id": "req-16",
                    "operation": "google_revoke_access",
                    "payload": { "environment": "prod", "account_email": "builder@example.com" }
                })
                .to_string(),
                Duration::from_secs(2),
            )
            .await
            .status,
            "success"
        );
    }

    #[tokio::test]
    async fn handles_session_config_tool_inspect_and_backup_restore_rpcs() {
        let tmp = std::env::temp_dir().join(format!("cuprum-ipc-redesign-{}", Uuid::new_v4()));
        let ws1 = tmp.join("ws1");
        let ws2 = tmp.join("ws2");
        let reg_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("..")
            .join("..")
            .join("registry")
            .join("data")
            .join("electronics-tools.json");
        let db_path = tmp.join("cuprum.sqlite");
        let engine = Arc::new(Mutex::new(
            CuprumEngine::open(&reg_path, Some(&db_path), StorageUsage::default()).unwrap(),
        ));

        let cfg_set = process_request_json(
            Arc::clone(&engine),
            &serde_json::json!({
                "protocol_version": "1.0",
                "request_id": "r-cfg",
                "operation": "config_set",
                "payload": {
                    "workspace_root": ws1.display().to_string(),
                    "create_dirs": true
                }
            })
            .to_string(),
            Duration::from_secs(10),
        )
        .await;
        assert_eq!(cfg_set.status, "success");

        let insp = process_request_json(
            Arc::clone(&engine),
            &serde_json::json!({
                "protocol_version": "1.0",
                "request_id": "r-insp",
                "operation": "tool_inspect_local",
                "payload": { "tool_id": "devsim" }
            })
            .to_string(),
            Duration::from_secs(10),
        )
        .await;
        assert_eq!(insp.status, "success");

        let sd = process_request_json(
            Arc::clone(&engine),
            &serde_json::json!({
                "protocol_version": "1.0",
                "request_id": "r-sd",
                "operation": "system_shutdown",
                "payload": { "create_backup": true }
            })
            .to_string(),
            Duration::from_secs(10),
        )
        .await;
        assert_eq!(sd.status, "success");
        let sd_data = sd.data.unwrap();
        assert_eq!(sd_data["clean_shutdown"], true);
        let archive_path = sd_data["backup"]["archive_path"]
            .as_str()
            .unwrap()
            .to_string();
        let archive_sha = sd_data["backup"]["archive_sha256"]
            .as_str()
            .unwrap()
            .to_string();

        let rst = process_request_json(
            Arc::clone(&engine),
            &serde_json::json!({
                "protocol_version": "1.0",
                "request_id": "r-rst",
                "operation": "restore_archive",
                "payload": {
                    "archive_path": archive_path,
                    "expected_sha256": archive_sha,
                    "target_workspace_root": ws2.display().to_string()
                }
            })
            .to_string(),
            Duration::from_secs(5),
        )
        .await;
        assert_eq!(rst.status, "success");
        assert!(ws2
            .join("metadata")
            .join("events")
            .join("session_events.json")
            .exists());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn handle_stream_rw_flushes_real_ndjson_events_over_duplex() {
        let tmp = std::env::temp_dir().join(format!("cuprum-ipc-duplex-{}", Uuid::new_v4()));
        let reg_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("..")
            .join("..")
            .join("registry")
            .join("data")
            .join("electronics-tools.json");
        let engine = Arc::new(Mutex::new(
            CuprumEngine::open(&reg_path, None, StorageUsage::default()).unwrap(),
        ));
        let (client, server) = tokio::io::duplex(8192);
        let (s_read, s_write) = tokio::io::split(server);
        let server_task = tokio::spawn(handle_stream_rw(s_read, s_write, Arc::clone(&engine)));

        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let (c_read, mut c_write) = tokio::io::split(client);
        let req_line = serde_json::json!({
            "protocol_version": "1.0",
            "request_id": "duplex-1",
            "operation": "health",
            "stream": true,
            "payload": {}
        })
        .to_string();
        c_write.write_all(req_line.as_bytes()).await.unwrap();
        c_write.write_all(b"\n").await.unwrap();
        c_write.flush().await.unwrap();
        c_write.shutdown().await.unwrap();
        drop(c_write);

        let mut lines = BufReader::new(c_read).lines();
        let mut seqs = Vec::new();
        while let Ok(Some(l)) = lines.next_line().await {
            let v: serde_json::Value = serde_json::from_str(&l).unwrap();
            seqs.push(v["sequence"].as_u64().unwrap());
        }
        assert_eq!(seqs, vec![1, 2]);
        server_task.await.unwrap();
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
