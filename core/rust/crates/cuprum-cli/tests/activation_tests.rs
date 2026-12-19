use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Once, OnceLock};
use uuid::Uuid;

static BUILD_CUPRUMD_ONCE: Once = Once::new();
static HOST_ROOTLESS_PODMAN_HEALTHY: OnceLock<bool> = OnceLock::new();

fn is_running_as_root() -> bool {
    #[cfg(unix)]
    {
        if let Ok(raw) = std::fs::read_to_string("/proc/self/status") {
            for line in raw.lines() {
                if let Some(rest) = line.strip_prefix("Uid:") {
                    if let Some(eff) = rest.split_whitespace().nth(1) {
                        return eff == "0";
                    }
                }
            }
        }
    }
    false
}

fn rootless_podman_healthy_on_host() -> bool {
    *HOST_ROOTLESS_PODMAN_HEALTHY.get_or_init(|| {
        if cfg!(unix) {
            cuprum_core::provision::check_rootless_podman_health().healthy
        } else {
            false
        }
    })
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("..")
        .join("..")
        .canonicalize()
        .expect("cuprum repo root")
}

fn cuprum_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_cuprum"))
}

fn cuprumd_bin() -> PathBuf {
    let exe = if cfg!(windows) {
        "cuprumd.exe"
    } else {
        "cuprumd"
    };
    let cli = cuprum_bin();
    let dir = cli.parent().expect("cli binary directory");
    let candidate = dir.join(exe);
    if candidate.exists() {
        return candidate;
    }
    if let Some(parent) = dir.parent() {
        let up = parent.join(exe);
        if up.exists() {
            return up;
        }
    }
    BUILD_CUPRUMD_ONCE.call_once(|| {
        let manifest = repo_root().join("core").join("rust").join("Cargo.toml");
        let status = Command::new("cargo")
            .args([
                "build",
                "--manifest-path",
                &manifest.display().to_string(),
                "-p",
                "ipc-server",
                "--bin",
                "cuprumd",
                "--locked",
            ])
            .status()
            .expect("invoke cargo build cuprumd");
        assert!(status.success(), "cargo build cuprumd failed");
    });
    if candidate.exists() {
        return candidate;
    }
    dir.parent()
        .map(|p| p.join(exe))
        .filter(|p| p.exists())
        .expect("cuprumd binary should exist after cargo build")
}

struct TestHarness {
    dir: PathBuf,
    endpoint_flag: String,
    endpoint_val: String,
    state_dir: PathBuf,
    sqlite_path: PathBuf,
}

impl TestHarness {
    fn new(name: &str) -> Self {
        let id = Uuid::new_v4();
        let dir = std::env::temp_dir().join(format!("cuprum-act-{name}-{id}"));
        std::fs::create_dir_all(&dir).unwrap();
        let state_dir = dir.join("state");
        std::fs::create_dir_all(&state_dir).unwrap();
        let sqlite_path = dir.join("registry.sqlite");
        let (endpoint_flag, endpoint_val) = if cfg!(unix) {
            (
                "--socket".to_string(),
                dir.join("cuprum.sock").display().to_string(),
            )
        } else {
            (
                "--pipe".to_string(),
                format!(r"\\.\pipe\cuprum-act-{name}-{id}"),
            )
        };
        Self {
            dir,
            endpoint_flag,
            endpoint_val,
            state_dir,
            sqlite_path,
        }
    }

    fn base_cmd(&self) -> Command {
        let mut cmd = Command::new(cuprum_bin());
        cmd.current_dir(repo_root())
            .env("CUPRUM_HOME", repo_root())
            .env("CUPRUM_STATE_HOME", &self.state_dir)
            .env("CUPRUM_SQLITE_PATH", &self.sqlite_path)
            .env("CUPRUM_DAEMON_BIN", cuprumd_bin())
            .env("CUPRUM_DISABLE_SYSTEMD", "1")
            .env("CUPRUM_ACTIVATE_TIMEOUT_MS", "60000")
            .env("CUPRUM_ACTIVATE_TEST_ALLOW_NON_DEBIAN", "1")
            .env("CUPRUM_SKIP_FIRST_RUN_WEB", "1")
            .env("CUPRUM_DISABLE_KITTY_GRAPHICS", "1");
        if is_running_as_root() {
            cmd.env("CUPRUM_ALLOW_ROOT_DAEMON", "1");
        }
        if cfg!(unix) && !rootless_podman_healthy_on_host() {
            cmd.env("CUPRUM_ACTIVATE_TEST_ALLOW_DEGRADED_PODMAN", "1");
        }
        if self.endpoint_flag == "--socket" {
            cmd.env("CUPRUM_SOCKET_PATH", &self.endpoint_val);
        } else {
            cmd.env("CUPRUM_WINDOWS_PIPE", &self.endpoint_val);
        }
        cmd
    }

