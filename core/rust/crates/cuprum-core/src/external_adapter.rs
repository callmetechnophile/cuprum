//! Versioned JSON Rust -> Python External Service Adapter Bridge.
//!
//! Enforces strict architectural separation:
//! Rust validates request -> enforces authorization & policy -> builds adapter request ->
//! invokes Python adapter ONLY for external Google OAuth/Drive/Colab API calls ->
//! controls retry policy (idempotent operations only) -> validates response ->
//! updates authoritative SQLite state and records redacted activity events.

use crate::drive::ensure_no_secret_fields;
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;
use thiserror::Error;
use uuid::Uuid;

const MAX_ADAPTER_CAPTURE_BYTES: usize = 8 * 1024 * 1024;

#[cfg(unix)]
fn kill_adapter_process_tree(pid: u32) {
    let pgid = format!("-{pid}");
    let _ = Command::new("kill").args(["-KILL", "--", &pgid]).status();
    let _ = Command::new("kill")
        .args(["-KILL", &pid.to_string()])
        .status();
}

#[cfg(windows)]
fn kill_adapter_process_tree(pid: u32) {
    let _ = Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

fn spawn_adapter_reader<R: Read + Send + 'static>(
    pipe: Option<R>,
) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let Some(mut reader) = pipe else {
            return Vec::new();
        };
        let mut buf = Vec::new();
        let mut limited = reader.by_ref().take(MAX_ADAPTER_CAPTURE_BYTES as u64);
        let _ = limited.read_to_end(&mut buf);
        let mut sink = [0u8; 4096];
        while let Ok(n) = reader.read(&mut sink) {
            if n == 0 {
                break;
            }
        }
        buf
    })
}

pub const ADAPTER_PROTOCOL_VERSION: &str = "1.0";

