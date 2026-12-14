use cuprum_core::admin_config::{
    decrypt_admin_google_credentials, load_admin_config, AdminConfig, AdminDrivePermissions,
    AdminStoragePaths,
};
use cuprum_core::CuprumEngine;
use registration_server::{
    bind_registration_listener, prepare_registration_server, GoogleConfigTestResult,
    RegistrationError, RegistrationExternalOps, RegistrationOutcome, RegistrationServerConfig,
    VerifiedDriveFolder, VerifiedOAuthSession, DEFAULT_REGISTRATION_HOST,
    DEFAULT_REGISTRATION_PORT,
};
use security_manager::{current_os_user_id, KeystorePolicy, MasterKeyStore};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;
use storage_manager::StorageUsage;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::Mutex;
use uuid::Uuid;

static PORT_5204_TEST_GUARD: StdMutex<()> = StdMutex::new(());

struct StubExternalOps {
    fail_sync: AtomicBool,
}

impl StubExternalOps {
    fn new(fail_sync: bool) -> Self {
        Self {
            fail_sync: AtomicBool::new(fail_sync),
        }
    }
}

impl RegistrationExternalOps for StubExternalOps {
    fn test_google_config(
        &self,
        oauth_client_id: &str,
        _picker_project_number: Option<&str>,
        _picker_api_key: &str,
        _google_api_key: Option<&str>,
        drive_api_enabled: bool,
        picker_api_enabled: bool,
    ) -> Result<GoogleConfigTestResult, String> {
        if !oauth_client_id.ends_with(".apps.googleusercontent.com") {
            return Err("Invalid OAuth client ID".into());
        }
        Ok(GoogleConfigTestResult {
            valid: true,
            drive_api_enabled,
            picker_api_enabled,
            message: "Stub Google config verified".into(),
        })
    }

    fn start_oauth(
        &self,
        _engine: &mut CuprumEngine,
        _environment: &str,
        _oauth_client_id: &str,
        email_hint: Option<&str>,
    ) -> Result<VerifiedOAuthSession, String> {
        Ok(VerifiedOAuthSession {
            authenticated: true,
            account_email: email_hint.unwrap_or("ada@example.com").to_string(),
            provider_subject: "google-sub-reg-test-01".to_string(),
        })
    }

    fn open_picker(
        &self,
        _engine: &mut CuprumEngine,
        _environment: &str,
        _oauth_client_id: &str,
        _picker_project_number: Option<&str>,
        account_email: &str,
        provider_subject: &str,
    ) -> Result<VerifiedDriveFolder, String> {
        Ok(VerifiedDriveFolder {
            folder_id: "1CuprumRegTestFolder".to_string(),
            folder_name: "Cuprum".to_string(),
            folder_url: "https://drive.google.com/drive/folders/1CuprumRegTestFolder".to_string(),
            account_email: account_email.to_string(),
            provider_subject: provider_subject.to_string(),
            permissions: AdminDrivePermissions {
                can_read: true,
                can_create: true,
                can_update: true,
                can_delete: false,
            },
            trashed: false,
        })
    }

    fn verify_folder(
        &self,
        _engine: &mut CuprumEngine,
        _environment: &str,
        folder_url: &str,
        account_email: &str,
        provider_subject: &str,
    ) -> Result<VerifiedDriveFolder, String> {
        let (fid, canonical) = cuprum_core::admin_config::parse_drive_folder_url(folder_url)
            .map_err(|e| e.to_string())?;
        Ok(VerifiedDriveFolder {
            folder_id: fid,
            folder_name: "Cuprum".to_string(),
            folder_url: canonical,
            account_email: account_email.to_string(),
            provider_subject: provider_subject.to_string(),
            permissions: AdminDrivePermissions {
                can_read: true,
                can_create: true,
                can_update: true,
                can_delete: false,
            },
            trashed: false,
        })
    }

    fn sync_admin_config(
        &self,
        engine: &mut CuprumEngine,
        _environment: &str,
    ) -> Result<AdminConfig, String> {
        if self.fail_sync.load(Ordering::SeqCst) {
            let _ = engine.mark_admin_sync_result(
                "pending",
                None,
                None,
                Some("Simulated Drive 503 outage"),
            );
            return Err("Simulated Drive 503 outage".into());
        }
        engine
            .mark_admin_sync_result(
                "synced",
                Some("drive_admin_json_001"),
                Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
                None,
            )
            .map_err(|e| e.to_string())
    }
}