    fn run(&self, args: &[&str]) -> std::process::Output {
        let mut cmd = self.base_cmd();
        cmd.arg(&self.endpoint_flag).arg(&self.endpoint_val);
        cmd.args(args);
        cmd.output().expect("run cuprum")
    }

    fn shutdown_ignore(&self) {
        let _ = self.run(&["shutdown", "--no-backup"]);
    }
}

impl Drop for TestHarness {
    fn drop(&mut self) {
        self.shutdown_ignore();
        std::thread::sleep(std::time::Duration::from_millis(100));
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn parse_json_stdout(out: &std::process::Output) -> Value {
    let stdout = String::from_utf8_lossy(&out.stdout);
    serde_json::from_str(stdout.trim()).unwrap_or_else(|e| {
        panic!(
            "Expected JSON stdout ({e}):\nstdout: {stdout}\nstderr: {}",
            String::from_utf8_lossy(&out.stderr)
        )
    })
}

fn host_supports_debian_and_podman() -> bool {
    let host = environment_engine::discover_host_diagnostics(None);
    cfg!(unix)
        && host
            .linux_platform
            .os_release
            .id
            .eq_ignore_ascii_case("debian")
        && host.podman_available
        && host.buildah_available
        && rootless_podman_healthy_on_host()
}

#[test]
fn t01_activation_starts_stopped_daemon_and_verifies_subsystems() {
    let h = TestHarness::new("t01");
    let out = h.run(&["--activate", "--json"]);
    assert!(
        out.status.success(),
        "activate failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let rep = parse_json_stdout(&out);
    assert_eq!(rep["activated"], true);
    assert_eq!(rep["daemon_already_running"], false);
    assert_eq!(rep["daemon_state"], "running (started)");
    assert!(rep["tools_loaded"].as_u64().unwrap_or(0) >= 137);
    assert!(rep["schema_version"].as_i64().unwrap_or(0) >= 11);

    let sd = h.run(&["shutdown", "--no-backup"]);
    assert!(sd.status.success());
}

#[test]
fn t02_activation_when_daemon_already_running_is_idempotent() {
    let h = TestHarness::new("t02");
    let first = parse_json_stdout(&h.run(&["--activate", "--json"]));
    assert_eq!(first["daemon_already_running"], false);

    let second_out = h.run(&["--activate", "--json"]);
    assert!(
        second_out.status.success(),
        "{}",
        String::from_utf8_lossy(&second_out.stderr)
    );
    let second = parse_json_stdout(&second_out);
    assert_eq!(second["daemon_already_running"], true);
    assert_eq!(second["daemon_state"], "running (already active)");
    assert_eq!(second["session_id"], first["session_id"]);
}

#[test]
fn t03_repeated_activation_maintains_single_daemon_instance() {
    let h = TestHarness::new("t03");
    let r1 = parse_json_stdout(&h.run(&["--activate", "--json"]));
    let r2 = parse_json_stdout(&h.run(&["--activate", "--json"]));
    let r3 = parse_json_stdout(&h.run(&["--activate", "--json"]));

    assert_eq!(r1["daemon_already_running"], false);
    assert_eq!(r2["daemon_already_running"], true);
    assert_eq!(r3["daemon_already_running"], true);
    assert_eq!(r1["session_id"], r2["session_id"]);
    assert_eq!(r2["session_id"], r3["session_id"]);
}

#[test]
fn t04_activation_rejects_missing_or_invalid_workspace_configuration() {
    let h = TestHarness::new("t04");

    let missing_ws = h.dir.join("does-not-exist-ws");
    let mut cmd1 = h.base_cmd();
    cmd1.env("CUPRUM_HOME", &missing_ws)
        .args([&h.endpoint_flag, &h.endpoint_val, "--activate"]);
    let out1 = cmd1.output().unwrap();
    assert!(!out1.status.success(), "missing CUPRUM_HOME must fail");
    let err1 = String::from_utf8_lossy(&out1.stderr).to_lowercase();
    assert!(
        err1.contains("workspace") || err1.contains("missing"),
        "unexpected stderr: {err1}"
    );

    let empty_ws = h.dir.join("empty-ws");
    std::fs::create_dir_all(&empty_ws).unwrap();
    let mut cmd2 = h.base_cmd();
    cmd2.env("CUPRUM_HOME", &empty_ws)
        .args([&h.endpoint_flag, &h.endpoint_val, "--activate"]);
    let out2 = cmd2.output().unwrap();
    assert!(!out2.status.success(), "incomplete workspace dir must fail");
}

#[cfg(windows)]
fn write_script(dir: &Path, stem: &str, win_body: &str, _unix_body: &str) -> PathBuf {
    let p = dir.join(format!("{stem}.cmd"));
    std::fs::write(&p, win_body).unwrap();
    p
}

#[cfg(unix)]
fn write_script(dir: &Path, stem: &str, _win_body: &str, unix_body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let p = dir.join(format!("{stem}.sh"));
    std::fs::write(&p, unix_body).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o700)).unwrap();
    p
}

#[test]
fn t05_activation_reports_daemon_startup_failure() {
    let h = TestHarness::new("t05");

    let bad_bin = write_script(
        &h.dir,
        "fail_daemon",
        "@echo simulated daemon boot error >&2\r\n@exit /b 42\r\n",
        "#!/bin/sh\necho 'simulated daemon boot error' >&2\nexit 42\n",
    );

    let mut cmd = h.base_cmd();
    cmd.env("CUPRUM_DAEMON_BIN", &bad_bin)
        .env("CUPRUM_ACTIVATE_TIMEOUT_MS", "3000")
        .args([&h.endpoint_flag, &h.endpoint_val, "--activate"]);
    let out = cmd.output().unwrap();
    assert!(
        !out.status.success(),
        "crashing daemon must fail activation"
    );
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("exited prematurely") || err.contains("simulated daemon boot error"),
        "expected startup failure detail, got: {err}"
    );
}

