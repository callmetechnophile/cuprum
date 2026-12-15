//! Pure-Rust localhost-only HTTP/1.1 registration server (default `127.0.0.1:5204`)
//! providing browser-based first-run Cuprum configuration, strict CSRF/Origin/Host/TTL/size/rate
//! enforcement, OS-keystore AES-256-GCM encryption of API keys, atomic local `admin.json` persistence,
//! and privacy-filtered Google Drive sync.

pub mod external_ops;
pub mod security;

use base64::Engine as _;
use cuprum_core::admin_config::{
    check_username_uniqueness, parse_drive_folder_url, redact_admin_config_for_display,
    save_sanitized_profile_logo, validate_date_of_birth, validate_email, validate_full_name,
    validate_google_api_key, validate_oauth_client_id, validate_picker_project_number,
    validate_username, AdminAppearance, AdminApplicationMeta, AdminAuthentication, AdminConfig,
    AdminDriveFolder, AdminGoogleConfig, AdminProfile, AdminRegistrationMeta, AdminStorageSection,
    LogoImageFormat, ADMIN_SCHEMA_VERSION, DOB_PRIVACY_EXPLANATION, MAX_LOGO_UPLOAD_BYTES,
};
use cuprum_core::CuprumEngine;
use jiff::Timestamp;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use thiserror::Error;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{watch, Mutex};
use uuid::Uuid;

pub use external_ops::{
    GoogleConfigTestResult, RegistrationExternalOps, SubprocessRegistrationExternalOps,
    VerifiedDriveFolder, VerifiedOAuthSession,
};
use security::{
    max_body_bytes_for_path, security_response_headers, HttpReject, RegistrationSecurityState,
    DEFAULT_MAX_LOGO_HTTP_BODY_BYTES, DEFAULT_RATE_LIMIT_MAX_REQUESTS,
    DEFAULT_RATE_LIMIT_WINDOW_SECS,
};

pub const DEFAULT_REGISTRATION_HOST: &str = "127.0.0.1";
pub const DEFAULT_REGISTRATION_PORT: u16 = 5204;

const INDEX_HTML: &str = include_str!("../assets/index.html");
const APP_CSS: &str = include_str!("../assets/app.css");
const APP_JS: &str = include_str!("../assets/app.js");
const ICON_PNG: &[u8] = include_bytes!("../../../../../icon.png");

#[derive(Debug, Error)]
pub enum RegistrationError {
    #[error("refusing to bind registration server to non-loopback host `{0}`; only `127.0.0.1` is permitted")]
    NonLoopbackHostRejected(String),
    #[error("port {host}:{port} is already in use; Cuprum refuses to silently select another port. Stop the conflicting process or free port {port} and retry")]
    PortConflict { host: String, port: u16 },
    #[error("failed to bind registration server to {host}:{port}: {source}")]
    BindFailed {
        host: String,
        port: u16,
        #[source]
        source: std::io::Error,
    },
    #[error("registration cancelled by user")]
    Cancelled,
    #[error("registration session expired")]
    SessionExpired,
    #[error("I/O error in registration server: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone)]
pub struct RegistrationServerConfig {
    pub host: String,
    pub port: u16,
    pub open_browser: bool,
    pub session_ttl: Duration,
    pub rate_limit_max: usize,
    pub rate_limit_window: Duration,
    pub environment: String,
}

impl Default for RegistrationServerConfig {
    fn default() -> Self {
        Self {
            host: DEFAULT_REGISTRATION_HOST.to_string(),
            port: DEFAULT_REGISTRATION_PORT,
            open_browser: true,
            session_ttl: Duration::from_secs(15 * 60),
            rate_limit_max: DEFAULT_RATE_LIMIT_MAX_REQUESTS,
            rate_limit_window: Duration::from_secs(DEFAULT_RATE_LIMIT_WINDOW_SECS),
            environment: "prod".to_string(),
        }
    }
}

#[derive(Debug, Clone)]
pub enum RegistrationOutcome {
    Completed(AdminConfig),
    SavedPendingSync(AdminConfig),
    Cancelled,
}

#[derive(Debug, Clone)]
struct StagedLogo {
    relative_path: String,
    absolute_path: PathBuf,
    format: LogoImageFormat,
}

struct RegistrationSessionRuntime {
    security: RegistrationSecurityState,
    environment: String,
    oauth: Option<VerifiedOAuthSession>,
    verified_folder: Option<VerifiedDriveFolder>,
    staged_logo: Option<StagedLogo>,
    outcome: Option<RegistrationOutcome>,
}

pub struct BoundRegistrationServer {
    pub local_addr: SocketAddr,
    pub csrf_token: String,
    pub session_id: String,
    listener: TcpListener,
    engine: Arc<Mutex<CuprumEngine>>,
    runtime: Arc<Mutex<RegistrationSessionRuntime>>,
    external_ops: Arc<dyn RegistrationExternalOps>,
    shutdown_tx: watch::Sender<bool>,
    shutdown_rx: watch::Receiver<bool>,
}

/// Strictly binds Exclusively to `127.0.0.1` (`port`, default `5204`) with NO `SO_REUSEPORT`
/// and NO silent port fallback.
pub fn bind_registration_listener(host: &str, port: u16) -> Result<TcpListener, RegistrationError> {
    if host.trim() != DEFAULT_REGISTRATION_HOST {
        return Err(RegistrationError::NonLoopbackHostRejected(host.to_string()));
    }
    let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port);
    let std_listener = match std::net::TcpListener::bind(addr) {
        Ok(l) => l,
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
            return Err(RegistrationError::PortConflict {
                host: host.to_string(),
                port,
            });
        }
        Err(e) => {
            return Err(RegistrationError::BindFailed {
                host: host.to_string(),
                port,
                source: e,
            });
        }
    };
    std_listener.set_nonblocking(true)?;
    Ok(TcpListener::from_std(std_listener)?)
}