#[derive(Debug, Error)]
pub enum ExternalAdapterError {
    #[error("external adapter `{0}` is unavailable: {1}")]
    Unavailable(String, String),
    #[error("external adapter request `{0}` timed out after {1:?}")]
    Timeout(String, Duration),
    #[error("external adapter security violation: {0}")]
    SecurityViolation(String),
    #[error("external adapter returned invalid response: {0}")]
    InvalidResponse(String),
    #[error("external adapter operation `{code}` failed: {message}")]
    RemoteError {
        code: String,
        message: String,
        retryable: bool,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExternalAdapterRequest {
    pub protocol_version: String,
    pub request_id: String,
    pub service: String,   // "google_oauth" | "google_drive" | "google_colab"
    pub operation: String, // e.g., "validate_folder", "sync_bidirectional", "execute_script"
    pub idempotent: bool,
    pub payload: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExternalAdapterErrorBody {
    pub code: String,
    pub message: String,
    #[serde(default)]
    pub retryable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExternalAdapterResponse {
    pub protocol_version: String,
    pub request_id: String,
    pub status: String, // "success" | "error"
    #[serde(default)]
    pub data: serde_json::Value,
    #[serde(default)]
    pub error: Option<ExternalAdapterErrorBody>,
}

pub trait ExternalAdapterBridge: Send + Sync {
    fn invoke(
        &self,
        request: &ExternalAdapterRequest,
        timeout: Duration,
    ) -> Result<ExternalAdapterResponse, ExternalAdapterError>;
}

/// Invokes `adapters/external_adapter.py` using clean process stdio without shell strings.
pub struct SubprocessPythonAdapter {
    pub repo_root: PathBuf,
    pub python_bin: PathBuf,
}

impl SubprocessPythonAdapter {
    pub fn discover(repo_root: &Path) -> Self {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Some(explicit) = std::env::var_os("CUPRUM_PYTHON").filter(|v| !v.is_empty()) {
            candidates.push(PathBuf::from(explicit));
        }
        if !cfg!(windows) {
            candidates.push(PathBuf::from("/opt/cuprum/venv/bin/python"));
            candidates.push(PathBuf::from("python3"));
        } else {
            candidates.push(PathBuf::from(r"D:\conda\envs\quantum-lab\python.exe"));
            candidates.push(PathBuf::from("python"));
        }
        let chosen = candidates
            .into_iter()
            .find(|p| {
                let s = p.display().to_string();
                !s.contains("WindowsApps")
                    && Command::new(p)
                        .arg("--version")
                        .output()
                        .map(|o| o.status.success())
                        .unwrap_or(false)
            })
            .unwrap_or_else(|| PathBuf::from(if cfg!(windows) { "python" } else { "python3" }));
        Self {
            repo_root: repo_root.to_path_buf(),
            python_bin: chosen,
        }
    }

    pub fn adapter_script_path(&self) -> PathBuf {
        self.repo_root.join("adapters").join("external_adapter.py")
    }
}

impl ExternalAdapterBridge for SubprocessPythonAdapter {
    fn invoke(
        &self,
        request: &ExternalAdapterRequest,
        timeout: Duration,
    ) -> Result<ExternalAdapterResponse, ExternalAdapterError> {
        let script = self.adapter_script_path();
        if !script.exists() {
            return Err(ExternalAdapterError::Unavailable(
                "external_adapter.py".to_string(),
                format!(
                    "Missing Python external adapter entrypoint at `{}`",
                    script.display()
                ),
            ));
        }

        let py_path = format!(
            "{}{}{}",
            self.repo_root.join("interfaces").join("python").display(),
            if cfg!(windows) { ";" } else { ":" },
            self.repo_root.display()
        );

        let mut cmd = Command::new(&self.python_bin);
        cmd.arg(&script)
            .current_dir(&self.repo_root)
            .env("PYTHONPATH", py_path)
            .env("CUPRUM_HOME", &self.repo_root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }

        let mut child = cmd.spawn().map_err(|e| {
            ExternalAdapterError::Unavailable(self.python_bin.display().to_string(), e.to_string())
        })?;
        let pid = child.id();

        let serialized = serde_json::to_string(request)
            .map_err(|e| ExternalAdapterError::InvalidResponse(e.to_string()))?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(serialized.as_bytes());
            let _ = stdin.write_all(b"\n");
        }

        let out_handle = spawn_adapter_reader(child.stdout.take());
        let err_handle = spawn_adapter_reader(child.stderr.take());

        let deadline = std::time::Instant::now() + timeout;
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    let stdout_bytes = out_handle.join().unwrap_or_default();
                    let stderr_bytes = err_handle.join().unwrap_or_default();
                    let stdout_raw = String::from_utf8_lossy(&stdout_bytes).trim().to_string();
                    if stdout_raw.is_empty() {
                        let stderr_raw = String::from_utf8_lossy(&stderr_bytes).trim().to_string();
                        return Err(ExternalAdapterError::InvalidResponse(format!(
                            "Empty adapter output (exit {:?}): {stderr_raw}",
                            status.code()
                        )));
                    }
                    let parsed: ExternalAdapterResponse = serde_json::from_str(&stdout_raw)
                        .map_err(|e| {
                            ExternalAdapterError::InvalidResponse(format!(
                                "Malformed JSON response: {e}"
                            ))
                        })?;
                    return Ok(parsed);
                }
                Ok(None) => {
                    if std::time::Instant::now() >= deadline {
                        kill_adapter_process_tree(pid);
                        let _ = child.kill();
                        let _ = child.wait();
                        let _ = out_handle.join();
                        let _ = err_handle.join();
                        return Err(ExternalAdapterError::Timeout(
                            request.operation.clone(),
                            timeout,
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(15));
                }
                Err(e) => {
                    kill_adapter_process_tree(pid);
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = out_handle.join();
                    let _ = err_handle.join();
                    return Err(ExternalAdapterError::Unavailable(
                        "python_adapter".to_string(),
                        e.to_string(),
                    ));
                }
            }
        }
    }
}

pub fn validate_adapter_response(
    req: &ExternalAdapterRequest,
    resp: &ExternalAdapterResponse,
) -> Result<(), ExternalAdapterError> {
    if resp.protocol_version != ADAPTER_PROTOCOL_VERSION {
        return Err(ExternalAdapterError::InvalidResponse(format!(
            "Protocol version mismatch: expected `{ADAPTER_PROTOCOL_VERSION}`, got `{}`",
            resp.protocol_version
        )));
    }
    if resp.request_id != req.request_id {
        return Err(ExternalAdapterError::InvalidResponse(format!(
            "Request ID mismatch: expected `{}`, got `{}`",
            req.request_id, resp.request_id
        )));
    }
    ensure_no_secret_fields(&resp.data).map_err(|e| {
        ExternalAdapterError::SecurityViolation(format!(
            "External adapter leaked secret field across JSON boundary: {e}"
        ))
    })?;
    Ok(())
}

/// Checks if a service/operation pair is permitted under the strict Python external-service boundary.
pub fn is_permitted_external_operation(service: &str, operation: &str) -> bool {
    match service {
        "google_oauth" => matches!(
            operation,
            "build_auth_url" | "authenticate" | "refresh" | "revoke" | "account_status"
        ),
        "google_drive" => matches!(
            operation,
            "open_picker"
                | "validate_folder"
                | "initialize_folder"
                | "sync_bidirectional"
                | "list_files"
        ),
        "google_colab" => matches!(
            operation,
            "detect_cli"
                | "discover_capabilities"
                | "authenticate"
                | "list_sessions"
                | "create_session"
                | "upload_file"
                | "download_file"
                | "execute_script"
                | "execute_notebook"
                | "list_remote_files"
                | "get_job_logs"
                | "stop_session"
        ),
        _ => false,
    }
}

/// Rust-controlled retry dispatcher: retries idempotent external ops ONLY; never blind-retries non-idempotent ops.
pub fn invoke_with_rust_retry_policy(
    bridge: &dyn ExternalAdapterBridge,
    service: &str,
    operation: &str,
    idempotent: bool,
    payload: serde_json::Value,
    timeout: Duration,
    max_retries: usize,
) -> Result<ExternalAdapterResponse, ExternalAdapterError> {
    if !is_permitted_external_operation(service, operation) {
        return Err(ExternalAdapterError::SecurityViolation(format!(
            "Operation `{service}.{operation}` is outside the permitted external API adapter boundary."
        )));
    }

    ensure_no_secret_fields(&payload).map_err(|e| {
        ExternalAdapterError::SecurityViolation(format!("Secret fields rejected in request: {e}"))
    })?;

    let req = ExternalAdapterRequest {
        protocol_version: ADAPTER_PROTOCOL_VERSION.to_string(),
        request_id: Uuid::new_v4().to_string(),
        service: service.to_string(),
        operation: operation.to_string(),
        idempotent,
        payload,
    };

    let attempts = if idempotent { max_retries.max(1) } else { 1 };
    let mut last_err: Option<ExternalAdapterError> = None;

    for attempt in 1..=attempts {
        match bridge.invoke(&req, timeout) {
            Ok(resp) => {
                validate_adapter_response(&req, &resp)?;
                if resp.status == "success" {
                    return Ok(resp);
                }
                let err_body = resp.error.unwrap_or(ExternalAdapterErrorBody {
                    code: "ADAPTER_ERROR".to_string(),
                    message: "Unknown external adapter failure".to_string(),
                    retryable: false,
                });
                let err = ExternalAdapterError::RemoteError {
                    code: err_body.code,
                    message: err_body.message,
                    retryable: err_body.retryable,
                };
                if idempotent && err_body.retryable && attempt < attempts {
                    last_err = Some(err);
                    continue;
                }
                return Err(err);
            }
            Err(err) => {
                let retryable = matches!(err, ExternalAdapterError::Timeout(_, _));
                if idempotent && retryable && attempt < attempts {
                    last_err = Some(err);
                    continue;
                }
                return Err(err);
            }
        }
    }

    Err(
        last_err.unwrap_or_else(|| ExternalAdapterError::RemoteError {
            code: "RETRY_EXHAUSTED".to_string(),
            message: "External adapter retry budget exhausted".to_string(),
            retryable: false,
        }),
    )
}