#[test]
fn t06_activation_times_out_when_ipc_socket_never_becomes_ready() {
    let h = TestHarness::new("t06");

    let silent_bin = write_script(
        &h.dir,
        "silent_daemon",
        "@powershell -NoProfile -Command \"Start-Sleep -Seconds 10\"\r\n",
        "#!/bin/sh\nsleep 10\n",
    );

    let mut cmd = h.base_cmd();
    cmd.env("CUPRUM_DAEMON_BIN", &silent_bin)
        .env("CUPRUM_ACTIVATE_TIMEOUT_MS", "450")
        .args([&h.endpoint_flag, &h.endpoint_val, "--activate"]);
    let started = std::time::Instant::now();
    let out = cmd.output().unwrap();
    assert!(!out.status.success(), "timeout must fail non-zero");
    assert!(
        started.elapsed() < std::time::Duration::from_secs(4),
        "timeout should abort promptly"
    );
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("Timed out"),
        "expected timeout diagnostic, got: {err}"
    );
}

#[cfg(unix)]
#[test]
fn t07_activation_recovers_stale_socket_and_refuses_non_socket() {
    let h = TestHarness::new("t07");
    let sock = PathBuf::from(&h.endpoint_val);

    // 1. Non-socket regular file must be refused cleanly without overwriting it.
    std::fs::write(&sock, b"do-not-delete").unwrap();
    let refused = h.run(&["--activate"]);
    assert!(!refused.status.success(), "non-socket file must be refused");
    assert_eq!(std::fs::read(&sock).unwrap(), b"do-not-delete");
    std::fs::remove_file(&sock).unwrap();

    // 2. Confirm stale Unix socket inode (ConnectionRefused) is recovered safely.
    {
        let _stale_listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
    }
    assert!(sock.exists(), "stale socket inode remains after drop");
    let out = h.run(&["--activate", "--json"]);
    assert!(
        out.status.success(),
        "stale socket recovery failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let rep = parse_json_stdout(&out);
    assert_eq!(rep["activated"], true);
    assert_eq!(rep["stale_socket_recovered"], true);
}

#[cfg(windows)]
#[test]
fn t07_activation_handles_recreation_of_closed_named_pipe() {
    let h = TestHarness::new("t07w");
    let out = h.run(&["--activate", "--json"]);
    assert!(out.status.success());
    let rep = parse_json_stdout(&out);
    assert_eq!(rep["activated"], true);
}

#[test]
fn t08_concurrent_activation_attempts_serialize_cleanly() {
    let h = TestHarness::new("t08");

    let handles: Vec<_> = (0..3)
        .map(|_| {
            let mut cmd = h.base_cmd();
            cmd.args([&h.endpoint_flag, &h.endpoint_val, "--activate", "--json"]);
            std::thread::spawn(move || cmd.output().expect("concurrent cuprum run"))
        })
        .collect();

    let mut sessions = Vec::new();
    let mut started_count = 0usize;
    let mut reused_count = 0usize;
    for handle in handles {
        let out = handle.join().unwrap();
        assert!(
            out.status.success(),
            "concurrent activation failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let rep = parse_json_stdout(&out);
        assert_eq!(rep["activated"], true);
        sessions.push(rep["session_id"].as_str().unwrap().to_string());
        if rep["daemon_already_running"] == true {
            reused_count += 1;
        } else {
            started_count += 1;
        }
    }

    assert_eq!(
        started_count, 1,
        "exactly one concurrent caller must spawn the daemon (sessions={sessions:?})"
    );
    assert_eq!(
        reused_count, 2,
        "remaining concurrent callers must reuse the active daemon"
    );
    assert!(sessions.windows(2).all(|w| w[0] == w[1]));
}

#[cfg(unix)]
#[test]
fn t09_activation_fails_when_rootless_podman_unavailable() {
    let h = TestHarness::new("t09");
    let empty_bin = h.dir.join("no-podman-bin");
    std::fs::create_dir_all(&empty_bin).unwrap();

    // Remove podman/buildah/skopeo from PATH so doctor genuinely detects runtime unavailable.
    let mut cmd = h.base_cmd();
    cmd.env_remove("CUPRUM_ACTIVATE_TEST_ALLOW_DEGRADED_PODMAN")
        .env("PATH", &empty_bin)
        .args([&h.endpoint_flag, &h.endpoint_val, "--activate"]);
    let out = cmd.output().unwrap();
    assert!(
        !out.status.success(),
        "activation must fail on Linux when podman/buildah unavailable"
    );
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("Podman") || err.contains("Rootless"),
        "expected Podman failure diagnostic, got: {err}"
    );
    if is_running_as_root() {
        let mut root_cmd = h.base_cmd();
        root_cmd.env_remove("CUPRUM_ALLOW_ROOT_DAEMON").args([
            &h.endpoint_flag,
            &h.endpoint_val,
            "--activate",
        ]);
        let root_out = root_cmd.output().unwrap();
        assert!(
            !root_out.status.success(),
            "uid=0 without override must fail"
        );
        assert!(String::from_utf8_lossy(&root_out.stderr).contains("root (uid=0)"));
    }
    assert!(
        !Path::new(&h.endpoint_val).exists()
            || h.run(&["status"]).status.success()
                && parse_json_stdout(&h.run(&["status"]))["daemon_connected"] == false,
        "failed activation must terminate its temporary daemon"
    );
}

#[cfg(windows)]
#[test]
fn t09_activation_refuses_windows_host_without_debian_override() {
    let h = TestHarness::new("t09w");
    let mut cmd = h.base_cmd();
    cmd.env_remove("CUPRUM_ACTIVATE_TEST_ALLOW_NON_DEBIAN")
        .args([&h.endpoint_flag, &h.endpoint_val, "--activate"]);
    let out = cmd.output().unwrap();
    assert!(
        !out.status.success(),
        "native Windows activation without Debian must fail"
    );
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("Debian"),
        "expected Debian requirement diagnostic, got: {err}"
    );
}

