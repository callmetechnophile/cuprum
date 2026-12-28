//! Lightweight zero-build Admin Panel HTTP server for Cuprum service requests.
//!
//! Loopback-only by default (`127.0.0.1:8444`), bearer-token authenticated with
//! constant-time comparison, backed by durable SQLite `service_requests` in
//! `ControllerStore`, and publishes state transitions to `EventBus`.

use crate::event_bus::{admin_request_subject, EventBus, NatsEvent, NatsJetStreamBus};
use crate::store::{
    ControllerStore, NewServiceRequest, ServiceRequestSource, ServiceRequestStatus,
};
use crate::ControlPlaneError;
use jiff::Timestamp;
use serde::Deserialize;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;
use uuid::Uuid;

const MAX_ADMIN_HTTP_BYTES: usize = 64 * 1024;

const ADMIN_PANEL_HTML: &str = r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Cuprum Admin Panel — Service Requests</title>
<style>
  body { font-family: system-ui, sans-serif; background: #0f172a; color: #e2e8f0; margin: 0; padding: 24px; }
  h1 { margin: 0 0 8px; font-size: 20px; }
  .bar { display: flex; gap: 8px; flex-wrap: wrap; align-items: center; margin: 16px 0; }
  input, select, button { background: #1e293b; color: #e2e8f0; border: 1px solid #334155; border-radius: 6px; padding: 6px 10px; font-size: 13px; }
  button { cursor: pointer; }
  button.approve { border-color: #22c55e; color: #86efac; }
  button.reject { border-color: #ef4444; color: #fca5a5; }
  table { width: 100%; border-collapse: collapse; background: #111827; border-radius: 8px; overflow: hidden; font-size: 13px; }
  th, td { padding: 10px 12px; border-bottom: 1px solid #1f2937; text-align: left; }
  th { color: #94a3b8; font-weight: 600; }
  .badge { padding: 2px 8px; border-radius: 999px; font-size: 11px; text-transform: uppercase; background: #1e293b; }
  .pending { color: #fde68a; } .approved, .completed { color: #86efac; } .rejected, .failed { color: #fca5a5; }
</style>
</head>
<body>
  <h1>Cuprum Admin Panel</h1>
  <div style="color:#94a3b8;font-size:13px">Service requests from Client CLI, CIRCUIT, and Google ADK agents</div>
  <div class="bar">
    <input id="tok" type="password" placeholder="Admin Bearer Token" style="min-width:220px">
    <select id="status"><option value="">All statuses</option><option>pending</option><option>approved</option><option>rejected</option><option>running</option><option>completed</option><option>failed</option></select>
    <select id="source"><option value="">All sources</option><option>client</option><option>circuit</option><option>adk_agent</option></select>
    <button onclick="loadReqs()">Refresh</button>
    <span id="msg" style="color:#94a3b8;font-size:12px"></span>
  </div>
  <table>
    <thead><tr><th>Time</th><th>Source</th><th>Requester</th><th>Tool</th><th>Action</th><th>Status</th><th>Decision</th></tr></thead>
    <tbody id="rows"><tr><td colspan="7" style="color:#94a3b8">Enter admin token and click Refresh.</td></tr></tbody>
  </table>
<script>
const tokEl = document.getElementById('tok');
tokEl.value = sessionStorage.getItem('cuprum_admin_tok') || '';
function hdrs() {
  sessionStorage.setItem('cuprum_admin_tok', tokEl.value);
  return {'Authorization': 'Bearer ' + tokEl.value, 'Content-Type': 'application/json'};
}
async function loadReqs() {
  const qs = new URLSearchParams();
  if (status.value) qs.set('status', status.value);
  if (source.value) qs.set('source', source.value);
  const r = await fetch('/api/admin/requests?' + qs.toString(), {headers: hdrs()});
  if (!r.ok) { msg.textContent = 'HTTP ' + r.status; return; }
  const data = await r.json();
  msg.textContent = data.length + ' request(s)';
  rows.innerHTML = data.map(x => `<tr>
    <td>${x.created_at}</td><td>${x.source}</td><td>${x.requester}</td>
    <td>${x.tool_id}</td><td>${x.action}</td>
    <td><span class="badge ${x.status}">${x.status}</span></td>
    <td>${x.status === 'pending'
      ? `<button class="approve" onclick="decide('${x.request_id}','approve')">Approve</button> <button class="reject" onclick="decide('${x.request_id}','reject')">Reject</button>`
      : (x.decided_by || '-')}</td>
  </tr>`).join('') || '<tr><td colspan="7" style="color:#94a3b8">No requests.</td></tr>';
}
async function decide(id, act) {
  const r = await fetch(`/api/admin/requests/${id}/${act}`, {
    method: 'POST', headers: hdrs(), body: JSON.stringify({decided_by: 'admin', reason: act + 'd via panel'})
  });
  msg.textContent = r.ok ? ('Request ' + act + 'd') : ('Error HTTP ' + r.status);
  loadReqs();
}
</script>
</body>
</html>
"#;

#[derive(Debug, Deserialize)]
struct DecisionBody {
    #[serde(default = "default_admin_actor")]
    decided_by: String,
    #[serde(default)]
    reason: Option<String>,
}

fn default_admin_actor() -> String {
    "admin".to_string()
}

pub struct AdminServerHandle {
    pub local_addr: SocketAddr,
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl AdminServerHandle {
    pub fn shutdown(mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.local_addr);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn parse_query_param<'a>(path: &'a str, key: &str) -> Option<&'a str> {
    let (_, query) = path.split_once('?')?;
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == key && !v.is_empty() {
                return Some(v);
            }
        }
    }
    None
}

fn write_http(mut stream: TcpStream, status: &str, content_type: &str, body: &str) {
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.flush();
}

/// Starts the lightweight Admin Panel HTTP server bound to `listen_addr`.
pub fn start_admin_http_server(
    store: ControllerStore,
    listen_addr: &str,
    bearer_token: String,
    event_bus: Arc<dyn EventBus>,
) -> Result<AdminServerHandle, ControlPlaneError> {
    let token = bearer_token.trim().to_string();
    if token.len() < 16 {
        return Err(ControlPlaneError::Auth(
            "admin bearer token must be at least 16 characters".into(),
        ));
    }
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
            let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
            let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
            let mut buf = Vec::with_capacity(4096);
            let mut chunk = [0u8; 4096];
            let mut header_end: Option<usize> = None;
            let mut expected_body_len: usize = 0;
            loop {
                match stream.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => {
                        let remaining = MAX_ADMIN_HTTP_BYTES.saturating_sub(buf.len());
                        if remaining == 0 {
                            break;
                        }
                        let take = n.min(remaining);
                        buf.extend_from_slice(&chunk[..take]);
                        if header_end.is_none() {
                            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                                let end = pos + 4;
                                header_end = Some(end);
                                let head_str = String::from_utf8_lossy(&buf[..pos]);
                                expected_body_len = head_str
                                    .lines()
                                    .find_map(|l| {
                                        let (k, v) = l.split_once(':')?;
                                        if k.trim().eq_ignore_ascii_case("content-length") {
                                            v.trim().parse::<usize>().ok()
                                        } else {
                                            None
                                        }
                                    })
                                    .unwrap_or(0);
                            }
                        }
                        if let Some(end) = header_end {
                            if buf.len().saturating_sub(end) >= expected_body_len {
                                break;
                            }
                        }
                    }
                    Err(_) => break,
                }
            }
            if buf.is_empty() {
                continue;
            }
            let raw = String::from_utf8_lossy(&buf).into_owned();
            let (head, body) = raw.split_once("\r\n\r\n").unwrap_or((raw.as_str(), ""));
            let mut lines = head.lines();
            let request_line = lines.next().unwrap_or("");
            let mut parts = request_line.split_whitespace();
            let method = parts.next().unwrap_or("");
            let target = parts.next().unwrap_or("/");
            let path = target.split('?').next().unwrap_or("/");

            if method == "GET" && path == "/healthz" {
                write_http(stream, "200 OK", "text/plain; charset=utf-8", "ok\n");
                continue;
            }
            if method == "GET" && path == "/" {
                write_http(
                    stream,
                    "200 OK",
                    "text/html; charset=utf-8",
                    ADMIN_PANEL_HTML,
                );
                continue;
            }

            // All /api/admin/* routes require constant-time bearer auth.
            let auth_header = lines
                .find(|l| l.to_ascii_lowercase().starts_with("authorization:"))
                .and_then(|l| l.split_once(':').map(|(_, v)| v.trim()))
                .and_then(|v| v.strip_prefix("Bearer "))
                .unwrap_or("");
            if !constant_time_eq(auth_header.as_bytes(), token.as_bytes()) {
                write_http(
                    stream,
                    "401 Unauthorized",
                    "application/json",
                    r#"{"error":"unauthorized"}"#,
                );
                continue;
            }

            if method == "GET" && path == "/api/admin/requests" {
                let status_f = parse_query_param(target, "status").map(ServiceRequestStatus::parse);
                let source_f = parse_query_param(target, "source").map(ServiceRequestSource::parse);
                match store.list_service_requests(status_f, source_f, 200) {
                    Ok(items) => {
                        let json = serde_json::to_string(&items).unwrap_or_else(|_| "[]".into());
                        write_http(stream, "200 OK", "application/json", &json);
                    }
                    Err(e) => write_http(
                        stream,
                        "500 Internal Server Error",
                        "application/json",
                        &serde_json::json!({ "error": e.to_string() }).to_string(),
                    ),
                }
            } else if method == "POST" && path == "/api/admin/requests" {
                match serde_json::from_str::<NewServiceRequest>(body.trim()) {
                    Ok(req) => match store.create_service_request(&req, Timestamp::now()) {
                        Ok(created) => {
                            let json = serde_json::to_string(&created).unwrap_or_default();
                            event_bus.publish(NatsEvent::new(
                                admin_request_subject("pending"),
                                "cuprum_admin",
                                json.clone(),
                            ));
                            write_http(stream, "201 Created", "application/json", &json);
                        }
                        Err(e) => write_http(
                            stream,
                            "400 Bad Request",
                            "application/json",
                            &serde_json::json!({ "error": e.to_string() }).to_string(),
                        ),
                    },
                    Err(e) => write_http(
                        stream,
                        "400 Bad Request",
                        "application/json",
                        &serde_json::json!({ "error": format!("invalid JSON: {e}") }).to_string(),
                    ),
                }
            } else if method == "POST" && path.starts_with("/api/admin/requests/") {
                let rest = &path["/api/admin/requests/".len()..];
                let Some((id_str, action)) = rest.split_once('/') else {
                    write_http(
                        stream,
                        "404 Not Found",
                        "application/json",
                        r#"{"error":"not found"}"#,
                    );
                    continue;
                };
                let decision = match action {
                    "approve" => ServiceRequestStatus::Approved,
                    "reject" => ServiceRequestStatus::Rejected,
                    _ => {
                        write_http(
                            stream,
                            "404 Not Found",
                            "application/json",
                            r#"{"error":"unknown action"}"#,
                        );
                        continue;
                    }
                };
                let Ok(req_id) = Uuid::parse_str(id_str) else {
                    write_http(
                        stream,
                        "400 Bad Request",
                        "application/json",
                        r#"{"error":"invalid request_id"}"#,
                    );
                    continue;
                };
                let dec: DecisionBody = serde_json::from_str(body.trim()).unwrap_or(DecisionBody {
                    decided_by: default_admin_actor(),
                    reason: None,
                });
                match store.decide_service_request(
                    req_id,
                    decision,
                    &dec.decided_by,
                    dec.reason.as_deref(),
                    Timestamp::now(),
                ) {
                    Ok(updated) => {
                        let json = serde_json::to_string(&updated).unwrap_or_default();
                        event_bus.publish(NatsEvent::new(
                            admin_request_subject(decision.as_str()),
                            "cuprum_admin",
                            json.clone(),
                        ));
                        write_http(stream, "200 OK", "application/json", &json);
                    }
                    Err(e) => write_http(
                        stream,
                        "409 Conflict",
                        "application/json",
                        &serde_json::json!({ "error": e.to_string() }).to_string(),
                    ),
                }
            } else {
                write_http(
                    stream,
                    "404 Not Found",
                    "application/json",
                    r#"{"error":"not found"}"#,
                );
            }
        }
    });

    Ok(AdminServerHandle {
        local_addr,
        stop,
        join: Some(join),
    })
}

/// Convenience constructor using a local fallback event bus.
pub fn start_admin_http_server_local(
    store: ControllerStore,
    listen_addr: &str,
    bearer_token: String,
) -> Result<AdminServerHandle, ControlPlaneError> {
    start_admin_http_server(
        store,
        listen_addr,
        bearer_token,
        Arc::new(NatsJetStreamBus::local_fallback_only(64)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn http_call(addr: SocketAddr, raw: &str) -> String {
        let mut s = TcpStream::connect(addr).unwrap();
        s.write_all(raw.as_bytes()).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    }

    #[test]
    fn admin_panel_enforces_auth_stores_requests_and_approves() {
        let store = ControllerStore::open_in_memory().unwrap();
        let bus = Arc::new(NatsJetStreamBus::local_fallback_only(16));
        let token = "test-admin-secret-token-1234".to_string();
        let srv =
            start_admin_http_server(store, "127.0.0.1:0", token.clone(), bus.clone()).unwrap();
        let addr = srv.local_addr;

        // HTML UI loads without token (prompts in browser).
        let html = http_call(addr, "GET / HTTP/1.1\r\nHost: localhost\r\n\r\n");
        assert!(html.starts_with("HTTP/1.1 200 OK"));
        assert!(html.contains("Cuprum Admin Panel"));

        // API rejects unauthenticated access.
        let unauth = http_call(
            addr,
            "GET /api/admin/requests HTTP/1.1\r\nHost: localhost\r\n\r\n",
        );
        assert!(unauth.starts_with("HTTP/1.1 401 Unauthorized"));

        // Create a CIRCUIT service request.
        let body = r#"{"source":"circuit","requester":"work-agent","project_id":"p1","tool_id":"verilator","action":"simulate","reason":"RTL loop iter 1"}"#;
        let create = http_call(
            addr,
            &format!(
                "POST /api/admin/requests HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            ),
        );
        assert!(create.starts_with("HTTP/1.1 201 Created"));
        let (_, json_body) = create.split_once("\r\n\r\n").unwrap();
        let created: serde_json::Value = serde_json::from_str(json_body).unwrap();
        let req_id = created["request_id"].as_str().unwrap();

        // Approve request & verify event bus emitted both events.
        let dec = r#"{"decided_by":"maintainer","reason":"looks safe"}"#;
        let approve = http_call(
            addr,
            &format!(
                "POST /api/admin/requests/{req_id}/approve HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{dec}",
                dec.len()
            ),
        );
        assert!(approve.starts_with("HTTP/1.1 200 OK"));
        assert!(approve.contains("\"status\":\"approved\""));

        // Re-approving a non-pending request returns 409 Conflict.
        let dup = http_call(
            addr,
            &format!(
                "POST /api/admin/requests/{req_id}/approve HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {token}\r\nContent-Length: 0\r\n\r\n"
            ),
        );
        assert!(dup.starts_with("HTTP/1.1 409 Conflict"));

        // Malformed JSON containing quotes returns valid escaped JSON error.
        let bad_body = "{\"tool_id\":\"x\"bad}";
        let bad_req = http_call(
            addr,
            &format!(
                "POST /api/admin/requests HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{bad_body}",
                bad_body.len()
            ),
        );
        assert!(bad_req.starts_with("HTTP/1.1 400 Bad Request"));
        let (_, bad_json_body) = bad_req.split_once("\r\n\r\n").unwrap();
        let bad_parsed: serde_json::Value = serde_json::from_str(bad_json_body).unwrap();
        assert!(bad_parsed["error"]
            .as_str()
            .unwrap()
            .contains("invalid JSON"));

        assert_eq!(bus.recent_fallback_events().len(), 2);
        srv.shutdown();
    }
}