fn setup_engine(tmp: &std::path::Path) -> (Arc<Mutex<CuprumEngine>>, AdminStoragePaths) {
    let reg_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("..")
        .join("..")
        .join("registry")
        .join("data")
        .join("electronics-tools.json");
    let db_path = tmp.join("cuprum.sqlite");
    let admin_paths = AdminStoragePaths::from_base_dir(tmp.join("admin"));
    let ks = MasterKeyStore::open(
        tmp.join("keys"),
        current_os_user_id(),
        KeystorePolicy::InMemoryTest,
    );
    let mut eng = CuprumEngine::open(&reg_path, Some(&db_path), StorageUsage::default()).unwrap();
    eng.set_admin_storage(admin_paths.clone(), ks);
    (Arc::new(Mutex::new(eng)), admin_paths)
}

async fn send_raw_http(
    port: u16,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> (u16, String, Vec<u8>) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let mut has_host = false;
    let mut req = format!("{method} {path} HTTP/1.1\r\n");
    for (k, v) in headers {
        if k.eq_ignore_ascii_case("host") {
            has_host = true;
        }
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    if !has_host {
        req.push_str(&format!("Host: 127.0.0.1:{port}\r\n"));
    }
    if !body.is_empty() || matches!(method, "POST" | "PUT") {
        req.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    req.push_str("Connection: close\r\n\r\n");
    stream.write_all(req.as_bytes()).await.unwrap();
    let _ = stream.write_all(body).await;
    let _ = stream.flush().await;

    let mut raw = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        match stream.read(&mut buf).await {
            Ok(0) => break,
            Ok(n) => raw.extend_from_slice(&buf[..n]),
            Err(e)
                if !raw.is_empty()
                    && (e.kind() == std::io::ErrorKind::ConnectionReset
                        || e.kind() == std::io::ErrorKind::ConnectionAborted) =>
            {
                break;
            }
            Err(e) => panic!("HTTP read failed unexpectedly: {e}"),
        }
    }
    let sep = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8_lossy(&raw[..sep]).to_string();
    let status = head
        .lines()
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse::<u16>()
        .unwrap();
    (status, head, raw[sep + 4..].to_vec())
}

#[test]
fn rejects_non_loopback_hosts_and_refuses_port_fallback_on_5204() {
    let _guard = PORT_5204_TEST_GUARD.lock().unwrap();

    // Non-loopback hosts must be rejected immediately
    for bad in ["0.0.0.0", "::", "192.168.1.50", "localhost"] {
        let err = bind_registration_listener(bad, DEFAULT_REGISTRATION_PORT).unwrap_err();
        assert!(matches!(err, RegistrationError::NonLoopbackHostRejected(_)));
    }

    // Hold 127.0.0.1:5204 exclusively and verify Cuprum refuses to silently select another port
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let occupant = match bind_registration_listener(
            DEFAULT_REGISTRATION_HOST,
            DEFAULT_REGISTRATION_PORT,
        ) {
            Ok(l) => l,
            Err(RegistrationError::PortConflict { .. }) => return, // already occupied by host
            Err(e) => panic!("unexpected bind error: {e}"),
        };
        let conflict =
            bind_registration_listener(DEFAULT_REGISTRATION_HOST, DEFAULT_REGISTRATION_PORT)
                .unwrap_err();
        assert!(matches!(
            conflict,
            RegistrationError::PortConflict { port: 5204, .. }
        ));
        drop(occupant);
    });
}

