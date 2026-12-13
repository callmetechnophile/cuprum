//! Versioned JSON IPC server for Rust core <-> Python API communication.
//!
//! Target socket path inside Debian WSL2: `/run/cuprum/cuprum.sock`.

use cuprum_core::{CoreError, CuprumEngine};
use execution_policy::{ExecutionConfirmation, ExecutionEnvironment};
use scheduler_engine::HybridWorkflowGraph;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Duration;
use thiserror::Error;
use tokio::sync::Mutex;
use uuid::Uuid;
use workload_analyzer::WorkloadMetadata;

pub const PROTOCOL_VERSION: &str = "1.0";
pub const DEFAULT_SOCKET_PATH: &str = "/run/cuprum/cuprum.sock";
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
pub struct ProgressEvent {
    pub protocol_version: String,
    pub request_id: String,
    pub event: String,
    pub job_id: Uuid,
    pub progress_percent: u8,
    pub message: String,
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
            return IpcResponse::failure("unknown", "INVALID_JSON", format!("Malformed JSON request: {e}"));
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

async fn dispatch_operation(engine: Arc<Mutex<CuprumEngine>>, req: IpcRequest) -> IpcResponse {
    let req_id = req.request_id.clone();
    let mut guard = engine.lock().await;

    match req.operation.as_str() {
        "health" => IpcResponse::success(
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
        "export_registry_json" => match guard.export_registry_json() {
            Ok(raw) => IpcResponse::success(req_id, serde_json::json!({ "registry_json": raw })),
            Err(e) => map_core_error(req_id, e),
        },
        "inspect_environment" => {
            let snap = guard.inspect_environment();
            IpcResponse::success(req_id, serde_json::to_value(snap).unwrap_or_default())
        }
        "storage_status" => {
            let status = guard.storage_status();
            IpcResponse::success(req_id, serde_json::to_value(status).unwrap_or_default())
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
        "confirm_execution" => {
            let job_id_str = req.payload.get("job_id").and_then(|v| v.as_str()).unwrap_or("");
            let Ok(job_id) = Uuid::parse_str(job_id_str) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Invalid `job_id` UUID");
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
        "job_status" => {
            let job_id_str = req.payload.get("job_id").and_then(|v| v.as_str()).unwrap_or("");
            let Ok(job_id) = Uuid::parse_str(job_id_str) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Invalid `job_id` UUID");
            };
            match guard.job_status(job_id) {
                Ok(job) => IpcResponse::success(req_id, serde_json::to_value(job).unwrap_or_default()),
                Err(e) => map_core_error(req_id, e),
            }
        }
        "cancel_job" => {
            let job_id_str = req.payload.get("job_id").and_then(|v| v.as_str()).unwrap_or("");
            let Ok(job_id) = Uuid::parse_str(job_id_str) else {
                return IpcResponse::failure(req_id, "INVALID_PAYLOAD", "Invalid `job_id` UUID");
            };
            match guard.cancel_job(job_id) {
                Ok(job) => IpcResponse::success(req_id, serde_json::to_value(job).unwrap_or_default()),
                Err(e) => map_core_error(req_id, e),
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
        CoreError::Storage(_) => "STORAGE_BUDGET_ERROR",
        CoreError::Policy(_) => "POLICY_REJECTED",
        CoreError::Scheduler(_) => "SCHEDULER_ERROR",
        CoreError::Security(_) => "SECURITY_ERROR",
        CoreError::PendingDecisionNotFound(_) => "PENDING_DECISION_NOT_FOUND",
    };
    IpcResponse::failure(request_id, code, err.to_string())
}

#[cfg(unix)]
pub async fn serve_unix_socket(
    socket_path: &std::path::Path,
    engine: Arc<Mutex<CuprumEngine>>,
    mut shutdown_rx: tokio::sync::watch::Receiver<bool>,
) -> Result<(), IpcError> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::UnixListener;

    if let Some(parent) = socket_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if socket_path.exists() {
        std::fs::remove_file(socket_path)?;
    }
    let listener = UnixListener::bind(socket_path)?;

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
                    let (reader, mut writer) = stream.into_split();
                    let mut lines = BufReader::new(reader).lines();
                    while let Ok(Some(line)) = lines.next_line().await {
                        let resp = process_request_json(
                            Arc::clone(&engine_cloned),
                            &line,
                            Duration::from_millis(DEFAULT_REQUEST_TIMEOUT_MS),
                        ).await;
                        if let Ok(encoded) = serde_json::to_string(&resp) {
                            let _ = writer.write_all(encoded.as_bytes()).await;
                            let _ = writer.write_all(b"\n").await;
                        }
                    }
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
        let engine = CuprumEngine::open(
            &p,
            None,
            StorageUsage {
                podman_cache_bytes: 0,
                package_cache_bytes: 0,
                staging_bytes: 0,
                user_projects_bytes: 0,
                simulation_results_bytes: 0,
            },
        )
        .unwrap();
        Arc::new(Mutex::new(engine))
    }

    #[tokio::test]
    async fn validates_protocol_version_and_handles_analyze_confirm_cancel() {
        let engine = test_engine();
        let bad_ver = serde_json::json!({
            "protocol_version": "0.9",
            "request_id": "req-1",
            "operation": "health",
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
            "payload": {
                "tool_id": "devsim",
                "input_file_size_mb": 25.0
            }
        })
        .to_string();
        let analyze_resp =
            process_request_json(Arc::clone(&engine), &analyze, Duration::from_secs(2)).await;
        assert_eq!(analyze_resp.status, "success");
        let data = analyze_resp.data.unwrap();
        let job_id = data["routing"]["job_id"].as_str().unwrap().to_string();
        assert_eq!(data["routing"]["user_confirmation_required"], true);
        assert_eq!(data["routing"]["execution_started"], false);

        let confirm = serde_json::json!({
            "protocol_version": "1.0",
            "request_id": "req-3",
            "operation": "confirm_execution",
            "payload": {
                "job_id": job_id,
                "selected_environment": "local",
                "confirmed_by_user": true,
                "allow_fallback": false
            }
        })
        .to_string();
        let confirm_resp =
            process_request_json(Arc::clone(&engine), &confirm, Duration::from_secs(2)).await;
        assert_eq!(confirm_resp.status, "success");
        assert_eq!(confirm_resp.data.unwrap()["state"], "queued");
    }
}