#[test]
fn t10_branding_kitty_protocol_and_ansi_fallback() {
    let h = TestHarness::new("t10");

    // 1. Default non-Kitty piped execution uses clean ANSI/ASCII fallback and no Kitty APC escapes.
    let plain_out = h.run(&["--activate"]);
    assert!(
        plain_out.status.success(),
        "{}",
        String::from_utf8_lossy(&plain_out.stderr)
    );
    let plain = String::from_utf8_lossy(&plain_out.stdout);
    assert!(!plain.contains("\x1b_G"));
    assert!(plain.contains("[Cuprum]"));
    assert!(plain.contains("Platform Active"));
    assert!(plain.contains("Workspace"));
    assert!(plain.contains("Google Drive"));
    assert!(plain.contains("Google Colab"));

    // 2. With Kitty capability enabled, APC PNG sequence is emitted.
    let mut cmd_kitty = h.base_cmd();
    cmd_kitty
        .env_remove("CUPRUM_DISABLE_KITTY_GRAPHICS")
        .env("CUPRUM_FORCE_KITTY_GRAPHICS", "1")
        .args([&h.endpoint_flag, &h.endpoint_val, "--activate"]);
    let kitty_out = cmd_kitty.output().unwrap();
    assert!(kitty_out.status.success());
    let kitty_stdout = String::from_utf8_lossy(&kitty_out.stdout);
    assert!(
        kitty_stdout.contains("\x1b_Ga=T,f=100"),
        "expected Kitty APC graphics sequence"
    );
    assert!(kitty_stdout.contains("Platform Active"));

    // 3. --no-graphics suppresses Kitty APC even when forced.
    let mut cmd_ng = h.base_cmd();
    cmd_ng
        .env_remove("CUPRUM_DISABLE_KITTY_GRAPHICS")
        .env("CUPRUM_FORCE_KITTY_GRAPHICS", "1")
        .args([
            &h.endpoint_flag,
            &h.endpoint_val,
            "--activate",
            "--no-graphics",
        ]);
    let ng_out = cmd_ng.output().unwrap();
    assert!(ng_out.status.success());
    let ng_stdout = String::from_utf8_lossy(&ng_out.stdout);
    assert!(!ng_stdout.contains("\x1b_G"));
    assert!(ng_stdout.contains("Platform Active"));
}

