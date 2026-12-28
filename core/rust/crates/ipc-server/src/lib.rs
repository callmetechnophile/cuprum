//! Versioned JSON IPC server with complete 21-operation RPC surface and
//! multi-event NDJSON progress streaming over Linux Unix Domain Sockets (`/run/cuprum/cuprum.sock`).

#[cfg(not(target_os = "linux"))]
compile_error!(
    "Cuprum builds exclusively for Linux systems (including Linux/WSL2 hosted on Windows)."
);

use colab_manager::ColabCapabilities;
use container_manager::ContainerManager;
use cuprum_core::{
    admin_config::{
        redact_admin_config_for_display, AdminAppearance, AdminConfigError, AdminDrivePermissions,
        MAX_LOGO_UPLOAD_BYTES,
    },
    declared_tool_capabilities, ensure_no_secret_fields, format_human_config, ActionRiskLevel,
    AuthFlowKind, ConnectAccountInput, CoreError, CuprumEngine, DriveSyncAuditRecord,
    DriveSyncEntryRecord, EvaluateMutationInput, ExternalAdapterError, GitHubPublishRequest,
    GrantApprovalInput, GraphEntityKind, GraphExportBundle, IncomingConflictInput,
    IntegrationProvider, LocalSystemConfigReport, MutationMode, ProviderKind,
    SetAgentPreferenceInput, SshCredentialMode, SshUserMappingInput, SubprocessPythonAdapter,
    WorkspaceLayoutConfig,
};
use execution_policy::{ExecutionConfirmation, ExecutionEnvironment};
use jiff::Timestamp;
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
pub const DEFAULT_REQUEST_TIMEOUT_MS: u64 = 15_000;
pub const MAX_IPC_LINE_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_ACTIVE_IPC_CONNECTIONS: usize = 64;
pub const IPC_READ_TIMEOUT_MS: u64 = 15_000;

fn is_dir_writable_by_current_user(path: &std::path::Path) -> bool {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let Ok(cstr) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `cstr` is NUL-terminated and valid for the duration of the call.
    unsafe { libc::access(cstr.as_ptr(), libc::W_OK | libc::X_OK) == 0 }
}

/// Resolve the IPC Unix domain socket path consistently for both `cuprumd` and `cuprum`.
///
/// Priority:
/// 1. `CUPRUM_SOCKET_PATH` if non-empty.
/// 2. `/run/cuprum/cuprum.sock` if already present or `/run/cuprum` / `/run` is writable.
/// 3. User-scoped runtime directory (`XDG_RUNTIME_DIR` -> `XDG_STATE_HOME` -> `$HOME/.local/state`).
pub fn resolve_default_socket_path() -> std::path::PathBuf {
    if let Ok(explicit) = std::env::var("CUPRUM_SOCKET_PATH") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            return std::path::PathBuf::from(trimmed);
        }
    }

    let system_sock = std::path::Path::new(DEFAULT_SOCKET_PATH);
    let system_dir = std::path::Path::new("/run/cuprum");
    let run_dir = std::path::Path::new("/run");
    if system_sock.exists()
        || (system_dir.exists() && is_dir_writable_by_current_user(system_dir))
        || (!system_dir.exists() && is_dir_writable_by_current_user(run_dir))
    {
        return system_sock.to_path_buf();
    }

    if let Ok(runtime_dir) = std::env::var("XDG_RUNTIME_DIR") {
        let trimmed = runtime_dir.trim();
        if !trimmed.is_empty() {
            return std::path::PathBuf::from(trimmed)
                .join("cuprum")
                .join("cuprum.sock");
        }
    }
    if let Ok(state_home) = std::env::var("XDG_STATE_HOME") {
        let trimmed = state_home.trim();
        if !trimmed.is_empty() {
            return std::path::PathBuf::from(trimmed)
                .join("cuprum")
                .join("cuprum.sock");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let trimmed = home.trim();
        if !trimmed.is_empty() {
            return std::path::PathBuf::from(trimmed)
                .join(".local")
                .join("state")
                .join("cuprum")
                .join("cuprum.sock");
        }
    }
    std::env::temp_dir().join("cuprum").join("cuprum.sock")
}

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
        #[serde(skip_serializing_if = "Option::is_none")]
        percentage: Option<u8>,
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
        let scrubbed = security_manager::redact_secrets(&message.into());
        Self {
            protocol_version: PROTOCOL_VERSION.to_string(),
            request_id: request_id.into(),
            status: "error".to_string(),
            data: None,
            error: Some(IpcErrorBody {
                code: code.into(),
                message: scrubbed,
            }),
        }
    }
}