pub fn prepare_registration_server(
    engine: Arc<Mutex<CuprumEngine>>,
    config: &RegistrationServerConfig,
    external_ops: Arc<dyn RegistrationExternalOps>,
) -> Result<BoundRegistrationServer, RegistrationError> {
    let listener = bind_registration_listener(&config.host, config.port)?;
    let local_addr = listener.local_addr()?;
    let security = RegistrationSecurityState::new(
        local_addr.port(),
        config.session_ttl,
        config.rate_limit_max,
        config.rate_limit_window,
    );
    let csrf_token = security.csrf_token.clone();
    let session_id = security.session_id.clone();
    let runtime = Arc::new(Mutex::new(RegistrationSessionRuntime {
        security,
        environment: config.environment.clone(),
        oauth: None,
        verified_folder: None,
        staged_logo: None,
        outcome: None,
    }));
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    Ok(BoundRegistrationServer {
        local_addr,
        csrf_token,
        session_id,
        listener,
        engine,
        runtime,
        external_ops,
        shutdown_tx,
        shutdown_rx,
    })
}

impl BoundRegistrationServer {
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.local_addr.port())
    }

    pub async fn expire_session_for_test(&self) {
        self.runtime.lock().await.security.force_expire_for_test();
    }

    pub fn shutdown_handle(&self) -> watch::Sender<bool> {
        self.shutdown_tx.clone()
    }

    pub async fn serve_until_done(mut self) -> Result<RegistrationOutcome, RegistrationError> {
        let mut active_tasks = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                _ = self.shutdown_rx.changed() => {
                    if *self.shutdown_rx.borrow() {
                        break;
                    }
                }
                accept_res = self.listener.accept() => {
                    match accept_res {
                        Ok((stream, _peer)) => {
                            let eng = Arc::clone(&self.engine);
                            let rt = Arc::clone(&self.runtime);
                            let ops = Arc::clone(&self.external_ops);
                            let tx = self.shutdown_tx.clone();
                            active_tasks.spawn(async move {
                                let _ = handle_connection(stream, eng, rt, ops, tx).await;
                            });
                        }
                        Err(e) => return Err(RegistrationError::Io(e)),
                    }
                }
            }
        }
        // Drain briefly so in-flight HTTP response flushes before TcpListener drops.
        let deadline = tokio::time::Instant::now() + Duration::from_millis(250);
        while tokio::time::Instant::now() < deadline {
            match tokio::time::timeout(Duration::from_millis(50), active_tasks.join_next()).await {
                Ok(Some(_)) => continue,
                _ => break,
            }
        }
        let guard = self.runtime.lock().await;
        match guard.outcome.clone() {
            Some(outcome) => Ok(outcome),
            None => Err(RegistrationError::Cancelled),
        }
    }
}

pub fn open_system_browser(url: &str) -> Result<(), String> {
    if !url.starts_with("http://127.0.0.1:")
        || !url.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, ':' | '/' | '.' | '?' | '=' | '&' | '-' | '_')
        })
    {
        return Err("Refusing to open non-loopback or unsafe registration URL".into());
    }
    #[cfg(windows)]
    {
        let status = std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .status()
            .map_err(|e| format!("Failed to launch browser: {e}"))?;
        if status.success() {
            return Ok(());
        }
        Err("Windows browser launcher returned non-zero status".into())
    }
    #[cfg(unix)]
    {
        for bin in ["wslview", "xdg-open"] {
            if let Ok(mut child) = std::process::Command::new(bin).arg(url).spawn() {
                let _ = child.try_wait();
                return Ok(());
            }
        }
        Err("Neither `wslview` nor `xdg-open` available to open browser automatically.".into())
    }
}

pub async fn run_registration_server(
    engine: Arc<Mutex<CuprumEngine>>,
    config: RegistrationServerConfig,
    external_ops: Arc<dyn RegistrationExternalOps>,
) -> Result<RegistrationOutcome, RegistrationError> {
    let bound = prepare_registration_server(engine, &config, external_ops)?;
    let url = bound.url();
    if config.open_browser {
        if let Err(err) = open_system_browser(&url) {
            eprintln!("Open Cuprum registration in your browser: {url} ({err})");
        } else {
            eprintln!("Cuprum registration opened at {url}");
        }
    }
    bound.serve_until_done().await
}

