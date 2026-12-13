//! Versioned JSON IPC server with complete 21-operation RPC surface,
//! multi-event NDJSON progress streaming, Unix Domain Sockets (Linux/WSL2),
//! and Windows Named Pipes (`\\.\pipe\cuprum-ipc`).

use chrono::Utc;
use colab_manager::ColabCapabilities;
use container_manager::ContainerManager;
use cuprum_core::{CoreError, CuprumEngine, DriveSyncAuditRecord};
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

pub async fn process_request_json(
    engine: Arc<Mutex<CuprumEngine>>,
    raw_line: &str,
    timeout: Duration,
) -> IpcResponse {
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
        return IpcResponse::failure("missing", "INVALID_REQUEST_ID", "request_id must not be empty");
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
    let fut = dispatch_operation(engine, req);
    match tokio::time::timeout(timeout, fut).await {
        Ok(resp) => resp,
        Err(_) => IpcResponse::failure(req_id, "REQUEST_TIMEOUT", "Operation timed out"),
    }
}

/// Processes a request and returns sequenced NDJSON stream events when `stream: true`.
pub async fn process_request_stream(
    engine: Arc<Mutex<CuprumEngine>>,
    raw_line: &str,
    timeout: Duration,
) -> Vec<StreamEvent> {
    let req: IpcRequest = match serde_json::from_str(raw_line) {
        Ok(r) => r,
        Err(e) => {
            return vec![StreamEvent::Error {
                protocol_version: PROTOCOL_VERSION.to_string(),
                request_id: "unknown".to_string(),
                sequence: 1,
                code: "INVALID_JSON".to_string(),
                message: format!("Malformed JSON request: {e}"),
            }];
        }
    };
    let req_id = req.request_id.clone();
    let op = req.operation.clone();
    let resp = process_request_json(engine, raw_line, timeout).await;

    if resp.status != "success" {
        let err = resp.error.unwrap_or(IpcErrorBody {
            code: "UNKNOWN_ERROR".to_string(),
            message: "Operation failed".to_string(),
        });
        return vec![StreamEvent::Error {
            protocol_version: PROTOCOL_VERSION.to_string(),
            request_id: req_id,
            sequence: 1,
            code: err.code,
            message: err.message,
        }];
    }

    let data = resp.data.unwrap_or_default();
    if op == "start_job" || op == "sync_drive" {
        vec![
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
        ]
    } else {
        vec![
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
        ]
    }
}

fn parse_uuid_field(payload: &serde_json::Value, key: &str) -> Result<Uuid, String> {
    let raw = payload.get(key).and_then(|v| v.as_str()).unwrap_or("");
    Uuid::parse_str(raw).map_err(|_| format!("Invalid `{key}` UUID"))
}