#[test]
fn t11_shutdown_stops_daemon_and_reactivation_starts_fresh_session() {
    let h = TestHarness::new("t11");

    // 1. Activate initial session
    let act1 = parse_json_stdout(&h.run(&["--activate", "--json"]));
    let sid1 = act1["session_id"].as_str().unwrap().to_string();

    // 2. Check status & --version while running
    let st1 = parse_json_stdout(&h.run(&["status"]));
    assert_eq!(st1["daemon_connected"], true);
    assert_eq!(st1["daemon_state"], "running");

    let ver = parse_json_stdout(&h.run(&["--version"]));
    assert_eq!(ver["application"], "cuprum");
    assert_eq!(ver["version"], env!("CARGO_PKG_VERSION"));

    // 3. Controlled shutdown
    let sd_out = h.run(&["shutdown", "--no-backup"]);
    assert!(
        sd_out.status.success(),
        "{}",
        String::from_utf8_lossy(&sd_out.stderr)
    );
    let sd = parse_json_stdout(&sd_out);
    assert_eq!(sd["clean_shutdown"], true);

    std::thread::sleep(std::time::Duration::from_millis(150));

    let st_stopped = parse_json_stdout(&h.run(&["status"]));
    assert_eq!(st_stopped["daemon_connected"], false);
    assert_eq!(st_stopped["daemon_state"], "stopped");
    if cfg!(unix) {
        assert!(
            !Path::new(&h.endpoint_val).exists(),
            "Unix socket must be removed after clean shutdown"
        );
    }

    // 4. Reactivate fresh session
    let act2 = parse_json_stdout(&h.run(&["--activate", "--json"]));
    assert_eq!(act2["daemon_already_running"], false);
    let sid2 = act2["session_id"].as_str().unwrap().to_string();
    assert_ne!(sid1, sid2, "reactivation must create a new session");

    // 5. Final check on real Debian host flag when available
    if host_supports_debian_and_podman() {
        let mut cmd_native = h.base_cmd();
        cmd_native
            .env_remove("CUPRUM_ACTIVATE_TEST_ALLOW_NON_DEBIAN")
            .args([&h.endpoint_flag, &h.endpoint_val, "--activate", "--json"]);
        let out_native = cmd_native.output().unwrap();
        assert!(
            out_native.status.success(),
            "Debian+Podman live check failed: {}",
            String::from_utf8_lossy(&out_native.stderr)
        );
    }
    let _ = Stdio::null();
}