struct ParsedHttpRequest {
    method: String,
    path: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

async fn read_http_request(stream: &mut TcpStream) -> Result<ParsedHttpRequest, HttpReject> {
    let mut reader = BufReader::new(stream);
    let mut req_line = String::new();
    let n = reader
        .read_line(&mut req_line)
        .await
        .map_err(|e| HttpReject::new(400, "Bad Request", "IO_ERROR", e.to_string()))?;
    if n == 0 {
        return Err(HttpReject::new(
            400,
            "Bad Request",
            "EMPTY_REQUEST",
            "Empty HTTP request",
        ));
    }
    if req_line.len() > 8192 {
        return Err(HttpReject::new(
            414,
            "URI Too Long",
            "URI_TOO_LONG",
            "Request line exceeds limit",
        ));
    }
    let mut parts = req_line.trim_end_matches(['\r', '\n']).split_whitespace();
    let method = parts
        .next()
        .ok_or_else(|| HttpReject::new(400, "Bad Request", "BAD_REQUEST_LINE", "Missing method"))?
        .to_ascii_uppercase();
    let raw_target = parts
        .next()
        .ok_or_else(|| HttpReject::new(400, "Bad Request", "BAD_REQUEST_LINE", "Missing path"))?;
    let path = raw_target
        .split('?')
        .next()
        .unwrap_or(raw_target)
        .to_string();

    let mut headers = HashMap::new();
    let mut total_hdr_bytes = req_line.len();
    loop {
        let mut line = String::new();
        let read_len = reader
            .read_line(&mut line)
            .await
            .map_err(|e| HttpReject::new(400, "Bad Request", "HEADER_READ_ERROR", e.to_string()))?;
        if read_len == 0 {
            break;
        }
        total_hdr_bytes += read_len;
        if total_hdr_bytes > 32 * 1024 {
            return Err(HttpReject::new(
                431,
                "Request Header Fields Too Large",
                "HEADERS_TOO_LARGE",
                "HTTP headers exceed 32 KiB limit",
            ));
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    let max_body = max_body_bytes_for_path(&path);
    let content_len: usize = match headers.get("content-length") {
        Some(raw) => raw.parse::<usize>().map_err(|_| {
            HttpReject::new(
                400,
                "Bad Request",
                "INVALID_CONTENT_LENGTH",
                "Invalid Content-Length header",
            )
        })?,
        None => 0,
    };
    if content_len > max_body {
        return Err(HttpReject::new(
            413,
            "Payload Too Large",
            "PAYLOAD_TOO_LARGE",
            format!("Request body ({content_len} bytes) exceeds limit of {max_body} bytes"),
        ));
    }

    let mut body = vec![0u8; content_len];
    if content_len > 0 {
        reader
            .read_exact(&mut body)
            .await
            .map_err(|e| HttpReject::new(400, "Bad Request", "BODY_READ_ERROR", e.to_string()))?;
    }

    Ok(ParsedHttpRequest {
        method,
        path,
        headers,
        body,
    })
}

async fn write_http_response(
    stream: &mut TcpStream,
    status_code: u16,
    reason: &str,
    content_type: &str,
    body: &[u8],
    extra_headers: &[(&str, &str)],
) -> std::io::Result<()> {
    let mut head = format!(
        "HTTP/1.1 {status_code} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    for (k, v) in security_response_headers() {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    for (k, v) in extra_headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(body).await?;
    stream.flush().await?;
    let _ = stream.shutdown().await;
    Ok(())
}

async fn write_json_reject(stream: &mut TcpStream, reject: &HttpReject) -> std::io::Result<()> {
    let body = serde_json::to_vec(&serde_json::json!({
        "ok": false,
        "code": reject.code,
        "error": reject.message,
    }))
    .unwrap_or_default();
    let retry_str = reject.retry_after_secs.map(|s| s.to_string());
    if let Some(ref rs) = retry_str {
        write_http_response(
            stream,
            reject.status_code,
            reject.reason,
            "application/json",
            &body,
            &[("Retry-After", rs.as_str())],
        )
        .await
    } else {
        write_http_response(
            stream,
            reject.status_code,
            reject.reason,
            "application/json",
            &body,
            &[],
        )
        .await
    }
}

async fn write_json_ok(stream: &mut TcpStream, val: serde_json::Value) -> std::io::Result<()> {
    let body = serde_json::to_vec(&val).unwrap_or_default();
    write_http_response(stream, 200, "OK", "application/json", &body, &[]).await
}

fn json_err(
    status: u16,
    reason: &'static str,
    code: &'static str,
    msg: impl Into<String>,
) -> HttpReject {
    HttpReject::new(status, reason, code, msg)
}

async fn handle_connection(
    mut stream: TcpStream,
    engine: Arc<Mutex<CuprumEngine>>,
    runtime: Arc<Mutex<RegistrationSessionRuntime>>,
    external_ops: Arc<dyn RegistrationExternalOps>,
    shutdown_tx: watch::Sender<bool>,
) -> std::io::Result<()> {
    let req = match read_http_request(&mut stream).await {
        Ok(r) => r,
        Err(rej) => return write_json_reject(&mut stream, &rej).await,
    };

    let is_mutating = matches!(req.method.as_str(), "POST" | "PUT" | "PATCH" | "DELETE");
    let security_check: Result<u64, HttpReject> = {
        let mut rt = runtime.lock().await;
        (|| -> Result<u64, HttpReject> {
            rt.security
                .validate_host(req.headers.get("host").map(String::as_str))?;
            rt.security.validate_origin_and_referer(
                req.headers.get("origin").map(String::as_str),
                req.headers.get("referer").map(String::as_str),
                is_mutating,
            )?;
            rt.security.check_rate_limit()?;
            let rem = rt.security.check_session_active()?;
            if is_mutating {
                rt.security
                    .validate_csrf(req.headers.get("x-cuprum-csrf").map(String::as_str))?;
            }
            Ok(rem)
        })()
    };

    let remaining_ttl = match security_check {
        Ok(rem) => rem,
        Err(rej) => return write_json_reject(&mut stream, &rej).await,
    };

    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/") => {
            write_http_response(
                &mut stream,
                200,
                "OK",
                "text/html; charset=utf-8",
                INDEX_HTML.as_bytes(),
                &[],
            )
            .await
        }
        ("GET", "/app.css") => {
            write_http_response(
                &mut stream,
                200,
                "OK",
                "text/css; charset=utf-8",
                APP_CSS.as_bytes(),
                &[],
            )
            .await
        }
        ("GET", "/app.js") => {
            write_http_response(
                &mut stream,
                200,
                "OK",
                "application/javascript; charset=utf-8",
                APP_JS.as_bytes(),
                &[],
            )
            .await
        }
        ("GET", "/icon.png") => {
            write_http_response(&mut stream, 200, "OK", "image/png", ICON_PNG, &[]).await
        }
        ("GET", "/api/status") => {
            let eng = engine.lock().await;
            let status_val = eng.registration_status();
            let rt = runtime.lock().await;
            let oauth_val = rt.oauth.as_ref().map(|o| {
                serde_json::json!({
                    "authenticated": o.authenticated,
                    "account_email": o.account_email,
                    "provider_subject": o.provider_subject,
                })
            });
            write_json_ok(
                &mut stream,
                serde_json::json!({
                    "ok": true,
                    "csrf_token": rt.security.csrf_token,
                    "session_id": rt.security.session_id,
                    "session_remaining_seconds": remaining_ttl,
                    "key_backend": eng.admin_key_store().backend_kind(),
                    "os_user_id": eng.admin_key_store().os_user_id(),
                    "local_config_path": eng.admin_paths().config_path.display().to_string(),
                    "dob_explanation": DOB_PRIVACY_EXPLANATION,
                    "registration": status_val,
                    "oauth": oauth_val,
                }),
            )
            .await
        }
        ("POST", "/api/validate-field") => {
            let payload: serde_json::Value = match serde_json::from_slice(&req.body) {
                Ok(v) => v,
                Err(e) => {
                    return write_json_reject(
                        &mut stream,
                        &json_err(400, "Bad Request", "INVALID_JSON", e.to_string()),
                    )
                    .await;
                }
            };
            let field = payload.get("field").and_then(|v| v.as_str()).unwrap_or("");
            let val = payload.get("value").and_then(|v| v.as_str()).unwrap_or("");
            let res: Result<(), String> = match field {
                "full_name" => validate_full_name(val)
                    .map(|_| ())
                    .map_err(|e| e.to_string()),
                "username" => {
                    let valid = match validate_username(val) {
                        Ok(u) => u,
                        Err(e) => {
                            return write_json_reject(
                                &mut stream,
                                &json_err(400, "Bad Request", "VALIDATION_ERROR", e.to_string()),
                            )
                            .await;
                        }
                    };
                    let eng = engine.lock().await;
                    let existing_uid = eng
                        .load_admin_registration()
                        .ok()
                        .map(|c| c.profile.user_id);
                    check_username_uniqueness(
                        &eng.state_conn,
                        eng.admin_key_store().os_user_id(),
                        &valid,
                        existing_uid.as_deref(),
                    )
                    .map_err(|e| e.to_string())
                }
                "email" => validate_email(val).map(|_| ()).map_err(|e| e.to_string()),
                "date_of_birth" => {
                    if val.trim().is_empty() {
                        Ok(())
                    } else {
                        validate_date_of_birth(val)
                            .map(|_| ())
                            .map_err(|e| e.to_string())
                    }
                }
                "oauth_client_id" => validate_oauth_client_id(val)
                    .map(|_| ())
                    .map_err(|e| e.to_string()),
                "picker_project_number" => {
                    if val.trim().is_empty() {
                        Ok(())
                    } else {
                        validate_picker_project_number(val)
                            .map(|_| ())
                            .map_err(|e| e.to_string())
                    }
                }
                "picker_api_key" => validate_google_api_key(val, "picker_api_key")
                    .map(|_| ())
                    .map_err(|e| e.to_string()),
                "google_api_key" => {
                    if val.trim().is_empty() {
                        Ok(())
                    } else {
                        validate_google_api_key(val, "google_api_key")
                            .map(|_| ())
                            .map_err(|e| e.to_string())
                    }
                }
                "drive_folder_url" => parse_drive_folder_url(val)
                    .map(|_| ())
                    .map_err(|e| e.to_string()),
                other => Err(format!("Unknown validation field `{other}`")),
            };
            match res {
                Ok(()) => {
                    write_json_ok(
                        &mut stream,
                        serde_json::json!({ "ok": true, "valid": true }),
                    )
                    .await
                }
                Err(msg) => {
                    write_json_reject(
                        &mut stream,
                        &json_err(400, "Bad Request", "VALIDATION_ERROR", msg),
                    )
                    .await
                }
            }
        }
        ("POST", "/api/upload-logo") => {
            #[derive(Deserialize)]
            struct UploadLogoBody {
                content_base64: String,
            }
            if req.body.len() > DEFAULT_MAX_LOGO_HTTP_BODY_BYTES {
                return write_json_reject(
                    &mut stream,
                    &json_err(
                        413,
                        "Payload Too Large",
                        "PAYLOAD_TOO_LARGE",
                        "Logo body too large",
                    ),
                )
                .await;
            }
            let parsed: UploadLogoBody = match serde_json::from_slice(&req.body) {
                Ok(v) => v,
                Err(e) => {
                    return write_json_reject(
                        &mut stream,
                        &json_err(400, "Bad Request", "INVALID_JSON", e.to_string()),
                    )
                    .await;
                }
            };
            let decoded = match base64::engine::general_purpose::STANDARD
                .decode(parsed.content_base64.trim())
            {
                Ok(b) => b,
                Err(_) => {
                    return write_json_reject(
                        &mut stream,
                        &json_err(
                            400,
                            "Bad Request",
                            "INVALID_BASE64",
                            "Invalid Base64 image payload",
                        ),
                    )
                    .await;
                }
            };
            if decoded.len() > MAX_LOGO_UPLOAD_BYTES {
                return write_json_reject(
                    &mut stream,
                    &json_err(
                        413,
                        "Payload Too Large",
                        "LOGO_TOO_LARGE",
                        format!("Decoded logo exceeds {} bytes", MAX_LOGO_UPLOAD_BYTES),
                    ),
                )
                .await;
            }
            let eng = engine.lock().await;
            let paths = eng.admin_paths().clone();
            drop(eng);
            match save_sanitized_profile_logo(&paths, &decoded) {
                Ok(stored) => {
                    let mut rt = runtime.lock().await;
                    rt.staged_logo = Some(StagedLogo {
                        relative_path: stored.relative_path.clone(),
                        absolute_path: stored.absolute_path.clone(),
                        format: stored.format,
                    });
                    write_json_ok(
                        &mut stream,
                        serde_json::json!({
                            "ok": true,
                            "relative_path": stored.relative_path,
                            "format": stored.format,
                            "size_bytes": stored.size_bytes,
                            "sha256": stored.sha256,
                        }),
                    )
                    .await
                }
                Err(e) => {
                    write_json_reject(
                        &mut stream,
                        &json_err(400, "Bad Request", "INVALID_IMAGE", e.to_string()),
                    )
                    .await
                }
            }
        }
        ("GET", "/api/logo-preview") => {
            let staged = runtime.lock().await.staged_logo.clone();
            let Some(logo) = staged else {
                return write_json_reject(
                    &mut stream,
                    &json_err(404, "Not Found", "NO_LOGO", "No profile logo staged"),
                )
                .await;
            };
            match std::fs::read(&logo.absolute_path) {
                Ok(bytes) => {
                    write_http_response(
                        &mut stream,
                        200,
                        "OK",
                        logo.format.mime_type(),
                        &bytes,
                        &[],
                    )
                    .await
                }
                Err(e) => {
                    write_json_reject(
                        &mut stream,
                        &json_err(404, "Not Found", "LOGO_READ_FAILED", e.to_string()),
                    )
                    .await
                }
            }
        }
        ("POST", "/api/google/test-config") => {
            #[derive(Deserialize)]
            struct TestCfgBody {
                oauth_client_id: String,
                picker_project_number: Option<String>,
                picker_api_key: String,
                google_api_key: Option<String>,
                drive_api_enabled: bool,
                picker_api_enabled: bool,
            }
            let body: TestCfgBody = match serde_json::from_slice(&req.body) {
                Ok(v) => v,
                Err(e) => {
                    return write_json_reject(
                        &mut stream,
                        &json_err(400, "Bad Request", "INVALID_JSON", e.to_string()),
                    )
                    .await;
                }
            };
            match external_ops.test_google_config(
                &body.oauth_client_id,
                body.picker_project_number.as_deref(),
                &body.picker_api_key,
                body.google_api_key.as_deref(),
                body.drive_api_enabled,
                body.picker_api_enabled,
            ) {
                Ok(res) => {
                    write_json_ok(
                        &mut stream,
                        serde_json::json!({
                            "ok": true,
                            "valid": res.valid,
                            "drive_api_enabled": res.drive_api_enabled,
                            "picker_api_enabled": res.picker_api_enabled,
                            "message": res.message,
                        }),
                    )
                    .await
                }
                Err(msg) => {
                    write_json_reject(
                        &mut stream,
                        &json_err(400, "Bad Request", "GOOGLE_CONFIG_INVALID", msg),
                    )
                    .await
                }
            }
        }
        ("POST", "/api/google/oauth/start") => {
            #[derive(Deserialize)]
            struct StartOAuthBody {
                oauth_client_id: String,
                email_hint: Option<String>,
            }
            let body: StartOAuthBody = match serde_json::from_slice(&req.body) {
                Ok(v) => v,
                Err(e) => {
                    return write_json_reject(
                        &mut stream,
                        &json_err(400, "Bad Request", "INVALID_JSON", e.to_string()),
                    )
                    .await;
                }
            };
            let env_name = runtime.lock().await.environment.clone();
            let res = {
                let mut eng = engine.lock().await;
                external_ops.start_oauth(
                    &mut eng,
                    &env_name,
                    &body.oauth_client_id,
                    body.email_hint.as_deref(),
                )
            };
            match res {
                Ok(sess) => {
                    runtime.lock().await.oauth = Some(sess.clone());
                    write_json_ok(
                        &mut stream,
                        serde_json::json!({
                            "ok": true,
                            "authenticated": sess.authenticated,
                            "account_email": sess.account_email,
                            "provider_subject": sess.provider_subject,
                            "authentication_status": "verified",
                        }),
                    )
                    .await
                }
                Err(msg) => {
                    write_json_reject(
                        &mut stream,
                        &json_err(401, "Unauthorized", "OAUTH_FAILED", msg),
                    )
                    .await
                }
            }
        }
        ("GET", "/api/google/oauth/status") => {
            let oauth = runtime.lock().await.oauth.clone();
            match oauth {
                Some(o) => {
                    write_json_ok(
                        &mut stream,
                        serde_json::json!({
                            "ok": true,
                            "authenticated": o.authenticated,
                            "account_email": o.account_email,
                            "provider_subject": o.provider_subject,
                        }),
                    )
                    .await
                }
                None => {
                    write_json_ok(
                        &mut stream,
                        serde_json::json!({
                            "ok": true,
                            "authenticated": false,
                            "account_email": null,
                            "provider_subject": null,
                        }),
                    )
                    .await
                }
            }
        }
        ("POST", "/api/google/picker") => {
            #[derive(Deserialize)]
            struct PickerReq {
                oauth_client_id: String,
                picker_project_number: Option<String>,
            }
            let body: PickerReq = match serde_json::from_slice(&req.body) {
                Ok(v) => v,
                Err(e) => {
                    return write_json_reject(
                        &mut stream,
                        &json_err(400, "Bad Request", "INVALID_JSON", e.to_string()),
                    )
                    .await;
                }
            };
            let (env_name, oauth_opt) = {
                let rt = runtime.lock().await;
                (rt.environment.clone(), rt.oauth.clone())
            };
            let Some(oauth) = oauth_opt else {
                return write_json_reject(
                    &mut stream,
                    &json_err(
                        401,
                        "Unauthorized",
                        "OAUTH_REQUIRED",
                        "Complete Google OAuth sign-in before opening Picker.",
                    ),
                )
                .await;
            };
            let res = {
                let mut eng = engine.lock().await;
                external_ops.open_picker(
                    &mut eng,
                    &env_name,
                    &body.oauth_client_id,
                    body.picker_project_number.as_deref(),
                    &oauth.account_email,
                    &oauth.provider_subject,
                )
            };
            match res {
                Ok(folder) => {
                    runtime.lock().await.verified_folder = Some(folder.clone());
                    write_json_ok(
                        &mut stream,
                        serde_json::to_value(folder).unwrap_or_default(),
                    )
                    .await
                }
                Err(msg) => {
                    write_json_reject(
                        &mut stream,
                        &json_err(403, "Forbidden", "PICKER_FAILED", msg),
                    )
                    .await
                }
            }
        }
        ("POST", "/api/google/folder/verify") => {
            #[derive(Deserialize)]
            struct VerifyFolderBody {
                folder_url: String,
            }
            let body: VerifyFolderBody = match serde_json::from_slice(&req.body) {
                Ok(v) => v,
                Err(e) => {
                    return write_json_reject(
                        &mut stream,
                        &json_err(400, "Bad Request", "INVALID_JSON", e.to_string()),
                    )
                    .await;
                }
            };
            let (env_name, oauth_opt) = {
                let rt = runtime.lock().await;
                (rt.environment.clone(), rt.oauth.clone())
            };
            let Some(oauth) = oauth_opt else {
                return write_json_reject(
                    &mut stream,
                    &json_err(
                        401,
                        "Unauthorized",
                        "OAUTH_REQUIRED",
                        "Authenticate with Google OAuth before verifying a Drive folder.",
                    ),
                )
                .await;
            };
            let res = {
                let mut eng = engine.lock().await;
                external_ops.verify_folder(
                    &mut eng,
                    &env_name,
                    &body.folder_url,
                    &oauth.account_email,
                    &oauth.provider_subject,
                )
            };
            match res {
                Ok(folder) => {
                    runtime.lock().await.verified_folder = Some(folder.clone());
                    write_json_ok(
                        &mut stream,
                        serde_json::to_value(folder).unwrap_or_default(),
                    )
                    .await
                }
                Err(msg) => {
                    write_json_reject(
                        &mut stream,
                        &json_err(403, "Forbidden", "FOLDER_VERIFICATION_FAILED", msg),
                    )
                    .await
                }
            }
        }
        ("POST", "/api/registration/submit") => {
            #[derive(Deserialize)]
            struct SubmitBody {
                full_name: String,
                username: String,
                email: String,
                date_of_birth: Option<String>,
                appearance: Option<AdminAppearance>,
                oauth_client_id: String,
                picker_project_number: Option<String>,
                picker_api_key: String,
                google_api_key: Option<String>,
                drive_api_enabled: bool,
                picker_api_enabled: bool,
                folder_url: String,
                folder_confirmed: bool,
                drive_synchronization: bool,
                synchronize_date_of_birth: bool,
                synchronize_profile_logo: bool,
            }
            let body: SubmitBody = match serde_json::from_slice(&req.body) {
                Ok(v) => v,
                Err(e) => {
                    return write_json_reject(
                        &mut stream,
                        &json_err(400, "Bad Request", "INVALID_JSON", e.to_string()),
                    )
                    .await;
                }
            };
            let (env_name, oauth_opt, folder_opt, staged_logo) = {
                let rt = runtime.lock().await;
                (
                    rt.environment.clone(),
                    rt.oauth.clone(),
                    rt.verified_folder.clone(),
                    rt.staged_logo.clone(),
                )
            };
            let Some(oauth) = oauth_opt.filter(|o| o.authenticated) else {
                return write_json_reject(
                    &mut stream,
                    &json_err(
                        401,
                        "Unauthorized",
                        "OAUTH_REQUIRED",
                        "Google OAuth authentication must succeed before registration completion.",
                    ),
                )
                .await;
            };
            let Some(folder) = folder_opt else {
                return write_json_reject(
                    &mut stream,
                    &json_err(
                        400,
                        "Bad Request",
                        "FOLDER_NOT_VERIFIED",
                        "Verify Google Drive folder access before submitting.",
                    ),
                )
                .await;
            };
            if !body.folder_confirmed {
                return write_json_reject(
                    &mut stream,
                    &json_err(400, "Bad Request", "FOLDER_CONFIRMATION_REQUIRED", "Explicit user confirmation of the verified Google Drive folder is required."),
                )
                .await;
            }
            if !body.drive_api_enabled || !body.picker_api_enabled {
                return write_json_reject(
                    &mut stream,
                    &json_err(
                        400,
                        "Bad Request",
                        "GOOGLE_API_DISABLED",
                        "Both Google Drive API and Google Picker API must be enabled.",
                    ),
                )
                .await;
            }

            let valid_name = match validate_full_name(&body.full_name) {
                Ok(v) => v,
                Err(e) => {
                    return write_json_reject(
                        &mut stream,
                        &json_err(400, "Bad Request", "VALIDATION_ERROR", e.to_string()),
                    )
                    .await;
                }
            };
            let valid_username = match validate_username(&body.username) {
                Ok(v) => v,
                Err(e) => {
                    return write_json_reject(
                        &mut stream,
                        &json_err(400, "Bad Request", "VALIDATION_ERROR", e.to_string()),
                    )
                    .await;
                }
            };
            let valid_email = match validate_email(&body.email) {
                Ok(v) => v,
                Err(e) => {
                    return write_json_reject(
                        &mut stream,
                        &json_err(400, "Bad Request", "VALIDATION_ERROR", e.to_string()),
                    )
                    .await;
                }
            };
            if !valid_email.eq_ignore_ascii_case(&oauth.account_email) {
                return write_json_reject(
                    &mut stream,
                    &json_err(
                        400,
                        "Bad Request",
                        "EMAIL_OAUTH_MISMATCH",
                        "Profile email must match authenticated Google OAuth email.",
                    ),
                )
                .await;
            }
            let valid_dob = match body.date_of_birth {
                Some(ref raw) if !raw.trim().is_empty() => match validate_date_of_birth(raw) {
                    Ok(d) => Some(d),
                    Err(e) => {
                        return write_json_reject(
                            &mut stream,
                            &json_err(400, "Bad Request", "VALIDATION_ERROR", e.to_string()),
                        )
                        .await;
                    }
                },
                _ => None,
            };
            let valid_client_id = match validate_oauth_client_id(&body.oauth_client_id) {
                Ok(v) => v,
                Err(e) => {
                    return write_json_reject(
                        &mut stream,
                        &json_err(400, "Bad Request", "VALIDATION_ERROR", e.to_string()),
                    )
                    .await;
                }
            };
            let valid_pn = match body.picker_project_number {
                Some(ref raw) if !raw.trim().is_empty() => {
                    match validate_picker_project_number(raw) {
                        Ok(v) => Some(v),
                        Err(e) => {
                            return write_json_reject(
                                &mut stream,
                                &json_err(400, "Bad Request", "VALIDATION_ERROR", e.to_string()),
                            )
                            .await;
                        }
                    }
                }
                _ => None,
            };
            let valid_picker_key =
                match validate_google_api_key(&body.picker_api_key, "picker_api_key") {
                    Ok(v) => v,
                    Err(e) => {
                        return write_json_reject(
                            &mut stream,
                            &json_err(400, "Bad Request", "VALIDATION_ERROR", e.to_string()),
                        )
                        .await;
                    }
                };
            let valid_google_key = match body.google_api_key {
                Some(ref raw) if !raw.trim().is_empty() => {
                    match validate_google_api_key(raw, "google_api_key") {
                        Ok(v) => Some(v),
                        Err(e) => {
                            return write_json_reject(
                                &mut stream,
                                &json_err(400, "Bad Request", "VALIDATION_ERROR", e.to_string()),
                            )
                            .await;
                        }
                    }
                }
                _ => None,
            };
            let (submitted_fid, _) = match parse_drive_folder_url(&body.folder_url) {
                Ok(v) => v,
                Err(e) => {
                    return write_json_reject(
                        &mut stream,
                        &json_err(400, "Bad Request", "VALIDATION_ERROR", e.to_string()),
                    )
                    .await;
                }
            };
            if submitted_fid != folder.folder_id {
                return write_json_reject(
                    &mut stream,
                    &json_err(
                        400,
                        "Bad Request",
                        "FOLDER_MISMATCH",
                        "Submitted Drive folder link does not match the verified folder.",
                    ),
                )
                .await;
            }

            let account_id = format!(
                "{:08x}-{:04x}-4{:03x}-8{:03x}-{:012x}",
                u32::from_be_bytes(
                    Sha256::digest(oauth.provider_subject.as_bytes())[0..4]
                        .try_into()
                        .unwrap()
                ),
                u16::from_be_bytes(
                    Sha256::digest(oauth.provider_subject.as_bytes())[4..6]
                        .try_into()
                        .unwrap()
                ),
                u16::from_be_bytes(
                    Sha256::digest(oauth.provider_subject.as_bytes())[6..8]
                        .try_into()
                        .unwrap()
                ) & 0x0fff,
                u16::from_be_bytes(
                    Sha256::digest(oauth.provider_subject.as_bytes())[8..10]
                        .try_into()
                        .unwrap()
                ) & 0x0fff,
                u64::from_be_bytes([
                    0,
                    0,
                    Sha256::digest(oauth.provider_subject.as_bytes())[10],
                    Sha256::digest(oauth.provider_subject.as_bytes())[11],
                    Sha256::digest(oauth.provider_subject.as_bytes())[12],
                    Sha256::digest(oauth.provider_subject.as_bytes())[13],
                    Sha256::digest(oauth.provider_subject.as_bytes())[14],
                    Sha256::digest(oauth.provider_subject.as_bytes())[15],
                ])
            );
            let _ = Uuid::parse_str(&account_id).expect("deterministic UUID v4-shaped account ID");

            let save_res: Result<(AdminConfig, Option<String>), HttpReject> = {
                let mut eng = engine.lock().await;
                let enc_picker = eng
                    .admin_key_store()
                    .encrypt_field("picker_api_key", valid_picker_key.as_bytes())
                    .map_err(|e| {
                        json_err(
                            500,
                            "Internal Server Error",
                            "KEYSTORE_ERROR",
                            e.to_string(),
                        )
                    });
                let enc_picker = match enc_picker {
                    Ok(v) => v,
                    Err(rej) => return write_json_reject(&mut stream, &rej).await,
                };
                let enc_gapi = match valid_google_key {
                    Some(ref raw) => match eng
                        .admin_key_store()
                        .encrypt_field("google_api_key", raw.as_bytes())
                    {
                        Ok(v) => Some(v),
                        Err(e) => {
                            return write_json_reject(
                                &mut stream,
                                &json_err(
                                    500,
                                    "Internal Server Error",
                                    "KEYSTORE_ERROR",
                                    e.to_string(),
                                ),
                            )
                            .await;
                        }
                    },
                    None => None,
                };
                let now = Timestamp::now().to_string();
                let cfg = AdminConfig {
                    schema_version: ADMIN_SCHEMA_VERSION.to_string(),
                    application: AdminApplicationMeta::default(),
                    profile: AdminProfile {
                        user_id: account_id,
                        full_name: valid_name,
                        username: valid_username,
                        email: valid_email,
                        date_of_birth: valid_dob,
                        profile_logo: staged_logo.map(|l| l.relative_path),
                    },
                    appearance: Some(body.appearance.unwrap_or_default()),
                    authentication: AdminAuthentication {
                        provider: "google".to_string(),
                        provider_subject: oauth.provider_subject,
                        account_email: oauth.account_email,
                        authentication_status: "verified".to_string(),
                    },
                    google: AdminGoogleConfig {
                        oauth_client_id: valid_client_id,
                        drive_api_enabled: body.drive_api_enabled,
                        picker_api_enabled: body.picker_api_enabled,
                        picker_project_number: valid_pn,
                        picker_api_key_reference: enc_picker.key_reference.clone(),
                        encrypted_picker_api_key: Some(enc_picker),
                        encrypted_google_api_key: enc_gapi,
                        drive_folder: AdminDriveFolder {
                            folder_id: folder.folder_id,
                            folder_name: folder.folder_name,
                            folder_url: folder.folder_url,
                            permissions: Some(folder.permissions),
                        },
                    },
                    third_party_credentials: BTreeMap::new(),
                    storage: AdminStorageSection {
                        local_configuration: true,
                        local_config_path: Some(
                            eng.admin_paths().config_path.display().to_string(),
                        ),
                        drive_synchronization: body.drive_synchronization,
                        synchronize_date_of_birth: body.synchronize_date_of_birth,
                        synchronize_profile_logo: body.synchronize_profile_logo,
                        sync_status: if body.drive_synchronization {
                            "pending".to_string()
                        } else {
                            "disabled".to_string()
                        },
                        last_sync_at: None,
                        drive_file_id: None,
                        drive_file_sha256: None,
                        last_sync_error: None,
                    },
                    registration: AdminRegistrationMeta {
                        completed: true,
                        created_at: now.clone(),
                        last_updated: now,
                    },
                };

                if let Err(e) = eng.save_admin_registration(cfg.clone()) {
                    Err(json_err(
                        400,
                        "Bad Request",
                        "REGISTRATION_SAVE_FAILED",
                        e.to_string(),
                    ))
                } else if body.drive_synchronization {
                    match external_ops.sync_admin_config(&mut eng, &env_name) {
                        Ok(synced_cfg) => Ok((synced_cfg, None)),
                        Err(sync_err) => {
                            let latest = eng.load_admin_registration().unwrap_or(cfg);
                            Ok((latest, Some(sync_err)))
                        }
                    }
                } else {
                    Ok((cfg, None))
                }
            };

            match save_res {
                Ok((final_cfg, None)) => {
                    let display = redact_admin_config_for_display(&final_cfg);
                    let sync_status = final_cfg.storage.sync_status.clone();
                    runtime.lock().await.outcome = Some(RegistrationOutcome::Completed(final_cfg));
                    let resp = write_json_ok(
                        &mut stream,
                        serde_json::json!({
                            "ok": true,
                            "sync_status": sync_status,
                            "message": "Cuprum workstation profile saved and synchronized.",
                            "profile": display,
                        }),
                    )
                    .await;
                    let _ = shutdown_tx.send(true);
                    resp
                }
                Ok((pending_cfg, Some(sync_err))) => {
                    let display = redact_admin_config_for_display(&pending_cfg);
                    runtime.lock().await.outcome =
                        Some(RegistrationOutcome::SavedPendingSync(pending_cfg));
                    write_json_ok(
                        &mut stream,
                        serde_json::json!({
                            "ok": true,
                            "sync_status": "pending",
                            "message": format!("Local profile saved cleanly, but Google Drive sync failed: {}. Use Retry Google Drive Sync below.", security_manager::redact_secrets(&sync_err)),
                            "profile": display,
                        }),
                    )
                    .await
                }
                Err(rej) => write_json_reject(&mut stream, &rej).await,
            }
        }
        ("POST", "/api/registration/retry-sync") => {
            let env_name = runtime.lock().await.environment.clone();
            let sync_res = {
                let mut eng = engine.lock().await;
                external_ops.sync_admin_config(&mut eng, &env_name)
            };
            match sync_res {
                Ok(synced_cfg) => {
                    let display = redact_admin_config_for_display(&synced_cfg);
                    runtime.lock().await.outcome = Some(RegistrationOutcome::Completed(synced_cfg));
                    let resp = write_json_ok(
                        &mut stream,
                        serde_json::json!({
                            "ok": true,
                            "sync_status": "synced",
                            "message": "Google Drive admin.json synchronized successfully.",
                            "profile": display,
                        }),
                    )
                    .await;
                    let _ = shutdown_tx.send(true);
                    resp
                }
                Err(msg) => {
                    write_json_reject(
                        &mut stream,
                        &json_err(502, "Bad Gateway", "DRIVE_SYNC_FAILED", msg),
                    )
                    .await
                }
            }
        }
        ("POST", "/api/registration/cancel") => {
            let staged = runtime.lock().await.staged_logo.take();
            if let Some(logo) = staged {
                let _ = std::fs::remove_file(logo.absolute_path);
            }
            runtime.lock().await.outcome = Some(RegistrationOutcome::Cancelled);
            let resp = write_json_ok(
                &mut stream,
                serde_json::json!({ "ok": true, "cancelled": true }),
            )
            .await;
            let _ = shutdown_tx.send(true);
            resp
        }
        _ => {
            write_json_reject(
                &mut stream,
                &json_err(
                    404,
                    "Not Found",
                    "ROUTE_NOT_FOUND",
                    "Unknown registration route",
                ),
            )
            .await
        }
    }
}