#[tokio::test]
async fn live_http_registration_security_ui_and_end_to_end_flow() {
    let tmp = std::env::temp_dir().join(format!("cuprum-reg-http-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&tmp).unwrap();
    let (engine, admin_paths) = setup_engine(&tmp);

    let cfg = RegistrationServerConfig {
        host: DEFAULT_REGISTRATION_HOST.to_string(),
        port: 0, // ephemeral loopback for parallel test safety; exact 5204 conflict tested above
        open_browser: false,
        session_ttl: Duration::from_secs(300),
        rate_limit_max: 60,
        rate_limit_window: Duration::from_secs(10),
        environment: "test".to_string(),
    };
    let ops = Arc::new(StubExternalOps::new(true));
    let bound = prepare_registration_server(Arc::clone(&engine), &cfg, ops.clone()).unwrap();
    let port = bound.local_addr.port();
    let csrf = bound.csrf_token.clone();

    let server_handle = tokio::spawn(async move { bound.serve_until_done().await });

    // 1. UI contains required branding + privacy banner + CSP + zero tracking
    let (st, head, body) = send_raw_http(port, "GET", "/", &[], b"").await;
    assert_eq!(st, 200);
    assert!(head.contains("Content-Security-Policy:"));
    assert!(head.contains("X-Frame-Options: DENY"));
    assert!(head.contains("X-Content-Type-Options: nosniff"));
    let html = String::from_utf8_lossy(&body);
    assert!(html.contains("CUPRUM"));
    assert!(html.contains("ALL YOUR DATA WILL BE STORED IN YOUR DEVICE AND DRIVE ONLY"));

    // 2. Host/Origin/CSRF/Size security checks
    let (bad_host, _, _) = send_raw_http(
        port,
        "GET",
        "/api/status",
        &[("Host", "evil.attacker:5204")],
        b"",
    )
    .await;
    assert_eq!(bad_host, 403);

    let (bad_origin, _, _) = send_raw_http(
        port,
        "POST",
        "/api/validate-field",
        &[("Origin", "https://evil.example"), ("X-Cuprum-CSRF", &csrf)],
        br#"{"field":"full_name","value":"Ada"}"#,
    )
    .await;
    assert_eq!(bad_origin, 403);

    let (missing_csrf, _, _) = send_raw_http(
        port,
        "POST",
        "/api/validate-field",
        &[],
        br#"{"field":"full_name","value":"Ada"}"#,
    )
    .await;
    assert_eq!(missing_csrf, 403);

    let oversized = vec![b'a'; 80 * 1024];
    let (too_big, _, _) = send_raw_http(
        port,
        "POST",
        "/api/validate-field",
        &[("X-Cuprum-CSRF", &csrf)],
        &oversized,
    )
    .await;
    assert_eq!(too_big, 413);

    // 3. Reject malicious SVG logo upload + verify PNG logo succeeds
    use base64::Engine as _;
    let svg_payload = serde_json::json!({
        "content_base64": base64::engine::general_purpose::STANDARD.encode(b"<svg onload=alert(1)></svg>")
    })
    .to_string();
    let (bad_logo, _, _) = send_raw_http(
        port,
        "POST",
        "/api/upload-logo",
        &[
            ("X-Cuprum-CSRF", &csrf),
            ("Content-Type", "application/json"),
        ],
        svg_payload.as_bytes(),
    )
    .await;
    assert_eq!(bad_logo, 400);

    let mut png_bytes = vec![
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R',
    ];
    png_bytes.extend_from_slice(&[0u8; 24]);
    let ok_logo_payload = serde_json::json!({
        "content_base64": base64::engine::general_purpose::STANDARD.encode(&png_bytes)
    })
    .to_string();
    let (ok_logo, _, _) = send_raw_http(
        port,
        "POST",
        "/api/upload-logo",
        &[
            ("X-Cuprum-CSRF", &csrf),
            ("Content-Type", "application/json"),
        ],
        ok_logo_payload.as_bytes(),
    )
    .await;
    assert_eq!(ok_logo, 200);

    // 4. Reject submission before OAuth/folder verify
    let unauth_submit = serde_json::json!({
        "full_name": "Ada Lovelace",
        "username": "ada_lovelace",
        "email": "ada@example.com",
        "oauth_client_id": "783686068776-dm0a078ennducrkpop645hlbu30pijp9.apps.googleusercontent.com",
        "picker_api_key": "AIzaSyTestRegistrationPickerKey12",
        "drive_api_enabled": true,
        "picker_api_enabled": true,
        "folder_url": "https://drive.google.com/drive/folders/1CuprumRegTestFolder",
        "folder_confirmed": true,
        "drive_synchronization": true,
        "synchronize_date_of_birth": false,
        "synchronize_profile_logo": false
    })
    .to_string();
    let (unauth_st, _, _) = send_raw_http(
        port,
        "POST",
        "/api/registration/submit",
        &[("X-Cuprum-CSRF", &csrf)],
        unauth_submit.as_bytes(),
    )
    .await;
    assert_eq!(unauth_st, 401);
    assert!(!admin_paths.config_path.exists());

    // 5. Authenticate OAuth + verify folder
    let (oauth_st, _, _) = send_raw_http(
        port,
        "POST",
        "/api/google/oauth/start",
        &[("X-Cuprum-CSRF", &csrf)],
        br#"{"oauth_client_id":"783686068776-dm0a078ennducrkpop645hlbu30pijp9.apps.googleusercontent.com","email_hint":"ada@example.com"}"#,
    )
    .await;
    assert_eq!(oauth_st, 200);

    let (fld_st, _, _) = send_raw_http(
        port,
        "POST",
        "/api/google/folder/verify",
        &[("X-Cuprum-CSRF", &csrf)],
        br#"{"folder_url":"https://drive.google.com/drive/folders/1CuprumRegTestFolder"}"#,
    )
    .await;
    assert_eq!(fld_st, 200);

    // 6. Future DOB rejected cleanly
    let future_submit = serde_json::json!({
        "full_name": "Ada Lovelace",
        "username": "ada_lovelace",
        "email": "ada@example.com",
        "date_of_birth": "2099-01-01",
        "oauth_client_id": "783686068776-dm0a078ennducrkpop645hlbu30pijp9.apps.googleusercontent.com",
        "picker_api_key": "AIzaSyTestRegistrationPickerKey12",
        "drive_api_enabled": true,
        "picker_api_enabled": true,
        "folder_url": "https://drive.google.com/drive/folders/1CuprumRegTestFolder",
        "folder_confirmed": true,
        "drive_synchronization": true,
        "synchronize_date_of_birth": false,
        "synchronize_profile_logo": false
    })
    .to_string();
    let (fut_st, _, _) = send_raw_http(
        port,
        "POST",
        "/api/registration/submit",
        &[("X-Cuprum-CSRF", &csrf)],
        future_submit.as_bytes(),
    )
    .await;
    assert_eq!(fut_st, 400);

    // 7. Submit valid registration while Drive fails -> saves valid local admin.json as `pending`
    let valid_submit = serde_json::json!({
        "full_name": "Ada Lovelace",
        "username": "ada_lovelace",
        "email": "ada@example.com",
        "date_of_birth": "1995-12-10",
        "oauth_client_id": "783686068776-dm0a078ennducrkpop645hlbu30pijp9.apps.googleusercontent.com",
        "picker_project_number": "783686068776",
        "picker_api_key": "AIzaSyTestRegistrationPickerKey12",
        "drive_api_enabled": true,
        "picker_api_enabled": true,
        "folder_url": "https://drive.google.com/drive/folders/1CuprumRegTestFolder",
        "folder_confirmed": true,
        "drive_synchronization": true,
        "synchronize_date_of_birth": false,
        "synchronize_profile_logo": false
    })
    .to_string();
    let (sub_st, _, sub_body) = send_raw_http(
        port,
        "POST",
        "/api/registration/submit",
        &[("X-Cuprum-CSRF", &csrf)],
        valid_submit.as_bytes(),
    )
    .await;
    assert_eq!(sub_st, 200);
    let sub_json: serde_json::Value = serde_json::from_slice(&sub_body).unwrap();
    assert_eq!(sub_json["sync_status"], "pending");
    assert!(admin_paths.config_path.exists());
    let raw_on_disk = std::fs::read_to_string(&admin_paths.config_path).unwrap();
    assert!(!raw_on_disk.contains("AIzaSyTestRegistrationPickerKey12"));

    // 8. Retry Drive sync succeeds and shuts down server automatically
    ops.fail_sync.store(false, Ordering::SeqCst);
    let (retry_st, _, retry_body) = send_raw_http(
        port,
        "POST",
        "/api/registration/retry-sync",
        &[("X-Cuprum-CSRF", &csrf)],
        b"{}",
    )
    .await;
    assert_eq!(retry_st, 200);
    let retry_json: serde_json::Value = serde_json::from_slice(&retry_body).unwrap();
    assert_eq!(retry_json["sync_status"], "synced");

    let outcome = tokio::time::timeout(Duration::from_secs(5), server_handle)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(matches!(outcome, RegistrationOutcome::Completed(_)));

    let loaded = load_admin_config(&admin_paths).unwrap();
    let eng_guard = engine.lock().await;
    let (dec_picker, _) =
        decrypt_admin_google_credentials(eng_guard.admin_key_store(), &loaded).unwrap();
    assert_eq!(
        std::str::from_utf8(dec_picker.unwrap().as_bytes()).unwrap(),
        "AIzaSyTestRegistrationPickerKey12"
    );

    drop(eng_guard);
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn cancel_and_rate_limit_and_session_expiry_behave_securely() {
    let tmp = std::env::temp_dir().join(format!("cuprum-reg-sec-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&tmp).unwrap();
    let (engine, admin_paths) = setup_engine(&tmp);

    // Rate-limit & expiry server
    let cfg = RegistrationServerConfig {
        host: DEFAULT_REGISTRATION_HOST.to_string(),
        port: 0,
        open_browser: false,
        session_ttl: Duration::from_secs(300),
        rate_limit_max: 2,
        rate_limit_window: Duration::from_secs(60),
        environment: "test".to_string(),
    };
    let bound = prepare_registration_server(
        Arc::clone(&engine),
        &cfg,
        Arc::new(StubExternalOps::new(false)),
    )
    .unwrap();
    let port = bound.local_addr.port();
    let csrf = bound.csrf_token.clone();

    // Expire immediately on another handle after testing rate limit:
    let rt_handle = bound.shutdown_handle();
    let bound_for_exp = bound;
    let exp_test = async {
        // Need access before serve_until_done moves `bound` -> test rate limit first!
        let jh = tokio::spawn(async move { bound_for_exp.serve_until_done().await });
        let (r1, _, _) = send_raw_http(port, "GET", "/api/status", &[], b"").await;
        let (r2, _, _) = send_raw_http(port, "GET", "/api/status", &[], b"").await;
        let (r3, head3, _) = send_raw_http(port, "GET", "/api/status", &[], b"").await;
        assert_eq!(r1, 200);
        assert_eq!(r2, 200);
        assert_eq!(r3, 429);
        assert!(head3.contains("Retry-After:"));
        let (can_st, _, _) = send_raw_http(
            port,
            "POST",
            "/api/registration/cancel",
            &[("X-Cuprum-CSRF", &csrf)],
            b"{}",
        )
        .await;
        // Cancelled after rate limit still respects rate limit; trigger shutdown directly via handle & verify 0 files saved
        let _ = can_st;
        let _ = rt_handle.send(true);
        let res = tokio::time::timeout(Duration::from_secs(5), jh)
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(res, Err(RegistrationError::Cancelled)));
        assert!(!admin_paths.config_path.exists());
    };
    exp_test.await;

    // Separate test: session expiry returns 410 Gone
    let cfg_exp = RegistrationServerConfig {
        host: DEFAULT_REGISTRATION_HOST.to_string(),
        port: 0,
        open_browser: false,
        session_ttl: Duration::from_secs(300),
        rate_limit_max: 50,
        rate_limit_window: Duration::from_secs(10),
        environment: "test".to_string(),
    };
    let bound2 = prepare_registration_server(
        Arc::clone(&engine),
        &cfg_exp,
        Arc::new(StubExternalOps::new(false)),
    )
    .unwrap();
    let port2 = bound2.local_addr.port();
    let csrf2 = bound2.csrf_token.clone();
    bound2.expire_session_for_test().await;
    let tx2 = bound2.shutdown_handle();
    let jh2 = tokio::spawn(async move { bound2.serve_until_done().await });
    let (exp_st, _, _) = send_raw_http(port2, "GET", "/api/status", &[], b"").await;
    assert_eq!(exp_st, 410);
    let _ = tx2.send(true);
    let _ = tokio::time::timeout(Duration::from_secs(5), jh2).await;

    // Separate test: explicit /api/registration/cancel returns Cancelled & saves zero profile
    let cfg_can = RegistrationServerConfig {
        host: DEFAULT_REGISTRATION_HOST.to_string(),
        port: 0,
        open_browser: false,
        session_ttl: Duration::from_secs(300),
        rate_limit_max: 50,
        rate_limit_window: Duration::from_secs(10),
        environment: "test".to_string(),
    };
    let bound3 = prepare_registration_server(
        Arc::clone(&engine),
        &cfg_can,
        Arc::new(StubExternalOps::new(false)),
    )
    .unwrap();
    let port3 = bound3.local_addr.port();
    let csrf3 = bound3.csrf_token.clone();
    let jh3 = tokio::spawn(async move { bound3.serve_until_done().await });
    let (c_st, _, _) = send_raw_http(
        port3,
        "POST",
        "/api/registration/cancel",
        &[("X-Cuprum-CSRF", &csrf3)],
        b"{}",
    )
    .await;
    assert_eq!(c_st, 200);
    let out3 = tokio::time::timeout(Duration::from_secs(5), jh3)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(matches!(out3, RegistrationOutcome::Cancelled));
    assert!(!admin_paths.config_path.exists());
    let _ = csrf2;
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn adversarial_csrf_referer_upload_email_spoof_unconfirmed_folder_and_privacy_filter() {
    use base64::Engine as _;
    let tmp = std::env::temp_dir().join(format!("cuprum-reg-adv-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&tmp).unwrap();
    let (engine, admin_paths) = setup_engine(&tmp);

    let cfg = RegistrationServerConfig {
        host: DEFAULT_REGISTRATION_HOST.to_string(),
        port: 0,
        open_browser: false,
        session_ttl: Duration::from_secs(300),
        rate_limit_max: 100,
        rate_limit_window: Duration::from_secs(10),
        environment: "test".to_string(),
    };
    let bound = prepare_registration_server(
        Arc::clone(&engine),
        &cfg,
        Arc::new(StubExternalOps::new(false)),
    )
    .unwrap();
    let port = bound.local_addr.port();
    let csrf = bound.csrf_token.clone();
    let tx = bound.shutdown_handle();
    let jh = tokio::spawn(async move { bound.serve_until_done().await });

    // 1. Foreign Referer rejected even with valid CSRF
    let (bad_ref, _, _) = send_raw_http(
        port,
        "POST",
        "/api/validate-field",
        &[
            ("Referer", "https://attacker.example/exploit.html"),
            ("X-Cuprum-CSRF", &csrf),
        ],
        br#"{"field":"full_name","value":"Ada"}"#,
    )
    .await;
    assert_eq!(bad_ref, 403);

    // 2. Wrong CSRF rejected
    let (wrong_csrf, _, _) = send_raw_http(
        port,
        "POST",
        "/api/validate-field",
        &[("X-Cuprum-CSRF", "00000000000000000000000000000000")],
        br#"{"field":"full_name","value":"Ada"}"#,
    )
    .await;
    assert_eq!(wrong_csrf, 403);

    // 3. Disguised PE/MZ executable & oversized > 2 MiB decoded logo rejected cleanly
    let mz_payload = serde_json::json!({
        "content_base64": base64::engine::general_purpose::STANDARD.encode(b"MZ\x90\x00\x03\x00\x00\x00\x04\x00\x00\x00This is an exe")
    })
    .to_string();
    let (mz_st, _, _) = send_raw_http(
        port,
        "POST",
        "/api/upload-logo",
        &[
            ("X-Cuprum-CSRF", &csrf),
            ("Content-Type", "application/json"),
        ],
        mz_payload.as_bytes(),
    )
    .await;
    assert_eq!(mz_st, 400);

    let mut huge_png = vec![
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R',
    ];
    huge_png.resize(2 * 1024 * 1024 + 64, 0u8);
    let huge_payload = serde_json::json!({
        "content_base64": base64::engine::general_purpose::STANDARD.encode(&huge_png)
    })
    .to_string();
    let (huge_st, _, _) = send_raw_http(
        port,
        "POST",
        "/api/upload-logo",
        &[
            ("X-Cuprum-CSRF", &csrf),
            ("Content-Type", "application/json"),
        ],
        huge_payload.as_bytes(),
    )
    .await;
    assert_eq!(huge_st, 413);

    // Authenticate OAuth as ada@example.com and verify folder
    let (oauth_st, _, _) = send_raw_http(
        port,
        "POST",
        "/api/google/oauth/start",
        &[("X-Cuprum-CSRF", &csrf)],
        br#"{"oauth_client_id":"783686068776-dm0a078ennducrkpop645hlbu30pijp9.apps.googleusercontent.com","email_hint":"ada@example.com"}"#,
    )
    .await;
    assert_eq!(oauth_st, 200);
    let (fld_st, _, _) = send_raw_http(
        port,
        "POST",
        "/api/google/folder/verify",
        &[("X-Cuprum-CSRF", &csrf)],
        br#"{"folder_url":"https://drive.google.com/drive/folders/1CuprumRegTestFolder"}"#,
    )
    .await;
    assert_eq!(fld_st, 200);

    // 4. Spoofed profile email different from OAuth email rejected
    let spoof_email_submit = serde_json::json!({
        "full_name": "Ada Lovelace",
        "username": "ada_lovelace",
        "email": "attacker@evil.example",
        "oauth_client_id": "783686068776-dm0a078ennducrkpop645hlbu30pijp9.apps.googleusercontent.com",
        "picker_api_key": "AIzaSyTestRegistrationPickerKey12",
        "drive_api_enabled": true,
        "picker_api_enabled": true,
        "folder_url": "https://drive.google.com/drive/folders/1CuprumRegTestFolder",
        "folder_confirmed": true,
        "drive_synchronization": true,
        "synchronize_date_of_birth": false,
        "synchronize_profile_logo": false
    })
    .to_string();
    let (spoof_st, _, _) = send_raw_http(
        port,
        "POST",
        "/api/registration/submit",
        &[("X-Cuprum-CSRF", &csrf)],
        spoof_email_submit.as_bytes(),
    )
    .await;
    assert_eq!(spoof_st, 400);

    // 5. Unconfirmed folder rejected
    let unconf_submit = serde_json::json!({
        "full_name": "Ada Lovelace",
        "username": "ada_lovelace",
        "email": "ada@example.com",
        "oauth_client_id": "783686068776-dm0a078ennducrkpop645hlbu30pijp9.apps.googleusercontent.com",
        "picker_api_key": "AIzaSyTestRegistrationPickerKey12",
        "drive_api_enabled": true,
        "picker_api_enabled": true,
        "folder_url": "https://drive.google.com/drive/folders/1CuprumRegTestFolder",
        "folder_confirmed": false,
        "drive_synchronization": true,
        "synchronize_date_of_birth": false,
        "synchronize_profile_logo": false
    })
    .to_string();
    let (unconf_st, _, _) = send_raw_http(
        port,
        "POST",
        "/api/registration/submit",
        &[("X-Cuprum-CSRF", &csrf)],
        unconf_submit.as_bytes(),
    )
    .await;
    assert_eq!(unconf_st, 400);
    assert!(!admin_paths.config_path.exists());

    // 6. Privacy filter check on valid submit with DOB present but synchronize_date_of_birth = false
    let valid_submit = serde_json::json!({
        "full_name": "Ada Lovelace",
        "username": "ada_privacy",
        "email": "ada@example.com",
        "date_of_birth": "1995-12-10",
        "oauth_client_id": "783686068776-dm0a078ennducrkpop645hlbu30pijp9.apps.googleusercontent.com",
        "picker_api_key": "AIzaSyTestRegistrationPickerKey12",
        "drive_api_enabled": true,
        "picker_api_enabled": true,
        "folder_url": "https://drive.google.com/drive/folders/1CuprumRegTestFolder",
        "folder_confirmed": true,
        "drive_synchronization": true,
        "synchronize_date_of_birth": false,
        "synchronize_profile_logo": false
    })
    .to_string();
    let (ok_st, _, _) = send_raw_http(
        port,
        "POST",
        "/api/registration/submit",
        &[("X-Cuprum-CSRF", &csrf)],
        valid_submit.as_bytes(),
    )
    .await;
    assert_eq!(ok_st, 200);
    let saved = load_admin_config(&admin_paths).unwrap();
    assert_eq!(saved.profile.date_of_birth.as_deref(), Some("1995-12-10"));
    let drive_payload = cuprum_core::admin_config::build_drive_sync_payload(&saved).unwrap();
    assert_eq!(drive_payload.profile.date_of_birth, None);
    assert_eq!(drive_payload.storage.local_config_path, None);

    let _ = tx.send(true);
    let _ = tokio::time::timeout(Duration::from_secs(5), jh).await;
    let _ = std::fs::remove_dir_all(&tmp);
}