fn effective_operation_timeout(req: &IpcRequest, base: Duration) -> Duration {
    let requested = req.payload.get("timeout_secs").and_then(|v| v.as_u64());
    match req.operation.as_str() {
        "update_all" => requested
            .map(|s| Duration::from_secs(s.clamp(5, 3600)))
            .unwrap_or(Duration::from_secs(1800))
            .max(base),
        "container_build"
        | "tool_install"
        | "tool_update"
        | "tool_uninstall"
        | "tool_rollback"
        | "library_tool_install"
        | "library_tool_uninstall"
        | "library_tool_rollback"
        | "update_tool"
        | "update_check"
        | "start_job"
        | "submit_job"
        | "retry_job" => requested
            .map(|s| Duration::from_secs(s.clamp(5, 1800)))
            .unwrap_or(Duration::from_secs(600))
            .max(base),
        "backup_create"
        | "restore_archive"
        | "adapter_external_op"
        | "google_sync_now"
        | "registration_sync_drive"
        | "schema_sync"
        | "auth_logout"
        | "auth_revoke" => requested
            .map(|s| Duration::from_secs(s.clamp(5, 300)))
            .unwrap_or(Duration::from_secs(120))
            .max(base),
        "app_status"
        | "app_version"
        | "update"
        | "app_update_overview"
        | "update_list"
        | "update_schedule"
        | "schema_status"
        | "startup_notifications"
        | "library_list"
        | "library_inspect"
        | "inspect_job"
        | "job_logs"
        | "queue_status"
        | "observability_summary"
        | "doctor"
        | "architecture"
        | "architecture_report"
        | "environment.architecture_report"
        | "linux_platform"
        | "environment.linux_platform"
        | "host_platform"
        | "environment.host_platform"
        | "provision_plan"
        | "provision_install_prerequisites"
        | "preflight_check"
        | "resolve_pod_dependencies"
        | "inspect_environment"
        | "discover_environment"
        | "analyze_workload" => base.max(Duration::from_secs(60)),
        _ => requested
            .map(|s| Duration::from_secs(s.clamp(1, 60)))
            .unwrap_or(Duration::from_secs(60))
            .max(base),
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

    // Liveness probes must not queue behind a long-running engine mutation. If the engine
    // lock is immediately available we return full health metadata (schema_version,
    // architecture, tools_loaded, session_id); if the engine is busy we return a fast
    // non-blocking liveness response without waiting on the mutex.
    if matches!(req.operation.as_str(), "health" | "health_check") {
        if let Ok(mut guard) = engine.try_lock() {
            return dispatch_operation_sync(&mut guard, req);
        }
        return IpcResponse::success(
            req_id,
            serde_json::json!({
                "status": "ok",
                "protocol_version": PROTOCOL_VERSION,
                "responsive": true,
                "engine_state": "not_sampled",
            }),
        );
    }

    if matches!(req.operation.as_str(), "list_jobs" | "jobs_list") {
        if let Ok(mut guard) = engine.try_lock() {
            return dispatch_operation_sync(&mut guard, req);
        }
        if let Some(jobs_db_path) = std::env::var_os("CUPRUM_SQLITE_PATH")
            .filter(|v| !v.is_empty())
            .map(std::path::PathBuf::from)
            .map(|p| {
                if p.file_name().and_then(|n| n.to_str()) == Some("cuprum_jobs.sqlite") {
                    p
                } else {
                    p.with_file_name("cuprum_jobs.sqlite")
                }
            })
            .filter(|p| p.exists())
        {
            let jobs = tokio::task::spawn_blocking(move || {
                scheduler_engine::SchedulerEngine::list_jobs_from_sqlite(&jobs_db_path)
            })
            .await
            .ok()
            .and_then(|r| r.ok())
            .unwrap_or_default();
            return IpcResponse::success(
                req_id,
                serde_json::json!({
                    "total": jobs.len(),
                    "jobs": jobs,
                    "source": "sqlite_readonly",
                    "engine_state": "not_sampled",
                }),
            );
        }
    }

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
                percentage: None,
                message: format!("Preparing {op}"),
            },
            StreamEvent::Progress {
                protocol_version: PROTOCOL_VERSION.to_string(),
                request_id: req_id.clone(),
                sequence: 3,
                stage: "running".to_string(),
                percentage: None,
                message: format!("Executing {op}"),
            },
            StreamEvent::Progress {
                protocol_version: PROTOCOL_VERSION.to_string(),
                request_id: req_id.clone(),
                sequence: 4,
                stage: "finalizing".to_string(),
                percentage: None,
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

struct StreamJobCleanupGuard {
    job_id: Uuid,
    container_name: String,
    pid_handle: Arc<std::sync::Mutex<HashMap<Uuid, u32>>>,
    engine: Arc<Mutex<CuprumEngine>>,
    armed: bool,
}

impl Drop for StreamJobCleanupGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let pid = self
            .pid_handle
            .lock()
            .ok()
            .and_then(|mut g| g.remove(&self.job_id));
        if let Some(p) = pid {
            let _ = ContainerManager::terminate_pid(p);
        }
        let cname = self.container_name.clone();
        let job_id = self.job_id;
        let engine = Arc::clone(&self.engine);
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn(async move {
                let _ = tokio::task::spawn_blocking(move || {
                    if ContainerManager::probe_podman_version().is_some() {
                        let _ = container_manager::execute_command_with_timeout(
                            "podman",
                            &["rm".to_string(), "-f".to_string(), cname],
                            None,
                            &[],
                            Duration::from_secs(5),
                        );
                    }
                })
                .await;
                let mut guard = engine.lock().await;
                let _ = guard.cancel_job(job_id);
            });
        } else {
            std::thread::spawn(move || {
                if ContainerManager::probe_podman_version().is_some() {
                    let _ = container_manager::execute_command_with_timeout(
                        "podman",
                        &["rm".to_string(), "-f".to_string(), cname],
                        None,
                        &[],
                        Duration::from_secs(5),
                    );
                }
            });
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
    let (project_host_dir, tool, plan, environment, pid_handle, cancelled_handle) = {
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
                let cancelled = guard.cancelled_jobs_handle();
                (ws_proj, tool, plan, env, pids, cancelled)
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

    let mut cleanup_guard = StreamJobCleanupGuard {
        job_id: params.job_id,
        container_name: format!("cuprum-{}", params.job_id),
        pid_handle: Arc::clone(&pid_handle),
        engine: Arc::clone(&engine),
        armed: true,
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
        stage: "running".to_string(),
        percentage: None,
        message: format!("Started rootless Podman execution for `{}`", tool.tool_id),
    });

    let (line_tx, mut line_rx) = tokio::sync::mpsc::unbounded_channel::<(bool, String)>();
    let plan_clone = plan.clone();
    let pid_map = std::sync::Arc::clone(&pid_handle);
    let cancelled_map = std::sync::Arc::clone(&cancelled_handle);
    let job_id = params.job_id;
    let exec_timeout = params.timeout;
    let mut exec_handle = tokio::task::spawn_blocking(move || {
        ContainerManager::new().execute_podman_plan_with_cancel_hooks(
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
            move || {
                cancelled_map
                    .lock()
                    .ok()
                    .is_some_and(|s| s.contains(&job_id))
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
            percentage: None,
            message: security_manager::redact_secrets(&line),
        });
        seq += 1;
    }

    let exec_res = (&mut exec_handle).await;
    let mut guard = engine.lock().await;
    match exec_res {
        Ok(Ok(outcome)) => {
            cleanup_guard.armed = false;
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
                stage: "finalizing".to_string(),
                percentage: None,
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
        Ok(Err(container_manager::ContainerError::Cancelled)) => {
            cleanup_guard.armed = false;
            if let Ok(mut m) = pid_handle.lock() {
                m.remove(&params.job_id);
            }
            let _ = guard.cancel_job(params.job_id);
            let _ = tx.send(StreamEvent::Complete {
                protocol_version: PROTOCOL_VERSION.to_string(),
                request_id: req_id,
                sequence: seq,
                status: "cancelled".to_string(),
                data: serde_json::json!({
                    "job_id": params.job_id.to_string(),
                    "state": "cancelled",
                    "execution_mode": "container",
                }),
            });
        }
        Ok(Err(e)) => {
            cleanup_guard.armed = false;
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
            cleanup_guard.armed = false;
            if let Ok(mut m) = pid_handle.lock() {
                m.remove(&params.job_id);
            }
            guard.cleanup_local_container(params.job_id);
            let _ = guard.complete_job(params.job_id, -1);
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
    if req.operation == "cancel_job" {
        let job_id = match parse_uuid_field(&req.payload, "job_id") {
            Ok(id) => id,
            Err(msg) => return IpcResponse::failure(req_id, "INVALID_PAYLOAD", msg),
        };
        let (job, pid_opt, cname_opt) = {
            let mut guard = engine.lock().await;
            match guard.cancel_job_nonblocking_prepare(job_id) {
                Ok(res) => res,
                Err(e) => return map_core_error(req_id, e),
            }
        };
        let _ = tokio::task::spawn_blocking(move || {
            if let Some(pid) = pid_opt {
                let _ = ContainerManager::terminate_pid(pid);
            }
            if let Some(cname) = cname_opt {
                if ContainerManager::probe_podman_version().is_some() {
                    let _ = container_manager::execute_command_with_timeout(
                        "podman",
                        &["rm".to_string(), "-f".to_string(), cname],
                        None,
                        &[],
                        Duration::from_secs(5),
                    );
                }
            }
        })
        .await;
        return IpcResponse::success(req_id, serde_json::to_value(job).unwrap_or_default());
    }
    // Handle real containerized local execution without holding `engine` lock during child wait
    if req.operation == "start_job" {
        let params = match parse_podman_job_params(&req.payload) {
            Ok(Some(p)) => Some(p),
            Ok(None) => None,
            Err(msg) => return IpcResponse::failure(req_id, "INVALID_PAYLOAD", msg),
        };
        if let Some(params) = params {
            let (project_host_dir, tool, plan, environment, pid_handle, cancelled_handle) = {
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
                        let cancelled = guard.cancelled_jobs_handle();
                        (ws_proj, tool, plan, env, pids, cancelled)
                    }
                    Err(e) => return map_core_error(req_id, e),
                }
            };
            let mut cleanup_guard = StreamJobCleanupGuard {
                job_id: params.job_id,
                container_name: format!("cuprum-{}", params.job_id),
                pid_handle: Arc::clone(&pid_handle),
                engine: Arc::clone(&engine),
                armed: true,
            };
            let plan_clone = plan.clone();
            let pid_map = std::sync::Arc::clone(&pid_handle);
            let cancelled_map = std::sync::Arc::clone(&cancelled_handle);
            let job_id = params.job_id;
            let timeout = params.timeout;
            let exec_res = tokio::task::spawn_blocking(move || {
                ContainerManager::new().execute_podman_plan_with_cancel_hooks(
                    &plan_clone,
                    None,
                    timeout,
                    |pid| {
                        if let Ok(mut m) = pid_map.lock() {
                            m.insert(job_id, pid);
                        }
                    },
                    |_, _| {},
                    move || {
                        cancelled_map
                            .lock()
                            .ok()
                            .is_some_and(|s| s.contains(&job_id))
                    },
                )
            })
            .await;

            cleanup_guard.armed = false;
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
                Ok(Err(container_manager::ContainerError::Cancelled)) => {
                    if let Ok(mut m) = pid_handle.lock() {
                        m.remove(&params.job_id);
                    }
                    let _ = guard.cancel_job(params.job_id);
                    IpcResponse::success(
                        req_id,
                        serde_json::json!({
                            "job_id": params.job_id.to_string(),
                            "state": "cancelled",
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
                    guard.cleanup_local_container(params.job_id);
                    let _ = guard.complete_job(params.job_id, -1);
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
        "health" | "health_check" => {
            let arch = guard.architecture_report(false);
            IpcResponse::success(
                req_id,
                serde_json::json!({
                    "status": "ok",
                    "protocol_version": PROTOCOL_VERSION,
                    "responsive": true,
                    "engine_state": "sampled",
                    "tools_loaded": guard.registry.sqlite_tool_count().unwrap_or(0),
                    "session_id": guard.active_session.session_id,
                    "schema_version": guard.migration_report.current_version,
                    "architecture": arch,
                }),
            )
        }
        "architecture" | "architecture_report" | "environment.architecture_report" => {
            let allow_emulation = req
                .payload
                .get("allow_emulation")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let arch = guard.architecture_report(allow_emulation);
            IpcResponse::success(req_id, serde_json::to_value(arch).unwrap_or_default())
        }
        "linux_platform" | "environment.linux_platform" => {
            let plat = guard.linux_platform_report();
            IpcResponse::success(req_id, serde_json::to_value(plat).unwrap_or_default())
        }
        "host_platform" | "environment.host_platform" => {
            let hp = guard.host_platform();
            IpcResponse::success(req_id, serde_json::to_value(hp).unwrap_or_default())
        }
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
            let edition = req.payload.get("edition").and_then(|v| v.as_str());
            let requested_version = req
                .payload
                .get("requested_version")
                .and_then(|v| v.as_str());
            let has_license = req
                .payload
                .get("has_license")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let execute_build = req
                .payload
                .get("execute_build")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let has_library_opts = edition.is_some()
                || requested_version.is_some()
                || req.payload.get("has_license").is_some()
                || req.payload.get("confirmed").is_some();
            if has_library_opts {
                let confirmed = req
                    .payload
                    .get("confirmed")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(execute_build);
                match guard.library_tool_install_with_options(
                    tool_id,
                    requested_version,
                    confirmed,
                    project_assoc,
                    edition,
                    has_license,
                ) {
                    Ok(summary) => IpcResponse::success(
                        req_id,
                        serde_json::to_value(summary).unwrap_or_default(),
                    ),
                    Err(e) => map_core_error(req_id, e),
                }
            } else {
                match guard.ensure_tool_installed(tool_id, project_assoc, execute_build) {
                    Ok(outcome) => IpcResponse::success(
                        req_id,
                        serde_json::to_value(outcome).unwrap_or_default(),
                    ),
                    Err(e) => map_core_error(req_id, e),
                }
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
            match guard.get_installed_tool_row(tool_id) {
                Ok(lib_inst) => {
                    let installed_ver = lib_inst.as_ref().and_then(|r| r.installed_version.clone());
                    let is_installed = lib_inst
                        .as_ref()
                        .is_some_and(|r| r.install_state == "installed" && !r.reconcile_needed);
                    IpcResponse::success(
                        req_id,
                        serde_json::json!({
                            "tool_id": tool_id,
                            "installed": is_installed,
                            "installed_version": installed_ver,
                            "install_state": lib_inst
                                .as_ref()
                                .map(|r| r.install_state.as_str())
                                .unwrap_or("not_installed"),
                            "reconcile_needed": lib_inst.as_ref().is_some_and(|r| r.reconcile_needed),
                            "container_image": lib_inst.as_ref().map(|r| r.container_image.as_str()),
                            "image_digest": lib_inst.as_ref().and_then(|r| r.image_digest.as_deref()),
                            "image_id": lib_inst.as_ref().and_then(|r| r.image_id.as_deref()),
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
            let refresh = req
                .payload
                .get("refresh")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let status = if refresh {
                guard.refresh_storage_usage()
            } else {
                guard.storage_status()
            };
            IpcResponse::success(req_id, serde_json::to_value(status).unwrap_or_default())
        }
        "storage_cleanup_preview" => {
            let buckets: Vec<String> = req
                .payload
                .get("buckets")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            match guard.cleanup_storage_preview(&buckets) {
                Ok(prev) => {
                    IpcResponse::success(req_id, serde_json::to_value(prev).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "storage_cleanup" => {
            let buckets: Vec<String> = req
                .payload
                .get("buckets")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let confirmed = req
                .payload
                .get("confirmed")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            match guard.cleanup_storage_execute(&buckets, confirmed) {
                Ok(out) => {
                    IpcResponse::success(req_id, serde_json::to_value(out).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "diagnostics_bundle" => {
            let out_path = req
                .payload
                .get("output_path")
                .and_then(|v| v.as_str())
                .map(std::path::PathBuf::from);
            match guard.generate_diagnostic_bundle(out_path.as_deref()) {
                Ok(bundle) => IpcResponse::success(req_id, bundle),
                Err(e) => map_core_error(req_id, e),
            }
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
        "list_jobs" | "jobs_list" => {
            let jobs = guard.list_jobs();
            IpcResponse::success(
                req_id,
                serde_json::json!({
                    "total": jobs.len(),
                    "jobs": jobs,
                    "source": "engine",
                    "engine_state": "sampled",
                }),
            )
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
        "submit_job" => {
            let Some(tool_id) = req.payload.get("tool_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `tool_id`");
            };
            let env = match req
                .payload
                .get("environment")
                .and_then(|v| v.as_str())
                .unwrap_or("local")
            {
                "colab_cpu" => execution_policy::ExecutionEnvironment::ColabCpu,
                "colab_gpu" => execution_policy::ExecutionEnvironment::ColabGpu,
                "colab_tpu" => execution_policy::ExecutionEnvironment::ColabTpu,
                "hybrid" => execution_policy::ExecutionEnvironment::Hybrid,
                _ => execution_policy::ExecutionEnvironment::Local,
            };
            let depends_on: Vec<Uuid> = req
                .payload
                .get("depends_on")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().and_then(|s| Uuid::parse_str(s).ok()))
                        .collect()
                })
                .unwrap_or_default();
            let command: Vec<String> = req
                .payload
                .get("command")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let required_devices: Vec<String> = req
                .payload
                .get("required_devices")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let sub = cuprum_core::JobSubmission {
                tool_id: tool_id.to_string(),
                os_user_id: security_manager::current_os_user_id(),
                environment: env,
                priority: req
                    .payload
                    .get("priority")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0)
                    .clamp(i32::MIN as i64, i32::MAX as i64) as i32,
                depends_on,
                project_path: req
                    .payload
                    .get("project_path")
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string),
                command,
                resource_request: cuprum_core::JobResourceRequest {
                    cpu_cores: req.payload.get("cpu_cores").and_then(|v| v.as_f64()),
                    memory_mb: req.payload.get("memory_mb").and_then(|v| v.as_u64()),
                    gpu_required: req
                        .payload
                        .get("gpu_required")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
                    required_devices,
                    allow_hardware_access: req
                        .payload
                        .get("allow_hardware_access")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
                    timeout_secs: req.payload.get("timeout_secs").and_then(|v| v.as_u64()),
                },
                max_retries: req
                    .payload
                    .get("max_retries")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0) as u32,
                idempotent: req
                    .payload
                    .get("idempotent")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
            };
            match guard.submit_queued_job(sub) {
                Ok(job) => {
                    IpcResponse::success(req_id, serde_json::to_value(job).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "retry_job" => {
            let job_id = match parse_uuid_field(&req.payload, "job_id") {
                Ok(id) => id,
                Err(msg) => return IpcResponse::failure(req_id, "INVALID_PAYLOAD", msg),
            };
            let confirmed_non_idempotent = req
                .payload
                .get("confirmed_non_idempotent")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            match guard.retry_queued_job(job_id, confirmed_non_idempotent, false) {
                Ok(job) => {
                    IpcResponse::success(req_id, serde_json::to_value(job).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "inspect_job" => {
            let job_id = match parse_uuid_field(&req.payload, "job_id") {
                Ok(id) => id,
                Err(msg) => return IpcResponse::failure(req_id, "INVALID_PAYLOAD", msg),
            };
            match guard.inspect_job_details(job_id) {
                Ok(val) => IpcResponse::success(req_id, val),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "job_logs" => {
            let job_id = match parse_uuid_field(&req.payload, "job_id") {
                Ok(id) => id,
                Err(msg) => return IpcResponse::failure(req_id, "INVALID_PAYLOAD", msg),
            };
            let limit = req
                .payload
                .get("limit")
                .and_then(|v| v.as_u64())
                .unwrap_or(200) as usize;
            match guard.get_job_logs_and_traces(job_id, limit) {
                Ok(val) => IpcResponse::success(req_id, val),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "queue_status" => {
            let summary = guard.queue_status();
            let capacity = guard.host_resource_capacity();
            IpcResponse::success(
                req_id,
                serde_json::json!({
                    "queue": summary,
                    "capacity": capacity,
                }),
            )
        }
        "observability_summary" => match guard.observability_summary() {
            Ok(sum) => IpcResponse::success(req_id, serde_json::to_value(sum).unwrap_or_default()),
            Err(e) => map_core_error(req_id, e),
        },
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
            match guard.record_provenance(job_id, prov) {
                Ok(()) => IpcResponse::success(
                    req_id,
                    serde_json::json!({"recorded": true, "job_id": job_id.to_string()}),
                ),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "collect_results" => {
            let job_id = match parse_uuid_field(&req.payload, "job_id") {
                Ok(id) => id,
                Err(msg) => return IpcResponse::failure(req_id, "INVALID_PAYLOAD", msg),
            };
            let _ = guard.scheduler.transition(
                job_id,
                JobState::Finalizing,
                90,
                "Finalizing artifacts",
            );
            if let Some(prov) = guard.get_provenance(job_id) {
                IpcResponse::success(req_id, serde_json::to_value(prov).unwrap_or_default())
            } else {
                match guard.get_persistent_provenance(&job_id.to_string()) {
                    Ok(Some(prov)) => {
                        IpcResponse::success(req_id, serde_json::to_value(prov).unwrap_or_default())
                    }
                    Ok(None) => IpcResponse::success(
                        req_id,
                        serde_json::json!({"job_id": job_id.to_string(), "artifacts": []}),
                    ),
                    Err(e) => map_core_error(req_id, e),
                }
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
            let allow_test_override = std::env::var("CUPRUM_ALLOW_TEST_COLAB_OVERRIDE")
                .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                .unwrap_or(false);
            if !allow_test_override && (caps.authenticated || caps.session_active) {
                return IpcResponse::failure(
                    req_id,
                    "POLICY_REJECTED",
                    "Direct Colab authentication/capability spoofing over IPC is prohibited; authenticate via `adapter_external_op` (`google_colab.authenticate` / `google_colab.list_sessions`).",
                );
            }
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
                os_user_id: guard.drive_store.os_user_id().to_string(),
                provider_sub: None,
                account_email,
                uploaded_count,
                downloaded_count,
                conflict_count,
                sync_status: "completed".to_string(),
                error_message: None,
                recorded_at: Timestamp::now().to_string(),
            };
            match guard.record_drive_sync(audit.clone()) {
                Ok(()) => {
                    IpcResponse::success(req_id, serde_json::to_value(audit).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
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
            let provider_sub = req
                .payload
                .get("provider_sub")
                .or_else(|| req.payload.get("account_sub"))
                .and_then(|v| v.as_str());
            let email_verified = req
                .payload
                .get("email_verified")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            match guard.drive_store.auth_complete_with_identity(
                env,
                session_id,
                email,
                provider_sub,
                email_verified,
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
        "auth_status" => {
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
        "auth_accounts" => {
            let env = req
                .payload
                .get("environment")
                .and_then(|v| v.as_str())
                .unwrap_or("prod");
            match guard.drive_store.list_accounts(env) {
                Ok(list) => IpcResponse::success(
                    req_id,
                    serde_json::json!({
                        "environment": env,
                        "os_user_id": guard.drive_store.os_user_id(),
                        "accounts": list
                    }),
                ),
                Err(e) => map_core_error(req_id, e.into()),
            }
        }
        "auth_switch" => {
            let env = req
                .payload
                .get("environment")
                .and_then(|v| v.as_str())
                .unwrap_or("prod");
            let Some(account) = req
                .payload
                .get("account")
                .or_else(|| req.payload.get("account_sub"))
                .or_else(|| req.payload.get("account_email"))
                .and_then(|v| v.as_str())
            else {
                return IpcResponse::failure(
                    req_id,
                    "INVALID_PAYLOAD",
                    "Missing `account` email or provider subject ID",
                );
            };
            match guard.drive_store.switch_account(env, account) {
                Ok(acct) => {
                    IpcResponse::success(req_id, serde_json::to_value(acct).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e.into()),
            }
        }
        "auth_logout" | "auth_revoke" => {
            let env = req
                .payload
                .get("environment")
                .and_then(|v| v.as_str())
                .unwrap_or("prod");
            let requested = req
                .payload
                .get("account")
                .or_else(|| req.payload.get("account_sub"))
                .or_else(|| req.payload.get("account_email"))
                .and_then(|v| v.as_str())
                .map(ToString::to_string);
            let resolved_ident = guard
                .drive_store
                .resolve_account_identity(env, requested.as_deref())
                .ok()
                .flatten();
            let is_revoke = req.operation.as_str() == "auth_revoke";
            let revoke_remote = is_revoke
                || req
                    .payload
                    .get("revoke_tokens")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
            let mut token_revoked_remote = false;
            if revoke_remote {
                if let Some((ref target_email, ref target_sub)) = resolved_ident {
                    let bridge = SubprocessPythonAdapter::discover(&guard.repo_root);
                    let mut revoke_payload =
                        serde_json::json!({ "environment": env, "account_email": target_email });
                    if let Some(sub) = target_sub {
                        if let Some(obj) = revoke_payload.as_object_mut() {
                            obj.insert(
                                "account_sub".to_string(),
                                serde_json::Value::String(sub.clone()),
                            );
                        }
                    }
                    match guard.invoke_external_service(
                        &bridge,
                        "google_oauth",
                        "revoke",
                        false,
                        revoke_payload,
                        Duration::from_secs(30),
                        1,
                    ) {
                        Ok(r) => {
                            token_revoked_remote = r
                                .data
                                .get("revoked")
                                .and_then(|v| v.as_bool())
                                .unwrap_or(false);
                        }
                        Err(e) => return map_core_error(req_id, e),
                    }
                }
            }
            let target_arg = resolved_ident
                .as_ref()
                .map(|(e, _)| e.as_str())
                .or(requested.as_deref());
            let res = if is_revoke {
                guard.drive_store.revoke_access(env, target_arg)
            } else {
                guard.drive_store.disconnect(env, target_arg)
            };
            match res {
                Ok(acct) => {
                    let mut val = serde_json::to_value(acct).unwrap_or_default();
                    if let Some(obj) = val.as_object_mut() {
                        obj.insert(
                            "tokens_revoked".to_string(),
                            serde_json::Value::Bool(token_revoked_remote),
                        );
                    }
                    IpcResponse::success(req_id, val)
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
            if req
                .payload
                .get("revoke_tokens")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
            {
                let ident = guard
                    .drive_store
                    .resolve_account_identity(env, email)
                    .ok()
                    .flatten();
                let mut revoke_payload = serde_json::json!({ "environment": env });
                if let Some(obj) = revoke_payload.as_object_mut() {
                    if let Some((ref e, ref s)) = ident {
                        obj.insert(
                            "account_email".to_string(),
                            serde_json::Value::String(e.clone()),
                        );
                        if let Some(sub) = s {
                            obj.insert(
                                "account_sub".to_string(),
                                serde_json::Value::String(sub.clone()),
                            );
                        }
                    } else if let Some(e) = email {
                        obj.insert(
                            "account_email".to_string(),
                            serde_json::Value::String(e.to_string()),
                        );
                    }
                }
                let bridge = SubprocessPythonAdapter::discover(&guard.repo_root);
                if let Err(e) = guard.invoke_external_service(
                    &bridge,
                    "google_oauth",
                    "revoke",
                    false,
                    revoke_payload,
                    Duration::from_secs(30),
                    1,
                ) {
                    return map_core_error(req_id, e);
                }
            }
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
            if req
                .payload
                .get("revoke_tokens")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
            {
                let ident = guard
                    .drive_store
                    .resolve_account_identity(env, email)
                    .ok()
                    .flatten();
                let mut revoke_payload = serde_json::json!({ "environment": env });
                if let Some(obj) = revoke_payload.as_object_mut() {
                    if let Some((ref e, ref s)) = ident {
                        obj.insert(
                            "account_email".to_string(),
                            serde_json::Value::String(e.clone()),
                        );
                        if let Some(sub) = s {
                            obj.insert(
                                "account_sub".to_string(),
                                serde_json::Value::String(sub.clone()),
                            );
                        }
                    } else if let Some(e) = email {
                        obj.insert(
                            "account_email".to_string(),
                            serde_json::Value::String(e.to_string()),
                        );
                    }
                }
                let bridge = SubprocessPythonAdapter::discover(&guard.repo_root);
                if let Err(e) = guard.invoke_external_service(
                    &bridge,
                    "google_oauth",
                    "revoke",
                    false,
                    revoke_payload,
                    Duration::from_secs(30),
                    1,
                ) {
                    return map_core_error(req_id, e);
                }
            }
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
                    "architecture": host.architecture_report.clone(),
                    "linux_platform": host.linux_platform.clone(),
                    "queue_status": guard.queue_status(),
                    "observability": guard.observability_summary().ok(),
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
            let idem = req.payload.get("idempotency_key").and_then(|v| v.as_str());
            let actor = cuprum_core::current_rust_os_user_id();
            match guard.create_project_for_actor(&actor, name, desc, tool, idem) {
                Ok(p) => IpcResponse::success(req_id, serde_json::to_value(p).unwrap_or_default()),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "project_open" => {
            let Some(name_or_id) = req.payload.get("project").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `project`");
            };
            let actor = cuprum_core::current_rust_os_user_id();
            match guard.open_project_for_actor(&actor, name_or_id) {
                Ok(p) => IpcResponse::success(req_id, serde_json::to_value(p).unwrap_or_default()),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "project_active" => {
            let actor = cuprum_core::current_rust_os_user_id();
            match guard.active_project_for_actor(&actor) {
                Ok(Some(p)) => IpcResponse::success(
                    req_id,
                    serde_json::json!({ "scope": "project", "active_project": p }),
                ),
                Ok(None) => IpcResponse::success(
                    req_id,
                    serde_json::json!({ "scope": "global", "active_project": null }),
                ),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "project_list" => {
            let actor = cuprum_core::current_rust_os_user_id();
            match guard.list_projects_for_actor(&actor) {
                Ok(list) => IpcResponse::success(req_id, serde_json::json!({ "projects": list })),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "project_get" => {
            let Some(name_or_id) = req.payload.get("project").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `project`");
            };
            let actor = cuprum_core::current_rust_os_user_id();
            match guard.get_project_for_actor(&actor, name_or_id) {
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
        "project_delete" => {
            let Some(name_or_id) = req.payload.get("project").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `project`");
            };
            let confirmed = req
                .payload
                .get("confirmed")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let actor = cuprum_core::current_rust_os_user_id();
            match guard.delete_project_staged(&actor, name_or_id, confirmed) {
                Ok(out) => {
                    IpcResponse::success(req_id, serde_json::to_value(out).unwrap_or_default())
                }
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
        "mutation_mode_status" => {
            let project = req.payload.get("project").and_then(|v| v.as_str());
            match guard.mutation_status(project) {
                Ok(st) => {
                    IpcResponse::success(req_id, serde_json::to_value(st).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "mutation_mode_activate" => {
            let Some(project) = req.payload.get("project").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `project`");
            };
            let approve = req
                .payload
                .get("approve")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let reason = req
                .payload
                .get("reason")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            match guard.activate_mutation_mode(approve, project, reason) {
                Ok(st) => {
                    IpcResponse::success(req_id, serde_json::to_value(st).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "mutation_mode_deactivate" => {
            let project = req.payload.get("project").and_then(|v| v.as_str());
            let reason = req
                .payload
                .get("reason")
                .and_then(|v| v.as_str())
                .unwrap_or("cli_deactivate_to_normal");
            match guard.set_mutation_mode_safeguard(project, MutationMode::Normal, reason) {
                Ok(st) => {
                    IpcResponse::success(req_id, serde_json::to_value(st).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "mutation_mode_restrict" => {
            let project = req.payload.get("project").and_then(|v| v.as_str());
            let reason = req
                .payload
                .get("reason")
                .and_then(|v| v.as_str())
                .unwrap_or("emergency_restrict");
            match guard.set_mutation_mode_safeguard(project, MutationMode::Restricted, reason) {
                Ok(st) => {
                    IpcResponse::success(req_id, serde_json::to_value(st).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "mutation_grant_set" => {
            let Some(project) = req.payload.get("project").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `project`");
            };
            let Some(principal) = req.payload.get("principal").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `principal`");
            };
            let Some(capability) = req.payload.get("capability").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `capability`");
            };
            let Some(risk_raw) = req.payload.get("max_risk").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `max_risk`");
            };
            let max_risk = match ActionRiskLevel::parse(risk_raw) {
                Ok(r) => r,
                Err(e) => {
                    return IpcResponse::failure(req_id, "INVALID_PAYLOAD", e.to_string());
                }
            };
            let quota = req
                .payload
                .get("quota")
                .and_then(|v| v.as_u64())
                .unwrap_or(100);
            let expires_at = req.payload.get("expires_at").and_then(|v| v.as_str());
            match guard.grant_mutation_capability(
                project, principal, capability, max_risk, quota, expires_at,
            ) {
                Ok(rec) => {
                    IpcResponse::success(req_id, serde_json::to_value(rec).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "mutation_grant_revoke" => {
            let Some(grant_id) = req.payload.get("grant_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `grant_id`");
            };
            let reason = req
                .payload
                .get("reason")
                .and_then(|v| v.as_str())
                .unwrap_or("revoked_via_ipc");
            match guard.revoke_mutation_grant(grant_id, reason) {
                Ok(()) => IpcResponse::success(
                    req_id,
                    serde_json::json!({ "revoked": true, "grant_id": grant_id }),
                ),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "mutation_grant_list" => {
            let Some(project_id) = req.payload.get("project_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `project_id`");
            };
            let principal = req.payload.get("principal").and_then(|v| v.as_str());
            match guard.list_mutation_grants(principal, project_id) {
                Ok(grants) => {
                    IpcResponse::success(req_id, serde_json::to_value(grants).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "mutation_approval_grant" => {
            let Some(approval_id) = req.payload.get("approval_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `approval_id`");
            };
            let Some(project_id) = req.payload.get("project_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `project_id`");
            };
            let Some(capability) = req.payload.get("capability").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `capability`");
            };
            let Some(target_resource) = req.payload.get("target_resource").and_then(|v| v.as_str())
            else {
                return IpcResponse::failure(
                    req_id,
                    "INVALID_PAYLOAD",
                    "Missing `target_resource`",
                );
            };
            let risk_raw = req
                .payload
                .get("risk_level")
                .and_then(|v| v.as_str())
                .unwrap_or("high_impact");
            let risk_level = match ActionRiskLevel::parse(risk_raw) {
                Ok(r) => r,
                Err(e) => {
                    return IpcResponse::failure(req_id, "INVALID_PAYLOAD", e.to_string());
                }
            };
            let principal_id = req.payload.get("principal_id").and_then(|v| v.as_str());
            let strong_auth_verified = req
                .payload
                .get("strong_auth_verified")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let default_exp = (Timestamp::now() + std::time::Duration::from_secs(900)).to_string();
            let expires_at = req
                .payload
                .get("expires_at")
                .and_then(|v| v.as_str())
                .unwrap_or(&default_exp);
            let actor = cuprum_core::current_rust_os_user_id();
            match guard.grant_mutation_approval(&GrantApprovalInput {
                approval_id,
                principal_id: principal_id.unwrap_or(&actor),
                project_id,
                capability,
                target_resource,
                risk_level,
                approved_by: &actor,
                strong_auth_verified,
                expires_at,
            }) {
                Ok(()) => IpcResponse::success(
                    req_id,
                    serde_json::json!({ "approved": true, "approval_id": approval_id }),
                ),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "mutation_evaluate_action" => {
            let project = req.payload.get("project").and_then(|v| v.as_str());
            let Some(action) = req.payload.get("action").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `action`");
            };
            let Some(capability) = req.payload.get("capability").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `capability`");
            };
            let Some(risk_raw) = req.payload.get("risk_level").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `risk_level`");
            };
            let risk_level = match ActionRiskLevel::parse(risk_raw) {
                Ok(r) => r,
                Err(e) => {
                    return IpcResponse::failure(req_id, "INVALID_PAYLOAD", e.to_string());
                }
            };
            let auth_verified = req
                .payload
                .get("auth_verified")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let target = req
                .payload
                .get("target")
                .and_then(|v| v.as_str())
                .unwrap_or("unspecified");
            let approval_id = req.payload.get("approval_id").and_then(|v| v.as_str());
            let idempotency_key = req.payload.get("idempotency_key").and_then(|v| v.as_str());
            let detail_for_audit = req
                .payload
                .get("detail_for_audit")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let actor = cuprum_core::current_rust_os_user_id();
            match guard.evaluate_mutation(&EvaluateMutationInput {
                actor: &actor,
                auth_verified,
                project_name_or_id: project,
                action,
                capability,
                risk_level,
                target,
                approval_id,
                idempotency_key,
                detail_for_audit,
            }) {
                Ok(outcome) => {
                    IpcResponse::success(req_id, serde_json::to_value(outcome).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "mutation_audit_list" => {
            let project_id = req.payload.get("project_id").and_then(|v| v.as_str());
            let limit = req
                .payload
                .get("limit")
                .and_then(|v| v.as_u64())
                .map(|n| n as usize)
                .unwrap_or(50);
            match guard.list_mutation_audit_events(project_id, limit) {
                Ok(ev) => {
                    IpcResponse::success(req_id, serde_json::to_value(ev).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "mutation_declared_capabilities" => IpcResponse::success(
            req_id,
            serde_json::to_value(declared_tool_capabilities()).unwrap_or_default(),
        ),
        "context_status" => {
            let project = req.payload.get("project").and_then(|v| v.as_str());
            match guard.context_status(project) {
                Ok(st) => {
                    IpcResponse::success(req_id, serde_json::to_value(st).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "context_reconcile" => {
            let project = req.payload.get("project").and_then(|v| v.as_str());
            match guard.context_reconcile(project) {
                Ok(rep) => {
                    IpcResponse::success(req_id, serde_json::to_value(rep).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "context_query" => {
            let project = req.payload.get("project").and_then(|v| v.as_str());
            let entity_kind = match req.payload.get("entity_kind").and_then(|v| v.as_str()) {
                Some(raw) if !raw.trim().is_empty() => match GraphEntityKind::parse(raw) {
                    Ok(k) => Some(k),
                    Err(e) => {
                        return IpcResponse::failure(req_id, "INVALID_PAYLOAD", e.to_string())
                    }
                },
                _ => None,
            };
            let label_contains = req.payload.get("label_contains").and_then(|v| v.as_str());
            let include_stale = req
                .payload
                .get("include_stale")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let limit = req
                .payload
                .get("limit")
                .and_then(|v| v.as_u64())
                .map(|n| n as usize)
                .unwrap_or(100);
            match guard.context_query(project, entity_kind, label_contains, include_stale, limit) {
                Ok(nodes) => IpcResponse::success(req_id, serde_json::json!({ "nodes": nodes })),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "context_traverse" => {
            let project = req.payload.get("project").and_then(|v| v.as_str());
            let Some(start_node_id) = req.payload.get("start_node_id").and_then(|v| v.as_str())
            else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `start_node_id`");
            };
            let max_depth = req
                .payload
                .get("max_depth")
                .and_then(|v| v.as_u64())
                .map(|n| n as usize)
                .unwrap_or(3);
            let rel_type = req.payload.get("rel_type").and_then(|v| v.as_str());
            match guard.context_traverse(project, start_node_id, max_depth, rel_type) {
                Ok(res) => {
                    IpcResponse::success(req_id, serde_json::to_value(res).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "context_tombstone" => {
            let Some(project) = req.payload.get("project").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `project`");
            };
            let Some(node_id) = req.payload.get("node_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `node_id`");
            };
            match guard.context_tombstone(project, node_id) {
                Ok(()) => IpcResponse::success(
                    req_id,
                    serde_json::json!({ "tombstoned": true, "node_id": node_id }),
                ),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "context_purge" => {
            let Some(project) = req.payload.get("project").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `project`");
            };
            match guard.context_purge(project) {
                Ok(purged) => IpcResponse::success(req_id, serde_json::json!({ "purged": purged })),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "context_export" => {
            let project = req.payload.get("project").and_then(|v| v.as_str());
            match guard.context_export(project) {
                Ok(bundle) => {
                    IpcResponse::success(req_id, serde_json::to_value(bundle).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "context_import" => {
            let project = req.payload.get("project").and_then(|v| v.as_str());
            let Some(bundle_val) = req.payload.get("bundle") else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `bundle`");
            };
            let bundle: GraphExportBundle = match serde_json::from_value(bundle_val.clone()) {
                Ok(b) => b,
                Err(e) => {
                    return IpcResponse::failure(req_id, "INVALID_PAYLOAD", e.to_string());
                }
            };
            match guard.context_import(project, &bundle) {
                Ok(count) => {
                    IpcResponse::success(req_id, serde_json::json!({ "imported_records": count }))
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "agent_credential_add" => {
            let Some(prov_raw) = req.payload.get("provider").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `provider`");
            };
            let prov = match ProviderKind::parse(prov_raw) {
                Ok(p) => p,
                Err(e) => return IpcResponse::failure(req_id, "INVALID_PAYLOAD", e.to_string()),
            };
            let Some(api_key) = req.payload.get("api_key").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `api_key`");
            };
            let label = req
                .payload
                .get("label")
                .and_then(|v| v.as_str())
                .unwrap_or("default");
            let expires_at = req.payload.get("expires_at").and_then(|v| v.as_str());
            match guard.agent_credential_add(prov, label, api_key, expires_at) {
                Ok(meta) => {
                    IpcResponse::success(req_id, serde_json::to_value(meta).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "agent_credential_list" => {
            let provider = match req.payload.get("provider").and_then(|v| v.as_str()) {
                Some(raw) if !raw.trim().is_empty() => match ProviderKind::parse(raw) {
                    Ok(p) => Some(p),
                    Err(e) => {
                        return IpcResponse::failure(req_id, "INVALID_PAYLOAD", e.to_string());
                    }
                },
                _ => None,
            };
            match guard.agent_credential_list(provider) {
                Ok(list) => {
                    IpcResponse::success(req_id, serde_json::json!({ "credentials": list }))
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "agent_credential_validate" => {
            let Some(credential_id) = req.payload.get("credential_id").and_then(|v| v.as_str())
            else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `credential_id`");
            };
            match guard.agent_credential_validate(credential_id) {
                Ok(meta) => {
                    IpcResponse::success(req_id, serde_json::to_value(meta).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "agent_credential_rotate" => {
            let Some(credential_id) = req.payload.get("credential_id").and_then(|v| v.as_str())
            else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `credential_id`");
            };
            let Some(api_key) = req.payload.get("api_key").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `api_key`");
            };
            let expires_at = req.payload.get("expires_at").and_then(|v| v.as_str());
            match guard.agent_credential_rotate(credential_id, api_key, expires_at) {
                Ok(meta) => {
                    IpcResponse::success(req_id, serde_json::to_value(meta).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "agent_credential_revoke" => {
            let Some(credential_id) = req.payload.get("credential_id").and_then(|v| v.as_str())
            else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `credential_id`");
            };
            match guard.agent_credential_revoke(credential_id) {
                Ok(()) => IpcResponse::success(
                    req_id,
                    serde_json::json!({ "revoked": true, "credential_id": credential_id }),
                ),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "agent_preference_set" => {
            let project = req.payload.get("project").and_then(|v| v.as_str());
            let Some(prov_raw) = req.payload.get("provider").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `provider`");
            };
            let prov = match ProviderKind::parse(prov_raw) {
                Ok(p) => p,
                Err(e) => return IpcResponse::failure(req_id, "INVALID_PAYLOAD", e.to_string()),
            };
            let Some(model_id) = req.payload.get("model_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `model_id`");
            };
            let credential_id = req.payload.get("credential_id").and_then(|v| v.as_str());
            let allowed_providers = req
                .payload
                .get("allowed_providers")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(ToString::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let allowed_models = req
                .payload
                .get("allowed_models")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(ToString::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let max_output_tokens = req
                .payload
                .get("max_output_tokens")
                .and_then(|v| v.as_u64())
                .map(|n| n as u32)
                .unwrap_or(2048);
            let actor = cuprum_core::current_rust_os_user_id();
            match guard.agent_preference_set(&SetAgentPreferenceInput {
                actor: &actor,
                project_name_or_id: project,
                provider: prov,
                model_id,
                credential_id,
                allowed_providers,
                allowed_models,
                max_output_tokens,
            }) {
                Ok(pref) => {
                    IpcResponse::success(req_id, serde_json::to_value(pref).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "agent_preference_get" => {
            let project = req.payload.get("project").and_then(|v| v.as_str());
            match guard.agent_preference_get(project) {
                Ok(pref) => {
                    IpcResponse::success(req_id, serde_json::to_value(pref).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "agent_session_create" => {
            let project = req.payload.get("project").and_then(|v| v.as_str());
            let Some(prov_raw) = req.payload.get("provider").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `provider`");
            };
            let prov = match ProviderKind::parse(prov_raw) {
                Ok(p) => p,
                Err(e) => return IpcResponse::failure(req_id, "INVALID_PAYLOAD", e.to_string()),
            };
            let Some(model_id) = req.payload.get("model_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `model_id`");
            };
            let Some(credential_id) = req.payload.get("credential_id").and_then(|v| v.as_str())
            else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `credential_id`");
            };
            match guard.agent_session_create(project, prov, model_id, credential_id) {
                Ok(sess) => {
                    IpcResponse::success(req_id, serde_json::to_value(sess).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "agent_session_invoke" => {
            let Some(session_id) = req.payload.get("session_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `session_id`");
            };
            let Some(prompt) = req.payload.get("prompt").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `prompt`");
            };
            let base_url = req.payload.get("base_url").and_then(|v| v.as_str());
            let max_context_nodes = req
                .payload
                .get("max_context_nodes")
                .and_then(|v| v.as_u64())
                .map(|n| n as usize)
                .unwrap_or(16);
            let timeout_ms = req
                .payload
                .get("timeout_ms")
                .and_then(|v| v.as_u64())
                .unwrap_or(15_000);
            let auth_verified = req
                .payload
                .get("auth_verified")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            match guard.agent_session_invoke(
                session_id,
                prompt,
                base_url,
                max_context_nodes,
                timeout_ms,
                auth_verified,
            ) {
                Ok(res) => {
                    IpcResponse::success(req_id, serde_json::to_value(res).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "agent_session_cancel" => {
            let Some(session_id) = req.payload.get("session_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `session_id`");
            };
            match guard.agent_session_cancel(session_id) {
                Ok(()) => IpcResponse::success(
                    req_id,
                    serde_json::json!({ "cancelled": true, "session_id": session_id }),
                ),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "agent_session_logs" => {
            let project = req.payload.get("project").and_then(|v| v.as_str());
            let limit = req
                .payload
                .get("limit")
                .and_then(|v| v.as_u64())
                .map(|n| n as usize)
                .unwrap_or(50);
            match guard.agent_session_logs(project, limit) {
                Ok(logs) => IpcResponse::success(req_id, serde_json::json!({ "events": logs })),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "device_list" => {
            let project = req.payload.get("project").and_then(|v| v.as_str());
            match guard.device_list(project) {
                Ok(devs) => IpcResponse::success(req_id, serde_json::json!({ "devices": devs })),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "device_config_inspect" => {
            let human = req
                .payload
                .get("human")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            match guard.device_config_inspect() {
                Ok(rep) => {
                    if human {
                        IpcResponse::success(
                            req_id,
                            serde_json::json!({
                                "human_summary": format_human_config(&rep),
                                "report": rep,
                            }),
                        )
                    } else {
                        IpcResponse::success(req_id, serde_json::to_value(rep).unwrap_or_default())
                    }
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "device_register_remote" => {
            let project = req.payload.get("project").and_then(|v| v.as_str());
            let expires_at = req.payload.get("expires_at").and_then(|v| v.as_str());
            let Some(inv_val) = req.payload.get("inventory") else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `inventory`");
            };
            let inv: LocalSystemConfigReport = match serde_json::from_value(inv_val.clone()) {
                Ok(i) => i,
                Err(e) => {
                    return IpcResponse::failure(req_id, "INVALID_PAYLOAD", e.to_string());
                }
            };
            match guard.device_register_remote(project, inv, expires_at) {
                Ok(rec) => {
                    IpcResponse::success(req_id, serde_json::to_value(rec).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "device_prune_stale" => match guard.device_prune_stale() {
            Ok(pruned) => IpcResponse::success(req_id, serde_json::json!({ "pruned": pruned })),
            Err(e) => map_core_error(req_id, e),
        },
        "device_sync_graph" => {
            let Some(project) = req.payload.get("project").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `project`");
            };
            match guard.device_sync_graph(project) {
                Ok(synced) => IpcResponse::success(req_id, serde_json::json!({ "synced": synced })),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "connected_acc_list" => {
            let provider = match req.payload.get("provider").and_then(|v| v.as_str()) {
                Some(raw) if !raw.trim().is_empty() => match IntegrationProvider::parse(raw) {
                    Ok(p) => Some(p),
                    Err(e) => return map_core_error(req_id, CoreError::AccountIntegration(e)),
                },
                _ => None,
            };
            match guard.connected_acc_list(provider) {
                Ok(accs) => IpcResponse::success(req_id, serde_json::json!({ "accounts": accs })),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "connected_acc_add" => {
            let Some(prov_raw) = req.payload.get("provider").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `provider`");
            };
            let provider = match IntegrationProvider::parse(prov_raw) {
                Ok(p) => p,
                Err(e) => return map_core_error(req_id, CoreError::AccountIntegration(e)),
            };
            let Some(label) = req.payload.get("account_label").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `account_label`");
            };
            let Some(credential) = req.payload.get("credential").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `credential`");
            };
            let external_subject = req
                .payload
                .get("external_subject")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let auth_flow = match req.payload.get("auth_flow").and_then(|v| v.as_str()) {
                Some(raw) if !raw.trim().is_empty() => match AuthFlowKind::parse(raw) {
                    Ok(f) => f,
                    Err(e) => {
                        return IpcResponse::failure(req_id, "INVALID_PAYLOAD", e.to_string())
                    }
                },
                _ => provider.preferred_auth_flow(),
            };
            let scopes: Vec<String> = req
                .payload
                .get("scopes")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(ToString::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let expires_at = req.payload.get("expires_at").and_then(|v| v.as_str());
            let make_default = req
                .payload
                .get("make_default")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let actor = cuprum_core::current_rust_os_user_id();
            match guard.connected_acc_add(&ConnectAccountInput {
                actor: &actor,
                provider,
                account_label: label,
                external_subject,
                auth_flow,
                scopes,
                raw_credential: credential,
                expires_at,
                make_default,
            }) {
                Ok(rec) => {
                    IpcResponse::success(req_id, serde_json::to_value(rec).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "connected_acc_validate" => {
            let Some(account_id) = req.payload.get("account_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `account_id`");
            };
            let scopes_owned: Vec<String> = req
                .payload
                .get("required_scopes")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(ToString::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let scope_refs: Vec<&str> = scopes_owned.iter().map(String::as_str).collect();
            match guard.connected_acc_validate(account_id, &scope_refs) {
                Ok(rec) => {
                    IpcResponse::success(req_id, serde_json::to_value(rec).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "connected_acc_reauth" => {
            let Some(account_id) = req.payload.get("account_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `account_id`");
            };
            let Some(credential) = req.payload.get("credential").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `credential`");
            };
            let new_scopes = req
                .payload
                .get("scopes")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(ToString::to_string))
                        .collect()
                });
            let new_expires = req.payload.get("expires_at").and_then(|v| v.as_str());
            match guard.connected_acc_reauth(account_id, credential, new_scopes, new_expires) {
                Ok(rec) => {
                    IpcResponse::success(req_id, serde_json::to_value(rec).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "connected_acc_select_default" => {
            let Some(account_id) = req.payload.get("account_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `account_id`");
            };
            match guard.connected_acc_select_default(account_id) {
                Ok(rec) => {
                    IpcResponse::success(req_id, serde_json::to_value(rec).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "connected_acc_disconnect" => {
            let Some(account_id) = req.payload.get("account_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `account_id`");
            };
            match guard.connected_acc_disconnect(account_id) {
                Ok(()) => IpcResponse::success(
                    req_id,
                    serde_json::json!({ "disconnected": true, "account_id": account_id }),
                ),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "connected_acc_github_publish" => {
            let Some(project) = req.payload.get("project").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `project`");
            };
            let Some(owner) = req.payload.get("owner").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `owner`");
            };
            let Some(repo) = req.payload.get("repo").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `repo`");
            };
            let visibility = req
                .payload
                .get("visibility")
                .and_then(|v| v.as_str())
                .unwrap_or("private");
            let branch = req
                .payload
                .get("branch")
                .and_then(|v| v.as_str())
                .unwrap_or("main");
            let account_id = req.payload.get("account_id").and_then(|v| v.as_str());
            let approval_id = req.payload.get("approval_id").and_then(|v| v.as_str());
            let idempotency_key = req.payload.get("idempotency_key").and_then(|v| v.as_str());
            let confirmed = req
                .payload
                .get("confirmed")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let auth_verified = req
                .payload
                .get("auth_verified")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let actor = cuprum_core::current_rust_os_user_id();
            match guard.connected_acc_github_publish(&GitHubPublishRequest {
                actor: &actor,
                auth_verified,
                project_name_or_id: project,
                account_id,
                owner,
                repo,
                visibility,
                branch,
                approval_id,
                idempotency_key,
                confirmed,
            }) {
                Ok(out) => {
                    IpcResponse::success(req_id, serde_json::to_value(out).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "connected_acc_sync_graph" => {
            let Some(project) = req.payload.get("project").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `project`");
            };
            match guard.connected_acc_sync_graph(project) {
                Ok(synced) => IpcResponse::success(req_id, serde_json::json!({ "synced": synced })),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "ssh_identity_register" => {
            let Some(username) = req.payload.get("username").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `username`");
            };
            let auth_source = req
                .payload
                .get("auth_source")
                .and_then(|v| v.as_str())
                .unwrap_or("local_os_actor");
            let expires_at = req.payload.get("expires_at").and_then(|v| v.as_str());
            match guard.ssh_identity_register(username, auth_source, expires_at) {
                Ok(id) => {
                    IpcResponse::success(req_id, serde_json::to_value(id).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "ssh_identity_revoke" => {
            let Some(target) = req.payload.get("username_or_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `username_or_id`");
            };
            match guard.ssh_identity_revoke(target) {
                Ok(()) => IpcResponse::success(
                    req_id,
                    serde_json::json!({ "revoked": true, "target": target }),
                ),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "ssh_profile_register" => {
            let Some(profile_name) = req.payload.get("profile_name").and_then(|v| v.as_str())
            else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `profile_name`");
            };
            let Some(hostname) = req.payload.get("hostname").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `hostname`");
            };
            let port = req
                .payload
                .get("port")
                .and_then(|v| v.as_u64())
                .map(|n| n as u16)
                .unwrap_or(22);
            let Some(fp) = req
                .payload
                .get("pinned_host_key_sha256")
                .and_then(|v| v.as_str())
            else {
                return IpcResponse::failure(
                    req_id,
                    "INVALID_PAYLOAD",
                    "Missing `pinned_host_key_sha256`",
                );
            };
            let caps = req
                .payload
                .get("allowed_capabilities")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(ToString::to_string))
                        .collect()
                })
                .unwrap_or_default();
            match guard.ssh_profile_register(profile_name, hostname, port, fp, caps) {
                Ok(p) => IpcResponse::success(req_id, serde_json::to_value(p).unwrap_or_default()),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "ssh_mapping_set" => {
            let Some(username_or_id) = req.payload.get("username_or_id").and_then(|v| v.as_str())
            else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `username_or_id`");
            };
            let Some(profile_name) = req.payload.get("profile_name").and_then(|v| v.as_str())
            else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `profile_name`");
            };
            let Some(remote_os_user) = req.payload.get("remote_os_user").and_then(|v| v.as_str())
            else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `remote_os_user`");
            };
            let raw = req
                .payload
                .get("credential_mode")
                .and_then(|v| v.as_str())
                .unwrap_or("ssh_agent");
            let cred_mode = match SshCredentialMode::parse(raw) {
                Ok(m) => m,
                Err(e) => {
                    return IpcResponse::failure(req_id, "INVALID_PAYLOAD", e.to_string());
                }
            };
            let Some(credential_ref) = req.payload.get("credential_ref").and_then(|v| v.as_str())
            else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `credential_ref`");
            };
            let quota = req
                .payload
                .get("quota_max_sessions")
                .and_then(|v| v.as_u64())
                .map(|n| n as u32)
                .unwrap_or(4);
            let expires_at = req.payload.get("expires_at").and_then(|v| v.as_str());
            match guard.ssh_mapping_set(&SshUserMappingInput {
                username_or_id,
                profile_name,
                remote_os_user,
                credential_mode: cred_mode,
                credential_ref,
                quota_max_sessions: quota,
                expires_at,
            }) {
                Ok(m) => IpcResponse::success(req_id, serde_json::to_value(m).unwrap_or_default()),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "ssh_session_open" => {
            let selected_username = req.payload.get("username").and_then(|v| v.as_str());
            let project = req.payload.get("project").and_then(|v| v.as_str());
            let Some(profile_name) = req.payload.get("profile_name").and_then(|v| v.as_str())
            else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `profile_name`");
            };
            let presented_fp = req
                .payload
                .get("presented_host_key_sha256")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let workdir = req
                .payload
                .get("remote_workdir")
                .and_then(|v| v.as_str())
                .unwrap_or("/tmp");
            let expires_at = req.payload.get("expires_at").and_then(|v| v.as_str());
            match guard.ssh_session_open(
                selected_username,
                project,
                profile_name,
                presented_fp,
                workdir,
                expires_at,
            ) {
                Ok(sess) => {
                    IpcResponse::success(req_id, serde_json::to_value(sess).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "ssh_session_status" => {
            let Some(session_id) = req.payload.get("session_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `session_id`");
            };
            match guard.ssh_session_status(session_id) {
                Ok(s) => IpcResponse::success(req_id, serde_json::to_value(s).unwrap_or_default()),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "ssh_session_attach" | "ssh_session_detach" | "ssh_session_terminate" => {
            let target = match req.operation.as_str() {
                "ssh_session_attach" => "attached",
                "ssh_session_detach" => "detached",
                _ => "terminated",
            };
            let Some(session_id) = req.payload.get("session_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `session_id`");
            };
            match guard.ssh_session_transition(session_id, target) {
                Ok(s) => IpcResponse::success(req_id, serde_json::to_value(s).unwrap_or_default()),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "ssh_session_cleanup" => match guard.ssh_session_cleanup() {
            Ok(expired) => {
                IpcResponse::success(req_id, serde_json::json!({ "expired_sessions": expired }))
            }
            Err(e) => map_core_error(req_id, e),
        },
        "ssh_audit_list" => {
            let uid = req.payload.get("cuprum_user_id").and_then(|v| v.as_str());
            let limit = req
                .payload
                .get("limit")
                .and_then(|v| v.as_u64())
                .map(|n| n as usize)
                .unwrap_or(50);
            match guard.ssh_audit_list(uid, limit) {
                Ok(ev) => IpcResponse::success(req_id, serde_json::json!({ "events": ev })),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "env_resource_plan" => {
            let reqs: cuprum_core::ToolResourceRequirements =
                match req.payload.get("requirements").cloned() {
                    Some(v) => match serde_json::from_value(v) {
                        Ok(r) => r,
                        Err(e) => {
                            return IpcResponse::failure(
                                req_id,
                                "INVALID_PAYLOAD",
                                format!("invalid `requirements`: {e}"),
                            );
                        }
                    },
                    None => {
                        return IpcResponse::failure(
                            req_id,
                            "INVALID_PAYLOAD",
                            "Missing `requirements`",
                        );
                    }
                };
            let host: cuprum_core::HostCapacitySnapshot = req
                .payload
                .get("host_capacity")
                .cloned()
                .map(serde_json::from_value)
                .transpose()
                .unwrap_or(None)
                .unwrap_or_default();
            let quota: cuprum_core::ProjectResourceQuota = req
                .payload
                .get("quota")
                .cloned()
                .map(serde_json::from_value)
                .transpose()
                .unwrap_or(None)
                .unwrap_or_default();
            let pid = req.payload.get("project_id").and_then(|v| v.as_str());
            match guard.env_resource_plan(&reqs, &host, &quota, pid) {
                Ok(rep) => {
                    IpcResponse::success(req_id, serde_json::to_value(rep).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "env_open" => {
            let Some(project) = req.payload.get("project").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `project`");
            };
            let reqs: cuprum_core::ToolResourceRequirements =
                match req.payload.get("requirements").cloned() {
                    Some(v) => match serde_json::from_value(v) {
                        Ok(r) => r,
                        Err(e) => {
                            return IpcResponse::failure(
                                req_id,
                                "INVALID_PAYLOAD",
                                format!("invalid `requirements`: {e}"),
                            );
                        }
                    },
                    None => {
                        return IpcResponse::failure(
                            req_id,
                            "INVALID_PAYLOAD",
                            "Missing `requirements`",
                        );
                    }
                };
            let host: cuprum_core::HostCapacitySnapshot = req
                .payload
                .get("host_capacity")
                .cloned()
                .map(serde_json::from_value)
                .transpose()
                .unwrap_or(None)
                .unwrap_or_default();
            let quota: cuprum_core::ProjectResourceQuota = req
                .payload
                .get("quota")
                .cloned()
                .map(serde_json::from_value)
                .transpose()
                .unwrap_or(None)
                .unwrap_or_default();
            let queue = req
                .payload
                .get("queue")
                .and_then(|v| v.as_str())
                .unwrap_or("workq");
            let approval_id = req.payload.get("approval_id").and_then(|v| v.as_str());
            match guard.env_open(project, &reqs, &host, &quota, queue, approval_id) {
                Ok(rec) => {
                    IpcResponse::success(req_id, serde_json::to_value(rec).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "env_status" => {
            let Some(env_id) = req.payload.get("env_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `env_id`");
            };
            match guard.env_status(env_id) {
                Ok(rec) => {
                    IpcResponse::success(req_id, serde_json::to_value(rec).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "env_resize_request" => {
            let Some(env_id) = req.payload.get("env_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `env_id`");
            };
            let cpu = req
                .payload
                .get("cpu_cores")
                .and_then(|v| v.as_u64())
                .unwrap_or(1);
            let mem = req
                .payload
                .get("memory_bytes")
                .and_then(|v| v.as_u64())
                .unwrap_or(1024 * 1024 * 1024);
            match guard.env_resize_request(env_id, cpu, mem) {
                Ok(rep) => {
                    IpcResponse::success(req_id, serde_json::to_value(rep).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "env_cleanup" => {
            let Some(env_id) = req.payload.get("env_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `env_id`");
            };
            match guard.env_cleanup(env_id) {
                Ok(rec) => {
                    IpcResponse::success(req_id, serde_json::to_value(rec).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "env_reconcile_orphans" => match guard.env_reconcile_orphans() {
            Ok(n) => IpcResponse::success(req_id, serde_json::json!({ "reconciled": n })),
            Err(e) => map_core_error(req_id, e),
        },
        "env_audit_list" => {
            let pid = req.payload.get("project_id").and_then(|v| v.as_str());
            let limit = req
                .payload
                .get("limit")
                .and_then(|v| v.as_u64())
                .map(|n| n as usize)
                .unwrap_or(50);
            match guard.env_audit_list(pid, limit) {
                Ok(ev) => IpcResponse::success(req_id, serde_json::json!({ "events": ev })),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "cuda_compute_status" => IpcResponse::success(
            req_id,
            serde_json::to_value(guard.cuda_compute_status()).unwrap_or_default(),
        ),
        "cuda_compute_plan" => {
            let Some(tool_id) = req.payload.get("tool_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `tool_id`");
            };
            let explicit_auth = req
                .payload
                .get("explicit_user_authorization")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let cuda_required = req
                .payload
                .get("cuda_required")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let req_vram = req.payload.get("required_vram_mb").and_then(|v| v.as_u64());
            match guard.cuda_compute_plan(tool_id, explicit_auth, cuda_required, req_vram) {
                Ok(plan) => {
                    IpcResponse::success(req_id, serde_json::to_value(plan).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "rocm_compute_status" => IpcResponse::success(
            req_id,
            serde_json::to_value(guard.rocm_compute_status()).unwrap_or_default(),
        ),
        "rocm_compute_plan" => {
            let Some(tool_id) = req.payload.get("tool_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `tool_id`");
            };
            let explicit_auth = req
                .payload
                .get("explicit_user_authorization")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let rocm_required = req
                .payload
                .get("rocm_required")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let req_vram = req.payload.get("required_vram_mb").and_then(|v| v.as_u64());
            match guard.rocm_compute_plan(tool_id, explicit_auth, rocm_required, req_vram) {
                Ok(plan) => {
                    IpcResponse::success(req_id, serde_json::to_value(plan).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "provision_plan" => match guard.inspect_provision() {
            Ok(st) => IpcResponse::success(req_id, serde_json::to_value(st).unwrap_or_default()),
            Err(e) => map_core_error(req_id, e),
        },
        "provision_install_prerequisites" => {
            let approve = req
                .payload
                .get("approve_privilege")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let pkgs: Vec<String> = req
                .payload
                .get("packages")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(ToString::to_string))
                        .collect()
                })
                .unwrap_or_default();
            match guard.install_host_prerequisites(&pkgs, approve) {
                Ok(v) => IpcResponse::success(req_id, v),
                Err(e) => map_core_error(req_id, e),
            }
        }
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
            let edition = req.payload.get("edition").and_then(|v| v.as_str());
            let has_license = req
                .payload
                .get("has_license")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            match guard.library_tool_install_with_options(
                tool_id,
                req_ver,
                confirmed,
                project,
                edition,
                has_license,
            ) {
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
        "library_tool_uninstall" | "tool_uninstall" => {
            let Some(tool_id) = req.payload.get("tool_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `tool_id`");
            };
            let confirmed = req
                .payload
                .get("confirmed")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let force = req
                .payload
                .get("force")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let remove_image = req
                .payload
                .get("remove_image")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            match guard.library_tool_uninstall(tool_id, confirmed, force, remove_image) {
                Ok(outcome) => {
                    IpcResponse::success(req_id, serde_json::to_value(outcome).unwrap_or_default())
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "library_tool_rollback" | "tool_rollback" => {
            let Some(tool_id) = req.payload.get("tool_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `tool_id`");
            };
            let confirmed = req
                .payload
                .get("confirmed")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            match guard.library_tool_rollback(tool_id, confirmed) {
                Ok(outcome) => {
                    IpcResponse::success(req_id, serde_json::to_value(outcome).unwrap_or_default())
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
        "schema_status" => match guard.schema_status() {
            Ok(status) => IpcResponse::success(req_id, status),
            Err(e) => map_core_error(req_id, e),
        },
        "schema_sync" => {
            let check_only = req
                .payload
                .get("check_only")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            match guard.schema_sync(check_only) {
                Ok(out) => IpcResponse::success(req_id, out),
                Err(e) => map_core_error(req_id, e),
            }
        }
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
        "registration_status" => IpcResponse::success(req_id, guard.registration_status()),
        "profile_show" => match guard.load_admin_registration() {
            Ok(cfg) => IpcResponse::success(
                req_id,
                serde_json::json!({
                    "local_config_path": guard.admin_paths().config_path.display().to_string(),
                    "key_backend": guard.admin_key_store().backend_kind(),
                    "profile": redact_admin_config_for_display(&cfg),
                }),
            ),
            Err(e) => map_core_error(req_id, e),
        },
        "profile_edit" => {
            if let Err(e) = ensure_no_secret_fields(&req.payload) {
                return map_core_error(req_id, e.into());
            }
            let full_name = req
                .payload
                .get("full_name")
                .and_then(|v| v.as_str())
                .map(ToString::to_string);
            let username = req
                .payload
                .get("username")
                .and_then(|v| v.as_str())
                .map(ToString::to_string);
            let email = req
                .payload
                .get("email")
                .and_then(|v| v.as_str())
                .map(ToString::to_string);
            let date_of_birth: Option<Option<String>> = match req.payload.get("date_of_birth") {
                None => None,
                Some(serde_json::Value::Null) => Some(None),
                Some(serde_json::Value::String(s)) => Some(Some(s.clone())),
                Some(_) => {
                    return IpcResponse::failure(
                        req_id,
                        "INVALID_PAYLOAD",
                        "`date_of_birth` must be string (YYYY-MM-DD) or null",
                    );
                }
            };
            let appearance: Option<AdminAppearance> = req
                .payload
                .get("appearance")
                .and_then(|v| serde_json::from_value(v.clone()).ok());
            let sync_dob = req
                .payload
                .get("synchronize_date_of_birth")
                .and_then(|v| v.as_bool());
            let sync_logo = req
                .payload
                .get("synchronize_profile_logo")
                .and_then(|v| v.as_bool());
            let drive_sync = req
                .payload
                .get("drive_synchronization")
                .and_then(|v| v.as_bool());

            let has_profile_updates = full_name.is_some()
                || username.is_some()
                || email.is_some()
                || date_of_birth.is_some()
                || appearance.is_some()
                || sync_dob.is_some()
                || sync_logo.is_some()
                || drive_sync.is_some();

            let mut updated_opt = None;
            if has_profile_updates {
                match guard.edit_admin_profile(
                    full_name,
                    username,
                    email,
                    date_of_birth,
                    appearance,
                    sync_dob,
                    sync_logo,
                    drive_sync,
                ) {
                    Ok(cfg) => updated_opt = Some(cfg),
                    Err(e) => return map_core_error(req_id, e),
                }
            }

            if let Some(logo_path_str) = req.payload.get("logo_file_path").and_then(|v| v.as_str())
            {
                let logo_path = std::path::PathBuf::from(logo_path_str);
                match std::fs::metadata(&logo_path) {
                    Ok(meta) if meta.len() > MAX_LOGO_UPLOAD_BYTES as u64 => {
                        return map_core_error(
                            req_id,
                            CoreError::AdminConfig(AdminConfigError::Validation {
                                field: "profile.profile_logo".to_string(),
                                message: format!(
                                    "Profile logo exceeds max size of {MAX_LOGO_UPLOAD_BYTES} bytes"
                                ),
                            }),
                        );
                    }
                    Ok(_) => match std::fs::read(&logo_path) {
                        Ok(bytes) => match guard.update_admin_profile_logo(&bytes) {
                            Ok(cfg) => updated_opt = Some(cfg),
                            Err(e) => return map_core_error(req_id, e),
                        },
                        Err(e) => return map_core_error(req_id, AdminConfigError::Io(e).into()),
                    },
                    Err(e) => return map_core_error(req_id, AdminConfigError::Io(e).into()),
                }
            }

            if let Some(folder_url) = req.payload.get("folder_url").and_then(|v| v.as_str()) {
                let folder_id = req
                    .payload
                    .get("folder_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let folder_name = req
                    .payload
                    .get("folder_name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Cuprum");
                let perms: Option<AdminDrivePermissions> = req
                    .payload
                    .get("permissions")
                    .and_then(|v| serde_json::from_value(v.clone()).ok());
                let resolved_fid = if folder_id.trim().is_empty() {
                    match cuprum_core::admin_config::parse_drive_folder_url(folder_url) {
                        Ok((id, _)) => id,
                        Err(e) => return map_core_error(req_id, e.into()),
                    }
                } else {
                    folder_id.to_string()
                };
                match guard.update_admin_drive_folder(&resolved_fid, folder_name, folder_url, perms)
                {
                    Ok(cfg) => updated_opt = Some(cfg),
                    Err(e) => return map_core_error(req_id, e),
                }
            }

            let oauth_client_id = req.payload.get("oauth_client_id").and_then(|v| v.as_str());
            let picker_project_number: Option<Option<&str>> =
                req.payload.get("picker_project_number").map(|v| v.as_str());
            let drive_api_enabled = req
                .payload
                .get("drive_api_enabled")
                .and_then(|v| v.as_bool());
            let picker_api_enabled = req
                .payload
                .get("picker_api_enabled")
                .and_then(|v| v.as_bool());
            if oauth_client_id.is_some()
                || picker_project_number.is_some()
                || drive_api_enabled.is_some()
                || picker_api_enabled.is_some()
            {
                match guard.update_admin_google_credentials(
                    oauth_client_id,
                    picker_project_number,
                    drive_api_enabled,
                    picker_api_enabled,
                    None,
                    None,
                ) {
                    Ok(cfg) => updated_opt = Some(cfg),
                    Err(e) => return map_core_error(req_id, e),
                }
            }

            match updated_opt {
                Some(cfg) => IpcResponse::success(
                    req_id,
                    serde_json::json!({
                        "updated": true,
                        "profile": redact_admin_config_for_display(&cfg),
                    }),
                ),
                None => match guard.load_admin_registration() {
                    Ok(cfg) => IpcResponse::success(
                        req_id,
                        serde_json::json!({
                            "updated": false,
                            "profile": redact_admin_config_for_display(&cfg),
                        }),
                    ),
                    Err(e) => map_core_error(req_id, e),
                },
            }
        }
        "profile_delete" => {
            if !req
                .payload
                .get("confirm")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
            {
                return IpcResponse::failure(
                    req_id,
                    "CONFIRMATION_REQUIRED",
                    "Set `confirm: true` to delete the local Cuprum registration profile.",
                );
            }
            match guard.delete_admin_registration() {
                Ok(()) => IpcResponse::success(req_id, serde_json::json!({ "deleted": true })),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "config_show" => IpcResponse::success(
            req_id,
            serde_json::json!({
                "workstation_config": guard.get_workspace_layout(),
                "registration": guard.registration_status(),
            }),
        ),
        "config_validate" => IpcResponse::success(req_id, guard.validate_admin_and_config()),
        "registration_repair" => match guard.repair_admin_registration() {
            Ok(cfg) => IpcResponse::success(
                req_id,
                serde_json::json!({
                    "repaired": true,
                    "profile": redact_admin_config_for_display(&cfg),
                }),
            ),
            Err(e) => map_core_error(req_id, e),
        },
        "registration_sync_drive" => {
            let env_name = req
                .payload
                .get("environment")
                .and_then(|v| v.as_str())
                .unwrap_or("prod");
            let bridge = SubprocessPythonAdapter::discover(&guard.repo_root);
            match guard.sync_admin_registration_to_drive(&bridge, env_name) {
                Ok(cfg) => IpcResponse::success(
                    req_id,
                    serde_json::json!({
                        "synced": true,
                        "profile": redact_admin_config_for_display(&cfg),
                    }),
                ),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "credentials_status" => IpcResponse::success(req_id, guard.credentials_status()),
        "credentials_rotate_key" => match guard.rotate_admin_master_key() {
            Ok(new_ref) => IpcResponse::success(
                req_id,
                serde_json::json!({
                    "rotated": true,
                    "new_key_reference": new_ref,
                }),
            ),
            Err(e) => map_core_error(req_id, e),
        },
        "credentials_export_recovery" => {
            let Some(passphrase) = req.payload.get("passphrase").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(
                    req_id,
                    "INVALID_PAYLOAD",
                    "Missing `passphrase` for recovery export",
                );
            };
            match guard.export_admin_recovery_bundle(passphrase) {
                Ok(bundle) => {
                    if let Some(out) = req.payload.get("output_path").and_then(|v| v.as_str()) {
                        let out_path = std::path::PathBuf::from(out);
                        if let Some(parent) = out_path.parent() {
                            let _ = std::fs::create_dir_all(parent);
                        }
                        let serialized = match serde_json::to_string_pretty(&bundle) {
                            Ok(s) => s,
                            Err(e) => {
                                return map_core_error(req_id, AdminConfigError::Json(e).into())
                            }
                        };
                        if let Err(e) = std::fs::write(&out_path, serialized) {
                            return map_core_error(req_id, AdminConfigError::Io(e).into());
                        }
                        #[cfg(unix)]
                        {
                            use std::os::unix::fs::PermissionsExt;
                            let _ = std::fs::set_permissions(
                                &out_path,
                                std::fs::Permissions::from_mode(0o600),
                            );
                        }
                        IpcResponse::success(
                            req_id,
                            serde_json::json!({
                                "exported": true,
                                "key_reference": bundle.key_reference,
                                "output_path": out_path.display().to_string(),
                            }),
                        )
                    } else {
                        IpcResponse::success(
                            req_id,
                            serde_json::json!({
                                "exported": true,
                                "bundle": bundle,
                            }),
                        )
                    }
                }
                Err(e) => map_core_error(req_id, e),
            }
        }
        "credentials_import_recovery" => {
            let Some(passphrase) = req.payload.get("passphrase").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(
                    req_id,
                    "INVALID_PAYLOAD",
                    "Missing `passphrase` for recovery import",
                );
            };
            let bundle_res: Result<security_manager::MasterKeyRecoveryBundle, String> =
                if let Some(bp) = req.payload.get("bundle_path").and_then(|v| v.as_str()) {
                    std::fs::read_to_string(bp)
                        .map_err(|e| format!("Failed to read recovery bundle: {e}"))
                        .and_then(|s| {
                            serde_json::from_str(&s)
                                .map_err(|e| format!("Malformed recovery bundle JSON: {e}"))
                        })
                } else if let Some(bval) = req.payload.get("bundle") {
                    serde_json::from_value(bval.clone())
                        .map_err(|e| format!("Malformed `bundle` payload: {e}"))
                } else {
                    Err("Provide `bundle_path` or `bundle`".to_string())
                };
            match bundle_res {
                Ok(bundle) => match guard.import_admin_recovery_bundle(&bundle, passphrase) {
                    Ok(key_ref) => IpcResponse::success(
                        req_id,
                        serde_json::json!({
                            "imported": true,
                            "key_reference": key_ref,
                        }),
                    ),
                    Err(e) => map_core_error(req_id, e),
                },
                Err(msg) => IpcResponse::failure(req_id, "INVALID_PAYLOAD", msg),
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
        CoreError::MutationPolicy(_) => "MUTATION_POLICY_DENIED",
        CoreError::GraphContext(_) => "GRAPH_CONTEXT_ERROR",
        CoreError::AgentGateway(_) => "AGENT_GATEWAY_ERROR",
        CoreError::DeviceRegistry(_) => "DEVICE_REGISTRY_ERROR",
        CoreError::AccountIntegration(_) => "ACCOUNT_INTEGRATION_ERROR",
        CoreError::SshIdentity(_) => "SSH_IDENTITY_ERROR",
        CoreError::ResourceEnv(_) => "RESOURCE_ENV_ERROR",
        CoreError::CudaCompute(_) => "CUDA_COMPUTE_ERROR",
        CoreError::RocmCompute(_) => "ROCM_COMPUTE_ERROR",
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
        CoreError::LibraryInstall(e) => match e {
            cuprum_core::InstallationError::EditionSelectionRequired { .. } => {
                "EDITION_SELECTION_REQUIRED"
            }
            cuprum_core::InstallationError::LicenseRequired { .. } => "LICENSE_REQUIRED",
            cuprum_core::InstallationError::Incompatible { .. } => "LIBRARY_INCOMPATIBLE",
            _ => "LIBRARY_INSTALL_ERROR",
        },
        CoreError::LibraryUpdate(e) => match e {
            cuprum_core::UpdateError::ConfirmationRequired => "CONFIRMATION_REQUIRED",
            _ => "LIBRARY_UPDATE_ERROR",
        },
        CoreError::LibraryRegistry(_) => "LIBRARY_REGISTRY_ERROR",
        CoreError::AdminConfig(e) => match e {
            cuprum_core::AdminConfigError::Validation { .. } => "ADMIN_VALIDATION_ERROR",
            cuprum_core::AdminConfigError::UsernameCollision(_) => "USERNAME_COLLISION",
            cuprum_core::AdminConfigError::NotRegistered => "NOT_REGISTERED",
            cuprum_core::AdminConfigError::CorruptedConfig(_) => "CORRUPTED_ADMIN_CONFIG",
            cuprum_core::AdminConfigError::BackupUnavailable(_) => "BACKUP_UNAVAILABLE",
            cuprum_core::AdminConfigError::SecretPolicyViolation(_)
            | cuprum_core::AdminConfigError::Security(_)
            | cuprum_core::AdminConfigError::Crypto(_) => "SECURITY_ERROR",
            _ => "ADMIN_CONFIG_ERROR",
        },
        CoreError::PendingDecisionNotFound(_) => "PENDING_DECISION_NOT_FOUND",
    };
    IpcResponse::failure(
        request_id,
        code,
        security_manager::redact_secrets(&err.to_string()),
    )
}

enum BoundedLineRead {
    Line(String),
    Eof,
    TooLarge,
}

async fn read_bounded_line<R: tokio::io::AsyncBufRead + Unpin>(
    reader: &mut R,
    max_bytes: usize,
) -> std::io::Result<BoundedLineRead> {
    use tokio::io::AsyncBufReadExt;
    let mut buf = Vec::new();
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            if buf.is_empty() {
                return Ok(BoundedLineRead::Eof);
            }
            return Ok(BoundedLineRead::Line(
                String::from_utf8_lossy(&buf).to_string(),
            ));
        }
        if let Some(nl_pos) = available.iter().position(|&b| b == b'\n') {
            if buf.len().saturating_add(nl_pos + 1) > max_bytes {
                reader.consume(nl_pos + 1);
                return Ok(BoundedLineRead::TooLarge);
            }
            buf.extend_from_slice(&available[..nl_pos]);
            reader.consume(nl_pos + 1);
            if buf.last() == Some(&b'\r') {
                buf.pop();
            }
            return Ok(BoundedLineRead::Line(
                String::from_utf8_lossy(&buf).to_string(),
            ));
        }
        if buf.len().saturating_add(available.len()) > max_bytes {
            let take_len = available.len();
            reader.consume(take_len);
            return Ok(BoundedLineRead::TooLarge);
        }
        buf.extend_from_slice(available);
        let consumed = available.len();
        reader.consume(consumed);
    }
}

#[cfg(test)]
async fn handle_stream_rw<R, W>(reader: R, writer: W, engine: Arc<Mutex<CuprumEngine>>)
where
    R: tokio::io::AsyncRead + Unpin,
    W: tokio::io::AsyncWrite + Unpin,
{
    handle_stream_rw_with_shutdown(reader, writer, engine, None).await;
}

fn should_trigger_daemon_shutdown(raw_line: &str, resp: &IpcResponse) -> bool {
    if resp.status != "success" {
        return false;
    }
    serde_json::from_str::<serde_json::Value>(raw_line)
        .ok()
        .and_then(|v| {
            v.get("operation")
                .and_then(|o| o.as_str())
                .map(str::to_string)
        })
        .is_some_and(|op| op == "system_shutdown")
}

async fn handle_stream_rw_with_shutdown<R, W>(
    reader: R,
    writer: W,
    engine: Arc<Mutex<CuprumEngine>>,
    shutdown_tx: Option<tokio::sync::watch::Sender<bool>>,
) where
    R: tokio::io::AsyncRead + Unpin,
    W: tokio::io::AsyncWrite + Unpin,
{
    handle_stream_rw_with_limits(
        reader,
        writer,
        engine,
        shutdown_tx,
        Duration::from_millis(IPC_READ_TIMEOUT_MS),
    )
    .await;
}

async fn handle_stream_rw_with_limits<R, W>(
    reader: R,
    mut writer: W,
    engine: Arc<Mutex<CuprumEngine>>,
    shutdown_tx: Option<tokio::sync::watch::Sender<bool>>,
    read_timeout: Duration,
) where
    R: tokio::io::AsyncRead + Unpin,
    W: tokio::io::AsyncWrite + Unpin,
{
    use tokio::io::{AsyncWriteExt, BufReader};

    let mut buf_reader = BufReader::new(reader);
    loop {
        let line = match tokio::time::timeout(
            read_timeout,
            read_bounded_line(&mut buf_reader, MAX_IPC_LINE_BYTES),
        )
        .await
        {
            Ok(Ok(BoundedLineRead::Line(l))) => l,
            Ok(Ok(BoundedLineRead::Eof)) | Ok(Err(_)) => return,
            Err(_) => {
                let err_resp = IpcResponse::failure(
                    "timeout",
                    "IPC_READ_TIMEOUT",
                    format!(
                        "IPC request idle read exceeded {}ms limit",
                        read_timeout.as_millis()
                    ),
                );
                if let Ok(encoded) = serde_json::to_string(&err_resp) {
                    let _ = writer.write_all(encoded.as_bytes()).await;
                    let _ = writer.write_all(b"\n").await;
                    let _ = writer.flush().await;
                }
                return;
            }
            Ok(Ok(BoundedLineRead::TooLarge)) => {
                let err_resp = IpcResponse::failure(
                    "oversized",
                    "REQUEST_TOO_LARGE",
                    format!("IPC request line exceeds max size of {MAX_IPC_LINE_BYTES} bytes"),
                );
                if let Ok(encoded) = serde_json::to_string(&err_resp) {
                    let _ = writer.write_all(encoded.as_bytes()).await;
                    let _ = writer.write_all(b"\n").await;
                    let _ = writer.flush().await;
                }
                return;
            }
        };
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
            let trigger_shutdown = should_trigger_daemon_shutdown(&line, &resp);
            if let Ok(encoded) = serde_json::to_string(&resp) {
                if writer.write_all(encoded.as_bytes()).await.is_err()
                    || writer.write_all(b"\n").await.is_err()
                {
                    if trigger_shutdown {
                        if let Some(ref tx) = shutdown_tx {
                            let _ = tx.send(true);
                        }
                    }
                    return;
                }
                let _ = writer.flush().await;
            }
            if trigger_shutdown {
                if let Some(ref tx) = shutdown_tx {
                    let _ = tx.send(true);
                }
                return;
            }
        }
    }
}

#[cfg(unix)]
fn socket_pid_file(socket_path: &std::path::Path) -> std::path::PathBuf {
    let mut os = socket_path.as_os_str().to_os_string();
    os.push(".pid");
    std::path::PathBuf::from(os)
}

#[cfg(unix)]
fn current_daemon_euid() -> Option<u32> {
    let raw = std::fs::read_to_string("/proc/self/status").ok()?;
    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("Uid:") {
            let mut cols = rest.split_whitespace();
            let _real = cols.next();
            let eff = cols.next()?;
            return eff.parse::<u32>().ok();
        }
    }
    None
}

#[cfg(unix)]
pub async fn serve_unix_socket(
    socket_path: &std::path::Path,
    engine: Arc<Mutex<CuprumEngine>>,
    shutdown_rx: tokio::sync::watch::Receiver<bool>,
) -> Result<(), IpcError> {
    serve_unix_socket_with_shutdown(socket_path, engine, shutdown_rx, None).await
}

#[cfg(unix)]
pub async fn serve_unix_socket_with_shutdown(
    socket_path: &std::path::Path,
    engine: Arc<Mutex<CuprumEngine>>,
    mut shutdown_rx: tokio::sync::watch::Receiver<bool>,
    shutdown_tx: Option<tokio::sync::watch::Sender<bool>>,
) -> Result<(), IpcError> {
    use tokio::net::UnixListener;

    if let Some(parent) = socket_path.parent() {
        let parent_was_missing = !parent.exists();
        std::fs::create_dir_all(parent)?;
        // Restrict only a directory created for this socket. Never chmod shared parents such
        // as /run or /tmp supplied by an operator.
        if parent_was_missing {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o750))?;
        }
    }
    let pid_path = socket_pid_file(socket_path);
    if let Ok(metadata) = std::fs::symlink_metadata(socket_path) {
        use std::os::unix::fs::FileTypeExt;
        if !metadata.file_type().is_socket() {
            return Err(IpcError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!(
                    "refusing to replace non-socket IPC path `{}`",
                    socket_path.display()
                ),
            )));
        }
        match std::os::unix::net::UnixStream::connect(socket_path) {
            Ok(_) => {
                return Err(IpcError::Io(std::io::Error::new(
                    std::io::ErrorKind::AddrInUse,
                    format!(
                        "cuprumd socket `{}` is already active",
                        socket_path.display()
                    ),
                )));
            }
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::NotFound
                ) => {}
            Err(e) => return Err(IpcError::Io(e)),
        }
        // Only a confirmed stale socket inode may be removed. Never unlink an arbitrary file
        // or treat permission/resource errors as proof that no daemon is listening.
        std::fs::remove_file(socket_path)?;
        let _ = std::fs::remove_file(&pid_path);
    } else if pid_path.exists() {
        let _ = std::fs::remove_file(&pid_path);
    }

    // Restrict the socket inode inside an owner-only (0700) private staging directory
    // and move it into place atomically with 0600 permissions, avoiding process-wide umask
    // mutations that race with directory creation on other threads.
    #[cfg(unix)]
    let listener = {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        use std::sync::atomic::{AtomicU64, Ordering};
        static STAGE_SEQ: AtomicU64 = AtomicU64::new(1);
        let parent_dir = socket_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| std::path::Path::new("."));
        let seq = STAGE_SEQ.fetch_add(1, Ordering::Relaxed);
        let staging_dir = parent_dir.join(format!(".k{seq:x}"));
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&staging_dir)?;
        let staged_sock = staging_dir.join("s");
        let bind_result = UnixListener::bind(&staged_sock);
        let res = match bind_result {
            Ok(l) => {
                if let Err(e) =
                    std::fs::set_permissions(&staged_sock, std::fs::Permissions::from_mode(0o600))
                {
                    let _ = std::fs::remove_dir_all(&staging_dir);
                    return Err(IpcError::Io(e));
                }
                if let Err(e) = std::fs::rename(&staged_sock, socket_path) {
                    let _ = std::fs::remove_dir_all(&staging_dir);
                    return Err(IpcError::Io(e));
                }
                Ok(l)
            }
            Err(e) => Err(e),
        };
        let _ = std::fs::remove_dir_all(&staging_dir);
        res?
    };
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(socket_path, std::fs::Permissions::from_mode(0o600))?;
        let pid_str = std::process::id().to_string();
        if std::fs::write(&pid_path, pid_str.as_bytes()).is_ok() {
            let _ = std::fs::set_permissions(&pid_path, std::fs::Permissions::from_mode(0o600));
        }
    }
    let daemon_uid = current_daemon_euid();
    let conn_semaphore = Arc::new(tokio::sync::Semaphore::new(MAX_ACTIVE_IPC_CONNECTIONS));
    println!("cuprumd listening on {}", socket_path.display());
    {
        use std::io::Write;
        let _ = std::io::stdout().flush();
    }

    // Spawn persistent background queue dispatcher inside cuprumd (executes jobs with non-empty commands
    // without holding the engine mutex across container execution).
    let dispatch_engine = Arc::clone(&engine);
    let mut dispatch_shutdown = shutdown_rx.clone();
    let dispatcher_handle = tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_millis(250));
        loop {
            tokio::select! {
                _ = dispatch_shutdown.changed() => {
                    if *dispatch_shutdown.borrow() {
                        break;
                    }
                }
                _ = tick.tick() => {
                    if *dispatch_shutdown.borrow() {
                        break;
                    }
                    let prepared_opt = {
                        let Ok(mut guard) = dispatch_engine.try_lock() else {
                            continue;
                        };
                        let queued_has_cmd = guard
                            .list_jobs()
                            .into_iter()
                            .any(|j| j.state == cuprum_core::JobState::Queued && !j.command.is_empty());
                        let ready = if queued_has_cmd {
                            let cap = guard.host_resource_capacity();
                            guard.scheduler.dequeue_next_ready_job(&cap).ok().flatten()
                        } else {
                            None
                        };
                        if let Some(job) = ready {
                            if job.command.is_empty() {
                                let _ = guard.fail_queued_job(job.job_id, "Queued job missing execution command");
                                None
                            } else {
                                match guard.prepare_queued_podman_job(job.job_id) {
                                    Ok(prep) => Some((job.job_id, prep)),
                                    Err(err) => {
                                        let _ = guard.fail_queued_job(job.job_id, &err.to_string());
                                        None
                                    }
                                }
                            }
                        } else {
                            None
                        }
                    };

                    if let Some((job_id, (tool, plan, env, proj_dir, cmd, hw_allow, timeout))) = prepared_opt {
                        let eng_for_job = Arc::clone(&dispatch_engine);
                        tokio::spawn(async move {
                            let pid_map = {
                                let g = eng_for_job.lock().await;
                                g.active_pids_handle()
                            };
                            let run_res = tokio::task::spawn_blocking(move || {
                                let cm = ContainerManager::new();
                                cm.execute_podman_plan_with_pid(&plan, None, timeout, |pid| {
                                    if let Ok(mut m) = pid_map.lock() {
                                        m.insert(job_id, pid);
                                    }
                                })
                                .map(|res| (plan, res))
                            })
                            .await;

                            let mut g = eng_for_job.lock().await;
                            match run_res {
                                Ok(Ok((plan, outcome))) => {
                                    let _ = g.finalize_local_podman_job(
                                        job_id, &tool, &plan, env, &proj_dir, &cmd, hw_allow, timeout, &outcome,
                                    );
                                }
                                Ok(Err(exec_err)) => {
                                    g.cleanup_local_container(job_id);
                                    let _ = g.fail_queued_job(job_id, &exec_err.to_string());
                                }
                                Err(join_err) => {
                                    g.cleanup_local_container(job_id);
                                    let _ = g.fail_queued_job(job_id, &join_err.to_string());
                                }
                            }
                        });
                    }
                }
            }
        }
    });

    loop {
        tokio::select! {
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    break;
                }
            }
            accepted = listener.accept() => {
                let (mut stream, _) = accepted?;
                match stream.peer_cred() {
                    Ok(cred) => {
                        if let Some(expected_uid) = daemon_uid {
                            let peer_uid = cred.uid();
                            if peer_uid != expected_uid && peer_uid != 0 {
                                eprintln!(
                                    "cuprumd rejected unauthorized IPC peer uid={peer_uid} (expected uid={expected_uid})"
                                );
                                drop(stream);
                                continue;
                            }
                        }
                    }
                    Err(e) => {
                        eprintln!("cuprumd rejected IPC peer without SO_PEERCRED: {e}");
                        drop(stream);
                        continue;
                    }
                }
                let Ok(permit) = Arc::clone(&conn_semaphore).try_acquire_owned() else {
                    use tokio::io::AsyncWriteExt;
                    let err_resp = IpcResponse::failure(
                        "overloaded",
                        "TOO_MANY_CONNECTIONS",
                        format!("IPC active connection limit ({MAX_ACTIVE_IPC_CONNECTIONS}) reached"),
                    );
                    if let Ok(encoded) = serde_json::to_string(&err_resp) {
                        let _ = stream.write_all(encoded.as_bytes()).await;
                        let _ = stream.write_all(b"\n").await;
                        let _ = stream.flush().await;
                    }
                    drop(stream);
                    continue;
                };
                let engine_cloned = Arc::clone(&engine);
                let tx_cloned = shutdown_tx.clone();
                tokio::spawn(async move {
                    let _permit = permit;
                    let (reader, writer) = stream.into_split();
                    handle_stream_rw_with_shutdown(reader, writer, engine_cloned, tx_cloned).await;
                });
            }
        }
    }

    drop(listener);
    dispatcher_handle.abort();
    let _ = dispatcher_handle.await;
    if let Ok(meta) = std::fs::symlink_metadata(socket_path) {
        use std::os::unix::fs::FileTypeExt;
        if meta.file_type().is_socket() {
            let _ = std::fs::remove_file(socket_path);
        }
    }
    if let Ok(recorded_pid) = std::fs::read_to_string(&pid_path) {
        if recorded_pid.trim() == std::process::id().to_string() {
            let _ = std::fs::remove_file(&pid_path);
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
            Duration::from_secs(30),
        )
        .await;
        assert_eq!(
            insp.status, "success",
            "tool_inspect_local failed: {insp:?}"
        );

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

    #[tokio::test]
    async fn adversarial_ipc_frame_size_spoofing_redaction_and_cleanup_guards() {
        let tmp = std::env::temp_dir().join(format!("cuprum-ipc-adv-{}", Uuid::new_v4()));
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

        // 1. Oversized frame (>2 MiB) over duplex returns REQUEST_TOO_LARGE cleanly without crashing stream
        let (client, server) = tokio::io::duplex(65536);
        let (s_read, s_write) = tokio::io::split(server);
        let server_task = tokio::spawn(handle_stream_rw(s_read, s_write, Arc::clone(&engine)));
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let (c_read, mut c_write) = tokio::io::split(client);
        let oversized = vec![b'x'; MAX_IPC_LINE_BYTES + 128];
        let writer_handle = tokio::spawn(async move {
            let _ = c_write.write_all(&oversized).await;
            let _ = c_write.write_all(b"\n").await;
            let _ = c_write.flush().await;
            let _ = c_write.shutdown().await;
        });

        let mut reader = BufReader::new(c_read).lines();
        let first_line = reader.next_line().await.unwrap().unwrap();
        let first_resp: serde_json::Value = serde_json::from_str(&first_line).unwrap();
        assert_eq!(first_resp["status"], "error");
        assert_eq!(first_resp["error"]["code"], "REQUEST_TOO_LARGE");
        // Poisoned oversized connection closes cleanly after sending the error frame
        assert!(reader.next_line().await.unwrap().is_none());
        writer_handle.await.unwrap();
        server_task.await.unwrap();

        // Subsequent fresh connection against the same engine remains healthy
        let (c2, s2) = tokio::io::duplex(8192);
        let (s2_r, s2_w) = tokio::io::split(s2);
        let s2_task = tokio::spawn(handle_stream_rw(s2_r, s2_w, Arc::clone(&engine)));
        let (c2_r, mut c2_w) = tokio::io::split(c2);
        let valid = serde_json::json!({
            "protocol_version": "1.0",
            "request_id": "after-oversized",
            "operation": "health",
            "payload": {}
        })
        .to_string();
        c2_w.write_all(valid.as_bytes()).await.unwrap();
        c2_w.write_all(b"\n").await.unwrap();
        c2_w.flush().await.unwrap();
        c2_w.shutdown().await.unwrap();
        drop(c2_w);
        let second_line = BufReader::new(c2_r)
            .lines()
            .next_line()
            .await
            .unwrap()
            .unwrap();
        let second_resp: serde_json::Value = serde_json::from_str(&second_line).unwrap();
        assert_eq!(second_resp["status"], "success");
        s2_task.await.unwrap();

        // 2. Spoofed Colab capability override is blocked by policy when env var unset
        let orig_override = std::env::var_os("CUPRUM_ALLOW_TEST_COLAB_OVERRIDE");
        std::env::remove_var("CUPRUM_ALLOW_TEST_COLAB_OVERRIDE");
        let caps_payload = colab_manager::ColabCapabilities {
            authenticated: true,
            gpu_available: true,
            ..Default::default()
        };
        let spoof_resp = process_request_json(
            Arc::clone(&engine),
            &serde_json::json!({
                "protocol_version": "1.0",
                "request_id": "adv-colab-spoof",
                "operation": "update_colab_capabilities",
                "payload": caps_payload
            })
            .to_string(),
            Duration::from_secs(5),
        )
        .await;
        if let Some(v) = orig_override {
            std::env::set_var("CUPRUM_ALLOW_TEST_COLAB_OVERRIDE", v);
        }
        assert_eq!(spoof_resp.status, "error");
        assert_eq!(spoof_resp.error.as_ref().unwrap().code, "POLICY_REJECTED");

        // 3. Protected bucket cleanup refused
        let clean_resp = process_request_json(
            Arc::clone(&engine),
            &serde_json::json!({
                "protocol_version": "1.0",
                "request_id": "adv-cleanup-projects",
                "operation": "storage_cleanup",
                "payload": { "buckets": ["projects"], "confirmed": true }
            })
            .to_string(),
            Duration::from_secs(5),
        )
        .await;
        assert_eq!(clean_resp.status, "error");
        assert_eq!(
            clean_resp.error.as_ref().unwrap().code,
            "STORAGE_BUDGET_ERROR"
        );

        // 4. Secret scrubbing in IPC failures
        let fail = IpcResponse::failure(
            "redact-1",
            "TEST_ERR",
            "url=https://127.0.0.1/?code=4/0Asecret_auth_code&token=ya29.supersecret key=AIzaSySecretKey123",
        );
        let msg = &fail.error.as_ref().unwrap().message;
        assert!(!msg.contains("4/0Asecret_auth_code"));
        assert!(!msg.contains("ya29.supersecret"));
        assert!(!msg.contains("AIzaSySecretKey123"));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn admin_registration_profile_config_repair_and_key_rotation_ipc_flow() {
        let tmp = std::env::temp_dir().join(format!("cuprum-ipc-admin-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let admin_paths =
            cuprum_core::admin_config::AdminStoragePaths::from_base_dir(tmp.join("admin"));
        let key_store = security_manager::MasterKeyStore::open(
            tmp.join("keys"),
            security_manager::current_os_user_id(),
            security_manager::KeystorePolicy::InMemoryTest,
        );
        let db_path = tmp.join("cuprum.sqlite");
        let reg_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("..")
            .join("..")
            .join("registry")
            .join("data")
            .join("electronics-tools.json");
        let mut engine_val = CuprumEngine::open(
            &reg_path,
            Some(&db_path),
            storage_manager::StorageUsage::default(),
        )
        .unwrap();
        engine_val.set_admin_storage(admin_paths.clone(), key_store.clone());

        let picker_enc = key_store
            .encrypt_field("picker_api_key", b"AIzaSyTestPickerKey1234567890")
            .unwrap();
        let sample_cfg = cuprum_core::admin_config::AdminConfig {
            schema_version: cuprum_core::admin_config::ADMIN_SCHEMA_VERSION.to_string(),
            application: cuprum_core::admin_config::AdminApplicationMeta::default(),
            profile: cuprum_core::admin_config::AdminProfile {
                user_id: Uuid::new_v4().to_string(),
                full_name: "Nikola Tesla".to_string(),
                username: "ntesla".to_string(),
                email: "nikola@example.com".to_string(),
                date_of_birth: Some("1990-07-10".to_string()),
                profile_logo: None,
            },
            appearance: Some(cuprum_core::admin_config::AdminAppearance::default()),
            authentication: cuprum_core::admin_config::AdminAuthentication {
                provider: "google".to_string(),
                provider_subject: "google-sub-123".to_string(),
                account_email: "nikola@example.com".to_string(),
                authentication_status: "verified".to_string(),
            },
            google: cuprum_core::admin_config::AdminGoogleConfig {
                oauth_client_id:
                    "783686068776-dm0a078ennducrkpop645hlbu30pijp9.apps.googleusercontent.com"
                        .to_string(),
                drive_api_enabled: true,
                picker_api_enabled: true,
                picker_project_number: Some("783686068776".to_string()),
                picker_api_key_reference: picker_enc.key_reference.clone(),
                encrypted_picker_api_key: Some(picker_enc),
                encrypted_google_api_key: None,
                drive_folder: cuprum_core::admin_config::AdminDriveFolder {
                    folder_id: "1FolderIpcAdmin01".to_string(),
                    folder_name: "Cuprum".to_string(),
                    folder_url: "https://drive.google.com/drive/folders/1FolderIpcAdmin01"
                        .to_string(),
                    permissions: Some(AdminDrivePermissions {
                        can_read: true,
                        can_create: true,
                        can_update: true,
                        can_delete: false,
                    }),
                },
            },
            third_party_credentials: std::collections::BTreeMap::new(),
            storage: cuprum_core::admin_config::AdminStorageSection {
                local_configuration: true,
                local_config_path: Some(admin_paths.config_path.display().to_string()),
                drive_synchronization: true,
                synchronize_date_of_birth: false,
                synchronize_profile_logo: false,
                sync_status: "pending".to_string(),
                last_sync_at: None,
                drive_file_id: None,
                drive_file_sha256: None,
                last_sync_error: None,
            },
            registration: cuprum_core::admin_config::AdminRegistrationMeta {
                completed: true,
                created_at: Timestamp::now().to_string(),
                last_updated: Timestamp::now().to_string(),
            },
        };
        engine_val.save_admin_registration(sample_cfg).unwrap();
        let engine = Arc::new(Mutex::new(engine_val));

        // 1. config_show & credentials_status must redact raw secrets/ciphertext
        let show = process_request_json(
            Arc::clone(&engine),
            &serde_json::json!({
                "protocol_version": "1.0",
                "request_id": "adm-1",
                "operation": "config_show",
                "payload": {}
            })
            .to_string(),
            Duration::from_secs(5),
        )
        .await;
        assert_eq!(show.status, "success");
        let show_str = serde_json::to_string(&show).unwrap();
        assert!(!show_str.contains("AIzaSyTestPickerKey"));
        assert!(show_str.contains("[ENCRYPTED_CIPHERTEXT]"));

        // 2. Reject raw picker_api_key sent over IPC profile_edit
        let bad_edit = process_request_json(
            Arc::clone(&engine),
            &serde_json::json!({
                "protocol_version": "1.0",
                "request_id": "adm-2",
                "operation": "profile_edit",
                "payload": { "picker_api_key": "AIzaSyForbiddenOverIpc" }
            })
            .to_string(),
            Duration::from_secs(5),
        )
        .await;
        assert_eq!(bad_edit.status, "error");
        assert_eq!(bad_edit.error.as_ref().unwrap().code, "DRIVE_CONTROL_ERROR");

        // 3. Edit email over IPC sets reverification_required
        let edit_ok = process_request_json(
            Arc::clone(&engine),
            &serde_json::json!({
                "protocol_version": "1.0",
                "request_id": "adm-3",
                "operation": "profile_edit",
                "payload": { "email": "nikola.new@example.com" }
            })
            .to_string(),
            Duration::from_secs(5),
        )
        .await;
        assert_eq!(edit_ok.status, "success");
        assert_eq!(
            edit_ok.data.as_ref().unwrap()["profile"]["authentication"]["authentication_status"],
            "reverification_required"
        );

        // 4. Key rotation keeps encrypted credential decryptable in config_validate
        let rot = process_request_json(
            Arc::clone(&engine),
            &serde_json::json!({
                "protocol_version": "1.0",
                "request_id": "adm-4",
                "operation": "credentials_rotate_key",
                "payload": {}
            })
            .to_string(),
            Duration::from_secs(5),
        )
        .await;
        assert_eq!(rot.status, "success");
        let val = process_request_json(
            Arc::clone(&engine),
            &serde_json::json!({
                "protocol_version": "1.0",
                "request_id": "adm-5",
                "operation": "config_validate",
                "payload": {}
            })
            .to_string(),
            Duration::from_secs(5),
        )
        .await;
        assert_eq!(val.status, "success");
        assert_eq!(val.data.as_ref().unwrap()["valid"], true);
        assert_eq!(val.data.as_ref().unwrap()["encryption_decryptable"], true);

        // 5. Corrupt admin.json and repair via IPC registration_repair
        std::fs::write(&admin_paths.config_path, b"{corrupt").unwrap();
        let rep = process_request_json(
            Arc::clone(&engine),
            &serde_json::json!({
                "protocol_version": "1.0",
                "request_id": "adm-6",
                "operation": "registration_repair",
                "payload": {}
            })
            .to_string(),
            Duration::from_secs(5),
        )
        .await;
        assert_eq!(rep.status, "success");
        assert_eq!(rep.data.as_ref().unwrap()["repaired"], true);

        // 6. Delete profile cleanly
        let del = process_request_json(
            Arc::clone(&engine),
            &serde_json::json!({
                "protocol_version": "1.0",
                "request_id": "adm-7",
                "operation": "profile_delete",
                "payload": { "confirm": true }
            })
            .to_string(),
            Duration::from_secs(5),
        )
        .await;
        assert_eq!(del.status, "success");
        assert!(!admin_paths.config_path.exists());

        let _ = std::fs::remove_dir_all(&tmp);
    }
}

#[cfg(test)]
mod p1_2_ipc_responsiveness_tests {
    use super::*;
    use std::path::PathBuf;
    use storage_manager::StorageUsage;

    #[tokio::test]
    async fn health_liveness_does_not_wait_for_engine_mutex() {
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("..")
            .join("..")
            .join("registry")
            .join("data")
            .join("electronics-tools.json");
        let engine = Arc::new(Mutex::new(
            CuprumEngine::open(&manifest, None, StorageUsage::default()).unwrap(),
        ));
        let unlocked_request = serde_json::json!({
            "protocol_version": PROTOCOL_VERSION,
            "request_id": "health-when-engine-unlocked",
            "operation": "health",
            "payload": {}
        })
        .to_string();
        let unlocked_resp = process_request_json(
            Arc::clone(&engine),
            &unlocked_request,
            Duration::from_secs(5),
        )
        .await;
        assert_eq!(unlocked_resp.status, "success");
        let unlocked_data = unlocked_resp.data.as_ref().unwrap();
        assert_eq!(unlocked_data["responsive"], true);
        assert_eq!(unlocked_data["engine_state"], "sampled");
        assert!(unlocked_data["schema_version"].as_i64().unwrap_or(0) >= 8);
        assert!(unlocked_data.get("architecture").is_some());

        let held_guard = engine.lock().await;
        let request = serde_json::json!({
            "protocol_version": PROTOCOL_VERSION,
            "request_id": "health-while-engine-locked",
            "operation": "health",
            "payload": {}
        })
        .to_string();

        let response = tokio::time::timeout(
            Duration::from_millis(100),
            process_request_json(Arc::clone(&engine), &request, Duration::from_secs(5)),
        )
        .await
        .expect("health liveness must not wait for engine mutex");
        assert_eq!(response.status, "success");
        assert_eq!(response.data.as_ref().unwrap()["responsive"], true);
        assert_eq!(
            response.data.as_ref().unwrap()["engine_state"],
            "not_sampled"
        );
        drop(held_guard);
    }

    #[tokio::test]
    async fn collect_results_returns_persisted_sqlite_provenance() {
        let tmp = std::env::temp_dir().join(format!("cuprum-collect-res-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let db_path = tmp.join("registry.sqlite");
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("..")
            .join("..")
            .join("registry")
            .join("data")
            .join("electronics-tools.json");
        let mut engine_val =
            CuprumEngine::open(&manifest, Some(&db_path), StorageUsage::default()).unwrap();
        let job_id = Uuid::new_v4();
        let prov = result_manager::ExecutionProvenance {
            job_id: job_id.to_string(),
            tool_id: "iverilog".to_string(),
            execution_environment: "local".to_string(),
            container_image: Some("localhost/cuprum-icdesign:latest".to_string()),
            completed_at: jiff::Timestamp::now(),
            exit_code: 0,
            artifacts: Vec::new(),
            measured_consumption: result_manager::MeasuredConsumption {
                peak_ram_mb: None,
                elapsed_seconds: None,
                output_bytes: None,
                measured: false,
            },
            log_path: None,
        };
        engine_val.record_provenance(job_id, prov).unwrap();
        drop(engine_val);

        let reopened = Arc::new(Mutex::new(
            CuprumEngine::open(&manifest, Some(&db_path), StorageUsage::default()).unwrap(),
        ));
        let request = serde_json::json!({
            "protocol_version": PROTOCOL_VERSION,
            "request_id": "collect-persisted",
            "operation": "collect_results",
            "payload": { "job_id": job_id.to_string() }
        })
        .to_string();
        let resp = process_request_json(reopened, &request, Duration::from_secs(5)).await;
        assert_eq!(resp.status, "success");
        let data = resp.data.as_ref().unwrap();
        assert_eq!(data["job_id"], job_id.to_string());
        assert_eq!(data["exit_code"], 0);
        assert_eq!(data["tool_id"], "iverilog");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn list_jobs_returns_sqlite_jobs_even_when_engine_mutex_is_held() {
        let tmp = std::env::temp_dir().join(format!("cuprum-list-jobs-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let db_path = tmp.join("registry.sqlite");
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("..")
            .join("..")
            .join("registry")
            .join("data")
            .join("electronics-tools.json");
        let mut engine_val =
            CuprumEngine::open(&manifest, Some(&db_path), StorageUsage::default()).unwrap();
        let job_id = Uuid::new_v4();
        engine_val
            .scheduler
            .record_analyzed_job(job_id, "devsim", true);
        let engine = Arc::new(Mutex::new(engine_val));

        std::env::set_var("CUPRUM_SQLITE_PATH", &db_path);
        let held_guard = engine.lock().await;
        let request = serde_json::json!({
            "protocol_version": PROTOCOL_VERSION,
            "request_id": "list-while-locked",
            "operation": "list_jobs",
            "payload": {}
        })
        .to_string();
        let resp = tokio::time::timeout(
            Duration::from_millis(200),
            process_request_json(Arc::clone(&engine), &request, Duration::from_secs(5)),
        )
        .await
        .expect("list_jobs must not hang behind locked engine mutex");
        assert_eq!(resp.status, "success");
        let data = resp.data.as_ref().unwrap();
        assert_eq!(data["engine_state"], "not_sampled");
        let jobs = data["jobs"].as_array().unwrap();
        assert!(jobs
            .iter()
            .any(|j| j["job_id"] == job_id.to_string() && j["tool_id"] == "devsim"));
        drop(held_guard);
        std::env::remove_var("CUPRUM_SQLITE_PATH");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn cancel_job_is_terminal_and_prevents_late_completion() {
        let tmp = std::env::temp_dir().join(format!("cuprum-cancel-job-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let db_path = tmp.join("registry.sqlite");
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("..")
            .join("..")
            .join("registry")
            .join("data")
            .join("electronics-tools.json");
        let mut engine_val =
            CuprumEngine::open(&manifest, Some(&db_path), StorageUsage::default()).unwrap();
        let job_id = Uuid::new_v4();
        engine_val
            .scheduler
            .record_analyzed_job(job_id, "iverilog", true);
        engine_val.scheduler.enqueue_confirmed_job(
            job_id,
            "iverilog",
            execution_policy::ExecutionEnvironment::Local,
        );
        engine_val.scheduler.start_job(job_id).unwrap();
        let engine = Arc::new(Mutex::new(engine_val));

        let cancel_req = serde_json::json!({
            "protocol_version": PROTOCOL_VERSION,
            "request_id": "cancel-1",
            "operation": "cancel_job",
            "payload": { "job_id": job_id.to_string() }
        })
        .to_string();
        let cancel_resp =
            process_request_json(Arc::clone(&engine), &cancel_req, Duration::from_secs(5)).await;
        assert_eq!(cancel_resp.status, "success");
        assert_eq!(cancel_resp.data.as_ref().unwrap()["state"], "cancelled");

        let list_req = serde_json::json!({
            "protocol_version": PROTOCOL_VERSION,
            "request_id": "list-1",
            "operation": "list_jobs",
            "payload": {}
        })
        .to_string();
        let list_resp =
            process_request_json(Arc::clone(&engine), &list_req, Duration::from_secs(5)).await;
        assert_eq!(list_resp.status, "success");
        assert!(list_resp.data.as_ref().unwrap()["jobs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|j| j["job_id"] == job_id.to_string() && j["state"] == "cancelled"));

        let complete_req = serde_json::json!({
            "protocol_version": PROTOCOL_VERSION,
            "request_id": "complete-after-cancel",
            "operation": "complete_job",
            "payload": { "job_id": job_id.to_string(), "exit_code": 0 }
        })
        .to_string();
        let complete_resp =
            process_request_json(Arc::clone(&engine), &complete_req, Duration::from_secs(5)).await;
        assert_eq!(complete_resp.status, "error");
        assert_eq!(
            complete_resp.error.as_ref().unwrap().code,
            "SCHEDULER_ERROR"
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn unix_socket_refuses_live_steal_non_socket_and_sets_0600_mode() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = std::env::temp_dir().join(format!("cuprum-sock-sec-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let reg_file = tmp.join("not-a-socket");
        std::fs::write(&reg_file, b"keep-me").unwrap();

        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("..")
            .join("..")
            .join("registry")
            .join("data")
            .join("electronics-tools.json");
        let engine = Arc::new(Mutex::new(
            CuprumEngine::open(&manifest, None, StorageUsage::default()).unwrap(),
        ));
        let (_tx0, rx0) = tokio::sync::watch::channel(false);
        let non_sock_err = serve_unix_socket(&reg_file, Arc::clone(&engine), rx0)
            .await
            .expect_err("non-socket file must not be unlinked");
        assert!(matches!(
            non_sock_err,
            IpcError::Io(ref e) if e.kind() == std::io::ErrorKind::InvalidInput
        ));
        assert_eq!(std::fs::read(&reg_file).unwrap(), b"keep-me");

        let sock_path = tmp.join("cuprum.sock");
        let (tx1, rx1) = tokio::sync::watch::channel(false);
        let sock1 = sock_path.clone();
        let eng1 = Arc::clone(&engine);
        let srv1 = tokio::spawn(async move { serve_unix_socket(&sock1, eng1, rx1).await });

        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while !sock_path.exists() && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(sock_path.exists(), "socket must bind cleanly");
        let mode = std::fs::metadata(&sock_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "socket permissions must be 0600");

        let (_tx2, rx2) = tokio::sync::watch::channel(false);
        let steal_err = serve_unix_socket(&sock_path, Arc::clone(&engine), rx2)
            .await
            .expect_err("second daemon must refuse to steal active socket");
        assert!(matches!(
            steal_err,
            IpcError::Io(ref e) if e.kind() == std::io::ErrorKind::AddrInUse
        ));

        let resp: IpcResponse = {
            use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
            let stream = tokio::net::UnixStream::connect(&sock_path)
                .await
                .expect("original daemon must still accept connections");
            let (reader, mut writer) = stream.into_split();
            let req_line = serde_json::json!({
                "protocol_version": PROTOCOL_VERSION,
                "request_id": "alive-after-steal-attempt",
                "operation": "health",
                "payload": {}
            })
            .to_string()
                + "\n";
            writer.write_all(req_line.as_bytes()).await.unwrap();
            let mut line = String::new();
            BufReader::new(reader).read_line(&mut line).await.unwrap();
            serde_json::from_str(&line).unwrap()
        };
        assert_eq!(resp.status, "success");

        let _ = tx1.send(true);
        let _ = tokio::time::timeout(Duration::from_secs(2), srv1).await;
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn system_shutdown_stops_socket_loop_and_unlinks_socket() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

        let base = std::env::temp_dir().join(format!("cuprum-ipc-sd-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&base).unwrap();
        let sock_path = base.join("cuprum.sock");
        let pid_path = socket_pid_file(&sock_path);
        let reg_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("..")
            .join("..")
            .join("registry")
            .join("data")
            .join("electronics-tools.json");
        let mut engine = CuprumEngine::open(&reg_path, None, StorageUsage::default()).unwrap();
        engine
            .set_workspace_layout(WorkspaceLayoutConfig::from_root(&base), true)
            .unwrap();
        let engine = Arc::new(Mutex::new(engine));
        let (tx, rx) = tokio::sync::watch::channel(false);

        let sock_srv = sock_path.clone();
        let srv_task = tokio::spawn(async move {
            serve_unix_socket_with_shutdown(&sock_srv, engine, rx, Some(tx)).await
        });

        for _ in 0..40 {
            if sock_path.exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(sock_path.exists(), "socket should exist while server runs");
        assert!(pid_path.exists(), "pidfile should exist while server runs");

        let mut stream = tokio::net::UnixStream::connect(&sock_path).await.unwrap();
        let req = serde_json::json!({
            "protocol_version": PROTOCOL_VERSION,
            "request_id": "req-shutdown-unix",
            "operation": "system_shutdown",
            "payload": { "create_backup": false }
        })
        .to_string();
        stream.write_all(req.as_bytes()).await.unwrap();
        stream.write_all(b"\n").await.unwrap();
        stream.flush().await.unwrap();

        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        let resp: IpcResponse = serde_json::from_str(line.trim()).unwrap();
        assert_eq!(resp.status, "success");

        let srv_res = tokio::time::timeout(Duration::from_secs(3), srv_task)
            .await
            .expect("server must terminate after system_shutdown")
            .expect("server task join");
        srv_res.expect("serve_unix_socket_with_shutdown clean Ok");
        assert!(
            !sock_path.exists(),
            "socket inode must be unlinked after clean shutdown"
        );
        assert!(
            !pid_path.exists(),
            "pid file must be removed after clean shutdown"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn p0_3_read_timeout_rejects_stalled_ipc_client_and_clamps_control_ops() {
        use tokio::io::{AsyncBufReadExt, BufReader};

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
        let control_req = IpcRequest {
            protocol_version: PROTOCOL_VERSION.to_string(),
            request_id: "clamp-1".to_string(),
            operation: "health".to_string(),
            payload: serde_json::json!({ "timeout_secs": 3600 }),
            stream: false,
        };
        assert_eq!(
            effective_operation_timeout(&control_req, Duration::from_secs(15)),
            Duration::from_secs(60)
        );

        let (client, server) = tokio::io::duplex(4096);
        let (s_read, s_write) = tokio::io::split(server);
        let srv_task = tokio::spawn(handle_stream_rw_with_limits(
            s_read,
            s_write,
            engine,
            None,
            Duration::from_millis(80),
        ));
        let (c_read, _c_write) = tokio::io::split(client);
        let mut lines = BufReader::new(c_read).lines();
        let line = lines.next_line().await.unwrap().unwrap();
        let resp: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(resp["status"], "error");
        assert_eq!(resp["error"]["code"], "IPC_READ_TIMEOUT");
        srv_task.await.unwrap();
    }
}
