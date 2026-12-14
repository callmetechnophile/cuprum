//! Security controls for Cuprum's localhost-only web registration server.
//! Enforces strict Host/Origin headers, CSRF token validation, session TTL,
//! bounded body sizes, sliding-window rate limiting, and response CSP headers.

use ring::rand::{SecureRandom, SystemRandom};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

pub const DEFAULT_MAX_JSON_BODY_BYTES: usize = 64 * 1024;
pub const DEFAULT_MAX_LOGO_HTTP_BODY_BYTES: usize = 3 * 1024 * 1024;
pub const DEFAULT_RATE_LIMIT_MAX_REQUESTS: usize = 120;
pub const DEFAULT_RATE_LIMIT_WINDOW_SECS: u64 = 10;

#[derive(Debug, Clone)]
pub struct HttpReject {
    pub status_code: u16,
    pub reason: &'static str,
    pub code: &'static str,
    pub message: String,
    pub retry_after_secs: Option<u64>,
}

impl HttpReject {
    pub fn new(
        status_code: u16,
        reason: &'static str,
        code: &'static str,
        message: impl Into<String>,
    ) -> Self {
        Self {
            status_code,
            reason,
            code,
            message: security_manager::redact_secrets(&message.into()),
            retry_after_secs: None,
        }
    }

    pub fn rate_limited(retry_after_secs: u64) -> Self {
        Self {
            status_code: 429,
            reason: "Too Many Requests",
            code: "RATE_LIMITED",
            message: format!(
                "Registration endpoint rate limit exceeded. Retry after {retry_after_secs}s."
            ),
            retry_after_secs: Some(retry_after_secs),
        }
    }
}

pub fn generate_random_hex_token(num_bytes: usize) -> String {
    let rng = SystemRandom::new();
    let mut buf = vec![0u8; num_bytes];
    rng.fill(&mut buf)
        .expect("OS CSPRNG must provide random bytes for session/CSRF tokens");
    let mut out = String::with_capacity(num_bytes * 2);
    for b in buf {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff: u8 = 0;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[derive(Debug)]
pub struct RegistrationSecurityState {
    pub bound_port: u16,
    pub session_id: String,
    pub csrf_token: String,
    pub expires_at: Instant,
    window_requests: VecDeque<Instant>,
    pub rate_limit_max: usize,
    pub rate_limit_window: Duration,
}

impl RegistrationSecurityState {
    pub fn new(
        bound_port: u16,
        session_ttl: Duration,
        rate_limit_max: usize,
        rate_limit_window: Duration,
    ) -> Self {
        Self {
            bound_port,
            session_id: generate_random_hex_token(16),
            csrf_token: generate_random_hex_token(32),
            expires_at: Instant::now() + session_ttl,
            window_requests: VecDeque::new(),
            rate_limit_max: rate_limit_max.max(1),
            rate_limit_window: rate_limit_window.max(Duration::from_millis(100)),
        }
    }

    pub fn force_expire_for_test(&mut self) {
        self.expires_at = Instant::now() - Duration::from_secs(1);
    }

    pub fn remaining_ttl_seconds(&self) -> u64 {
        let now = Instant::now();
        if now >= self.expires_at {
            0
        } else {
            (self.expires_at - now).as_secs()
        }
    }

    pub fn check_session_active(&self) -> Result<u64, HttpReject> {
        let rem = self.remaining_ttl_seconds();
        if Instant::now() >= self.expires_at {
            return Err(HttpReject::new(
                410,
                "Gone",
                "SESSION_EXPIRED",
                "Registration session has expired. Restart `cuprum register` to begin a fresh session.",
            ));
        }
        Ok(rem)
    }

    pub fn check_rate_limit(&mut self) -> Result<(), HttpReject> {
        let now = Instant::now();
        while let Some(&front) = self.window_requests.front() {
            if now.duration_since(front) >= self.rate_limit_window {
                self.window_requests.pop_front();
            } else {
                break;
            }
        }
        if self.window_requests.len() >= self.rate_limit_max {
            let secs = self.rate_limit_window.as_secs().max(1);
            return Err(HttpReject::rate_limited(secs));
        }
        self.window_requests.push_back(now);
        Ok(())
    }

    pub fn validate_host(&self, host_hdr: Option<&str>) -> Result<(), HttpReject> {
        let expected = format!("127.0.0.1:{}", self.bound_port);
        let Some(raw) = host_hdr.map(str::trim) else {
            return Err(HttpReject::new(
                403,
                "Forbidden",
                "INVALID_HOST",
                "Missing Host header; only localhost 127.0.0.1 is permitted.",
            ));
        };
        if raw != expected {
            return Err(HttpReject::new(
                403,
                "Forbidden",
                "INVALID_HOST",
                format!("Rejected non-loopback or mismatched Host header `{raw}`."),
            ));
        }
        Ok(())
    }

    pub fn validate_origin_and_referer(
        &self,
        origin_hdr: Option<&str>,
        referer_hdr: Option<&str>,
        is_mutating: bool,
    ) -> Result<(), HttpReject> {
        let expected_origin = format!("http://127.0.0.1:{}", self.bound_port);
        if let Some(raw_origin) = origin_hdr.map(str::trim) {
            if raw_origin != expected_origin {
                return Err(HttpReject::new(
                    403,
                    "Forbidden",
                    "FOREIGN_ORIGIN_REJECTED",
                    format!("Cross-origin request `{raw_origin}` rejected."),
                ));
            }
        }
        if is_mutating {
            if let Some(raw_ref) = referer_hdr.map(str::trim) {
                let prefix = format!("{expected_origin}/");
                if raw_ref != expected_origin && !raw_ref.starts_with(&prefix) {
                    return Err(HttpReject::new(
                        403,
                        "Forbidden",
                        "FOREIGN_REFERER_REJECTED",
                        "Cross-origin Referer header rejected.",
                    ));
                }
            }
        }
        Ok(())
    }

    pub fn validate_csrf(&self, csrf_hdr: Option<&str>) -> Result<(), HttpReject> {
        let Some(provided) = csrf_hdr.map(str::trim) else {
            return Err(HttpReject::new(
                403,
                "Forbidden",
                "CSRF_MISSING",
                "Missing required X-Cuprum-CSRF protection header.",
            ));
        };
        if !constant_time_eq(provided.as_bytes(), self.csrf_token.as_bytes()) {
            return Err(HttpReject::new(
                403,
                "Forbidden",
                "CSRF_INVALID",
                "Invalid or expired X-Cuprum-CSRF token.",
            ));
        }
        Ok(())
    }
}

pub fn max_body_bytes_for_path(path: &str) -> usize {
    if path == "/api/upload-logo" {
        DEFAULT_MAX_LOGO_HTTP_BODY_BYTES
    } else {
        DEFAULT_MAX_JSON_BODY_BYTES
    }
}

pub fn security_response_headers() -> [(&'static str, &'static str); 5] {
    [
        (
            "Content-Security-Policy",
            "default-src 'self'; script-src 'self' https://apis.google.com https://accounts.google.com; style-src 'self'; img-src 'self' blob:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; object-src 'none'; form-action 'self'",
        ),
        ("X-Frame-Options", "DENY"),
        ("X-Content-Type-Options", "nosniff"),
        ("Cache-Control", "no-store, max-age=0"),
        ("Referrer-Policy", "no-referrer"),
    ]
}