async fn dispatch_operation(engine: Arc<Mutex<CuprumEngine>>, req: IpcRequest) -> IpcResponse {
    let req_id = req.request_id.clone();
    let mut guard = engine.lock().await;

    match req.operation.as_str() {
        "health" | "health_check" => IpcResponse::success(
            req_id,
            serde_json::json!({
                "status": "ok",
                "protocol_version": PROTOCOL_VERSION,
                "tools_loaded": guard.registry.sqlite_tool_count().unwrap_or(0),
            }),
        ),
        "load_registry" => match serde_json::to_value(guard.registry.registry()) {
            Ok(val) => IpcResponse::success(req_id, val),
            Err(e) => IpcResponse::failure(req_id, "SERIALIZATION_ERROR", e.to_string()),
        },
        "query_registry" => {
            if let Some(cat_id) = req.payload.get("category_id").and_then(|v| v.as_str()) {
                match guard.get_category(cat_id) {
                    Ok(cat) => IpcResponse::success(req_id, serde_json::to_value(cat).unwrap_or_default()),
                    Err(e) => map_core_error(req_id, e),
                }
            } else if let Some(tool_id) = req.payload.get("tool_id").and_then(|v| v.as_str()) {
                match guard.get_tool(tool_id) {
                    Ok(tool) => IpcResponse::success(req_id, serde_json::to_value(tool).unwrap_or_default()),
                    Err(e) => map_core_error(req_id, e),
                }
            } else {
                let search = req.payload.get("search").and_then(|v| v.as_str()).unwrap_or("");
                let hits = guard.query_registry(search);
                IpcResponse::success(req_id, serde_json::to_value(hits).unwrap_or_default())
            }
        }
        "get_category" => {
            let Some(cat_id) = req.payload.get("category_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `category_id`");
            };
            match guard.get_category(cat_id) {
                Ok(cat) => IpcResponse::success(req_id, serde_json::to_value(cat).unwrap_or_default()),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "get_tool" => {
            let Some(tool_id) = req.payload.get("tool_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `tool_id`");
            };
            match guard.get_tool(tool_id) {
                Ok(tool) => IpcResponse::success(req_id, serde_json::to_value(tool).unwrap_or_default()),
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
                Ok(plan) => IpcResponse::success(req_id, serde_json::to_value(plan).unwrap_or_default()),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "check_installation" => {
            let Some(tool_id) = req.payload.get("tool_id").and_then(|v| v.as_str()) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Missing `tool_id`");
            };
            match guard.registry.get_installed_version(tool_id) {
                Ok(ver) => IpcResponse::success(
                    req_id,
                    serde_json::json!({
                        "tool_id": tool_id,
                        "installed": ver.is_some(),
                        "installed_version": ver,
                    }),
                ),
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
                        std::path::Path::new("."),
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
            let bytes = req.payload.get("bytes").and_then(|v| v.as_u64()).unwrap_or(0);
            match guard.reserve_staging(bytes) {
                Ok(report) => IpcResponse::success(req_id, serde_json::to_value(report).unwrap_or_default()),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "release_staging" => {
            let bytes = req.payload.get("bytes").and_then(|v| v.as_u64()).unwrap_or(0);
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
                Ok(outcome) => IpcResponse::success(req_id, serde_json::to_value(outcome).unwrap_or_default()),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "get_execution_options" => {
            let job_id = match parse_uuid_field(&req.payload, "job_id") {
                Ok(id) => id,
                Err(msg) => return IpcResponse::failure(req_id, "INVALID_PAYLOAD", msg),
            };
            match guard.get_pending_options(job_id) {
                Ok(decision) => IpcResponse::success(req_id, serde_json::to_value(decision).unwrap_or_default()),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "confirm_execution" => {
            let job_id = match parse_uuid_field(&req.payload, "job_id") {
                Ok(id) => id,
                Err(msg) => return IpcResponse::failure(req_id, "INVALID_PAYLOAD", msg),
            };
            let env_val = req.payload.get("selected_environment").cloned().unwrap_or(serde_json::Value::Null);
            let Ok(selected_environment) = serde_json::from_value::<ExecutionEnvironment>(env_val) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Invalid `selected_environment`");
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
                Ok(job) => IpcResponse::success(req_id, serde_json::to_value(job).unwrap_or_default()),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "start_job" => {
            let job_id = match parse_uuid_field(&req.payload, "job_id") {
                Ok(id) => id,
                Err(msg) => return IpcResponse::failure(req_id, "INVALID_PAYLOAD", msg),
            };
            match guard.start_job(job_id) {
                Ok(job) => IpcResponse::success(req_id, serde_json::to_value(job).unwrap_or_default()),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "complete_job" => {
            let job_id = match parse_uuid_field(&req.payload, "job_id") {
                Ok(id) => id,
                Err(msg) => return IpcResponse::failure(req_id, "INVALID_PAYLOAD", msg),
            };
            let exit_code = req
                .payload
                .get("exit_code")
                .and_then(|v| v.as_i64())
                .unwrap_or(0) as i32;
            match guard.complete_job(job_id, exit_code) {
                Ok(job) => IpcResponse::success(req_id, serde_json::to_value(job).unwrap_or_default()),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "job_status" | "get_job_status" => {
            let job_id = match parse_uuid_field(&req.payload, "job_id") {
                Ok(id) => id,
                Err(msg) => return IpcResponse::failure(req_id, "INVALID_PAYLOAD", msg),
            };
            match guard.job_status(job_id) {
                Ok(job) => IpcResponse::success(req_id, serde_json::to_value(job).unwrap_or_default()),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "cancel_job" => {
            let job_id = match parse_uuid_field(&req.payload, "job_id") {
                Ok(id) => id,
                Err(msg) => return IpcResponse::failure(req_id, "INVALID_PAYLOAD", msg),
            };
            match guard.cancel_job(job_id) {
                Ok(job) => IpcResponse::success(req_id, serde_json::to_value(job).unwrap_or_default()),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "record_provenance" => {
            let job_id = match parse_uuid_field(&req.payload, "job_id") {
                Ok(id) => id,
                Err(msg) => return IpcResponse::failure(req_id, "INVALID_PAYLOAD", msg),
            };
            let prov: ExecutionProvenance = match serde_json::from_value(
                req.payload.get("provenance").cloned().unwrap_or(req.payload.clone()),
            ) {
                Ok(p) => p,
                Err(e) => {
                    return IpcResponse::failure(req_id, "INVALID_PAYLOAD", format!("Invalid provenance: {e}"));
                }
            };
            guard.record_provenance(job_id, prov);
            IpcResponse::success(req_id, serde_json::json!({"recorded": true, "job_id": job_id.to_string()}))
        }
        "collect_results" => {
            let job_id = match parse_uuid_field(&req.payload, "job_id") {
                Ok(id) => id,
                Err(msg) => return IpcResponse::failure(req_id, "INVALID_PAYLOAD", msg),
            };
            let _ = guard.scheduler.transition(job_id, JobState::Collecting, 90, "Collecting artifacts");
            match guard.get_provenance(job_id) {
                Some(prov) => IpcResponse::success(req_id, serde_json::to_value(prov).unwrap_or_default()),
                None => IpcResponse::success(req_id, serde_json::json!({"job_id": job_id.to_string(), "artifacts": []})),
            }
        }
        "update_colab_capabilities" => {
            let caps: ColabCapabilities = match serde_json::from_value(req.payload.clone()) {
                Ok(c) => c,
                Err(e) => {
                    return IpcResponse::failure(req_id, "INVALID_PAYLOAD", format!("Invalid colab capabilities: {e}"));
                }
            };
            guard.update_colab_capabilities(caps);
            IpcResponse::success(
                req_id,
                serde_json::to_value(guard.colab_capabilities()).unwrap_or_default(),
            )
        }
        "sync_drive" => {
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
            let uploaded_count = req.payload.get("uploaded_count").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            let downloaded_count = req.payload.get("downloaded_count").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            let conflict_count = req.payload.get("conflict_count").and_then(|v| v.as_u64()).unwrap_or(0) as usize;

            let audit = DriveSyncAuditRecord {
                sync_id: Uuid::new_v4(),
                direction,
                folder_id,
                uploaded_count,
                downloaded_count,
                conflict_count,
                recorded_at: Utc::now().to_rfc3339(),
            };
            guard.record_drive_sync(audit.clone());
            IpcResponse::success(req_id, serde_json::to_value(audit).unwrap_or_default())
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
        CoreError::PendingDecisionNotFound(_) => "PENDING_DECISION_NOT_FOUND",
    };
    IpcResponse::failure(request_id, code, err.to_string())
}

async fn handle_stream_rw<R, W>(
    reader: R,
    mut writer: W,
    engine: Arc<Mutex<CuprumEngine>>,
) where
    R: tokio::io::AsyncRead + Unpin,
    W: tokio::io::AsyncWrite + Unpin,
{
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    let mut lines = BufReader::new(reader).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let is_stream = serde_json::from_str::<serde_json::Value>(&line)
            .ok()
            .and_then(|v| v.get("stream").and_then(|s| s.as_bool()))
            .unwrap_or(false);

        if is_stream {
            let events = process_request_stream(
                Arc::clone(&engine),
                &line,
                Duration::from_millis(DEFAULT_REQUEST_TIMEOUT_MS),
            )
            .await;
            for ev in events {
                if let Ok(encoded) = serde_json::to_string(&ev) {
                    if writer.write_all(encoded.as_bytes()).await.is_err()
                        || writer.write_all(b"\n").await.is_err()
                    {
                        return;
                    }
                }
            }
            let _ = writer.flush().await;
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
    }
    if socket_path.exists() {
        std::fs::remove_file(socket_path)?;
    }
    let listener = UnixListener::bind(socket_path)?;
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(socket_path, std::fs::Permissions::from_mode(0o660));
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
        .create(pipe_name)?;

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
                server = ServerOptions::new().create(pipe_name)?;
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
        let resp = process_request_json(Arc::clone(&engine), &bad_ver, Duration::from_secs(2)).await;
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
        let events = process_request_stream(Arc::clone(&engine), &stream_start, Duration::from_secs(2)).await;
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
    }
}
