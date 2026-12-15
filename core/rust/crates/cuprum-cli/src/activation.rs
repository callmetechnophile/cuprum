//! Platform activation lifecycle, cross-process locking, daemon startup verification,
//! and lightweight terminal branding (`cuprum --activate`).

use crate::{CliError, ClientEndpoint};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, IsTerminal, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use thiserror::Error;

pub const CUPRUM_ICON_PNG: &[u8] = include_bytes!("../../../../../icon.png");

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ActivationOptions {
    pub explicit_socket: Option<String>,
    pub explicit_pipe: Option<String>,
    pub no_graphics: bool,
    pub json_output: bool,
}

#[derive(Debug, Error)]
pub enum ActivationError {
    #[error("invalid activation arguments: {0}")]
    Usage(String),
    #[error("unsupported host environment: {0}")]
    HostUnsupported(String),
    #[error("invalid Cuprum workspace: {0}")]
    WorkspaceInvalid(String),
    #[error("unsafe privilege context: {0}")]
    PrivilegeError(String),
    #[error("activation lock error: {0}")]
    LockFailed(String),
    #[error("unsafe or corrupt IPC socket state: {0}")]
    SocketUnsafe(String),
    #[error("daemon startup failed: {0}")]
    DaemonStartupFailed(String),
    #[error("timed out waiting for daemon IPC readiness: {0}")]
    IpcTimeout(String),
    #[error("required platform subsystem failed health verification: {0}")]
    SubsystemFailed(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActivationExternalServiceState {
    pub status: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActivationReport {
    pub activated: bool,
    pub application: String,
    pub version: String,
    pub daemon_state: String,
    pub daemon_already_running: bool,
    pub stale_socket_recovered: bool,
    pub startup_method: String,
    pub endpoint: String,
    pub session_id: String,
    pub workspace_root: String,
    pub workspace_source: String,
    pub execution_environment: String,
    pub host_architecture: String,
    pub tools_loaded: u64,
    pub schema_version: i64,
    pub podman_available: bool,
    pub buildah_available: bool,
    pub rootless_runtime_status: String,
    pub rootless_runtime_detail: String,
    pub google_drive: ActivationExternalServiceState,
    pub google_colab: ActivationExternalServiceState,
    pub updates_available: u64,
}

/// Parse `--activate` invocation flags. Returns `Ok(None)` when `--activate` is not requested.
pub fn parse_activate_options(
    raw_args: &[String],
) -> Result<Option<ActivationOptions>, ActivationError> {
    if !raw_args.iter().any(|a| a == "--activate") {
        return Ok(None);
    }

    let mut opts = ActivationOptions::default();
    let mut i = 0usize;
    while i < raw_args.len() {
        match raw_args[i].as_str() {
            "--activate" => {
                i += 1;
            }
            "--no-graphics" => {
                opts.no_graphics = true;
                i += 1;
            }
            "--json" => {
                opts.json_output = true;
                i += 1;
            }
            "--socket" => {
                if i + 1 >= raw_args.len() {
                    return Err(ActivationError::Usage(
                        "Missing value after `--socket`".into(),
                    ));
                }
                opts.explicit_socket = Some(raw_args[i + 1].clone());
                i += 2;
            }
            "--pipe" => {
                if i + 1 >= raw_args.len() {
                    return Err(ActivationError::Usage(
                        "Missing value after `--pipe`".into(),
                    ));
                }
                opts.explicit_pipe = Some(raw_args[i + 1].clone());
                i += 2;
            }
            other => {
                return Err(ActivationError::Usage(format!(
                    "Unsupported argument `{other}` with `--activate` (expected `--no-graphics`, `--json`, `--socket <path>`, `--pipe <name>`)"
                )));
            }
        }
    }
    Ok(Some(opts))
}

pub fn kitty_graphics_supported_for(is_tty: bool) -> bool {
    if std::env::var("CUPRUM_FORCE_KITTY_GRAPHICS").as_deref() == Ok("1") {
        return true;
    }
    if std::env::var("CUPRUM_DISABLE_KITTY_GRAPHICS").as_deref() == Ok("1") {
        return false;
    }
    if !is_tty {
        return false;
    }
    let term = std::env::var("TERM").unwrap_or_default();
    let program = std::env::var("TERM_PROGRAM")
        .unwrap_or_default()
        .to_ascii_lowercase();
    std::env::var_os("KITTY_WINDOW_ID").is_some()
        || term == "xterm-kitty"
        || term == "xterm-ghostty"
        || program == "wezterm"
        || program == "ghostty"
}

pub fn kitty_graphics_supported() -> bool {
    kitty_graphics_supported_for(std::io::stdout().is_terminal())
}

pub fn png_dimensions(png: &[u8]) -> Option<(u32, u32)> {
    if png.len() < 24 || &png[..8] != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let width = u32::from_be_bytes(png[16..20].try_into().ok()?);
    let height = u32::from_be_bytes(png[20..24].try_into().ok()?);
    (width > 0 && height > 0).then_some((width, height))
}

pub fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut output = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let a = chunk[0] as u32;
        let b = chunk.get(1).copied().unwrap_or(0) as u32;
        let c = chunk.get(2).copied().unwrap_or(0) as u32;
        let value = (a << 16) | (b << 8) | c;
        output.push(TABLE[((value >> 18) & 63) as usize] as char);
        output.push(TABLE[((value >> 12) & 63) as usize] as char);
        output.push(if chunk.len() > 1 {
            TABLE[((value >> 6) & 63) as usize] as char
        } else {
            '='
        });
        output.push(if chunk.len() > 2 {
            TABLE[(value & 63) as usize] as char
        } else {
            '='
        });
    }
    output
}

pub fn render_kitty_logo_to_writer<W: Write>(out: &mut W) -> std::io::Result<()> {
    let (width, height) = png_dimensions(CUPRUM_ICON_PNG).ok_or_else(|| {
        std::io::Error::new(ErrorKind::InvalidData, "invalid embedded Cuprum PNG")
    })?;
    let aspect = (width as f64) / (height as f64);
    let max_cols = if aspect <= 2.0 { 24 } else { 120 };
    let terminal_cols = std::env::var("COLUMNS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(80)
        .clamp(24, max_cols);
    let display_cols = terminal_cols.saturating_sub(2).clamp(16, max_cols);
    let display_rows = ((display_cols as f64) / (aspect * 2.0)).round().max(1.0) as usize;
    let encoded = base64_encode(CUPRUM_ICON_PNG);
    let chunks: Vec<&[u8]> = encoded.as_bytes().chunks(4096).collect();
    for (index, chunk) in chunks.iter().enumerate() {
        let more = if index + 1 < chunks.len() { 1 } else { 0 };
        if index == 0 {
            write!(
                out,
                "\x1b_Ga=T,f=100,c={},r={},q=2,m={};",
                display_cols, display_rows, more
            )?;
        } else {
            write!(out, "\x1b_Gm={};", more)?;
        }
        out.write_all(chunk)?;
        out.write_all(b"\x1b\\")?;
    }
    out.write_all(b"\r\n")?;
    out.flush()
}

pub fn format_ansi_fallback_banner(version: &str, use_color: bool) -> String {
    if use_color {
        format!(
            "\x1b[38;2;228;127;62m╭────────────────────────────────────────────────────────╮\x1b[0m\n\
             \x1b[38;2;228;127;62m│\x1b[0m \x1b[1;38;2;228;127;62m◈ CUPRUM\x1b[0m \x1b[38;2;140;210;210mElectronics Workstation Platform\x1b[0m  v{version:<11} \x1b[38;2;228;127;62m│\x1b[0m\n\
             \x1b[38;2;228;127;62m╰────────────────────────────────────────────────────────╯\x1b[0m"
        )
    } else {
        format!(
            "+--------------------------------------------------------+\n\
             | [Cuprum] Electronics Workstation Platform   v{version:<9} |\n\
             +--------------------------------------------------------+"
        )
    }
}

pub fn format_startup_panel(report: &ActivationReport) -> String {
    let mut out = String::new();
    out.push_str(&format!("Cuprum v{} — Platform Active\n", report.version));
    out.push_str(&format!(
        "  Daemon       : {} ({})\n",
        report.daemon_state, report.startup_method
    ));
    out.push_str(&format!("  IPC Endpoint : {}\n", report.endpoint));
    out.push_str(&format!("  Session ID   : {}\n", report.session_id));
    out.push_str(&format!(
        "  Workspace    : {} ({}, {} tools, SQLite schema v{})\n",
        report.workspace_root, report.workspace_source, report.tools_loaded, report.schema_version
    ));
    out.push_str(&format!(
        "  Execution Env: {} ({})\n",
        report.execution_environment, report.host_architecture
    ));
    out.push_str(&format!(
        "  Runtime      : {} (podman={}, buildah={}, {})\n",
        report.rootless_runtime_status,
        report.podman_available,
        report.buildah_available,
        report.rootless_runtime_detail
    ));
    out.push_str(&format!(
        "  Google Drive : {} ({})\n",
        report.google_drive.status, report.google_drive.detail
    ));
    out.push_str(&format!(
        "  Google Colab : {} ({})",
        report.google_colab.status, report.google_colab.detail
    ));
    if report.updates_available > 0 {
        out.push_str(&format!(
            "\n  Updates      : {} tool update(s) available (run `cuprum update list`)",
            report.updates_available
        ));
    }
    out
}

pub fn render_activation_output_to_writer<W: Write>(
    out: &mut W,
    report: &ActivationReport,
    opts: &ActivationOptions,
    is_tty: bool,
) -> std::io::Result<()> {
    if opts.json_output {
        let json_str = serde_json::to_string_pretty(report).unwrap_or_else(|_| "{}".to_string());
        writeln!(out, "{json_str}")?;
        return out.flush();
    }

    let use_kitty = !opts.no_graphics && kitty_graphics_supported_for(is_tty);
    if use_kitty {
        if render_kitty_logo_to_writer(out).is_err() {
            writeln!(
                out,
                "{}",
                format_ansi_fallback_banner(&report.version, is_tty)
            )?;
        }
    } else {
        writeln!(
            out,
            "{}",
            format_ansi_fallback_banner(&report.version, is_tty)
        )?;
    }
    writeln!(out, "{}", format_startup_panel(report))?;
    out.flush()
}

pub fn render_activation_output(report: &ActivationReport, opts: &ActivationOptions) {
    let is_tty = std::io::stdout().is_terminal();
    let mut out = std::io::stdout().lock();
    if let Err(err) = render_activation_output_to_writer(&mut out, report, opts, is_tty) {
        if err.kind() != ErrorKind::BrokenPipe {
            eprintln!("cuprum write error: {err}");
        }
    }
}

fn resolve_state_dir() -> PathBuf {
    if let Ok(explicit) = std::env::var("CUPRUM_STATE_HOME") {
        let t = explicit.trim();
        if !t.is_empty() {
            return PathBuf::from(t);
        }
    }
    if let Ok(xdg_state) = std::env::var("XDG_STATE_HOME") {
        let t = xdg_state.trim();
        if !t.is_empty() {
            return PathBuf::from(t).join("cuprum");
        }
    }
    if cfg!(windows) {
        if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
            let t = local_app.trim();
            if !t.is_empty() {
                return PathBuf::from(t).join("cuprum").join("state");
            }
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let t = home.trim();
        if !t.is_empty() {
            return PathBuf::from(t).join(".local").join("state").join("cuprum");
        }
    }
    std::env::temp_dir().join("cuprum-state")
}

fn ensure_private_dir(dir: &Path) -> Result<(), ActivationError> {
    let was_missing = !dir.exists();
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    if was_missing {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o750));
    }
    let _ = was_missing;
    Ok(())
}

struct ActivationLockGuard {
    file: File,
}

impl ActivationLockGuard {
    fn acquire(endpoint: &ClientEndpoint) -> Result<Self, ActivationError> {
        let lock_path = match endpoint {
            ClientEndpoint::UnixSocket(sock) => {
                if let Some(parent) = sock.parent() {
                    ensure_private_dir(parent)?;
                    parent.join("activation.lock")
                } else {
                    let sd = resolve_state_dir();
                    ensure_private_dir(&sd)?;
                    sd.join("activation.lock")
                }
            }
            ClientEndpoint::WindowsNamedPipe(pipe) => {
                let sd = resolve_state_dir();
                ensure_private_dir(&sd)?;
                let sanitized: String = pipe
                    .chars()
                    .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                    .collect();
                sd.join(format!("activation_{sanitized}.lock"))
            }
        };

        let mut opts = OpenOptions::new();
        opts.create(true).read(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let file = opts.open(&lock_path).map_err(|e| {
            ActivationError::LockFailed(format!(
                "Failed opening activation lock `{}`: {e}",
                lock_path.display()
            ))
        })?;

        #[cfg(unix)]
        {
            use std::os::unix::io::AsRawFd;
            let fd = file.as_raw_fd();
            loop {
                // SAFETY: `fd` is an open file descriptor owned by `file`.
                let rc = unsafe { libc::flock(fd, libc::LOCK_EX) };
                if rc == 0 {
                    break;
                }
                let err = std::io::Error::last_os_error();
                if err.kind() == ErrorKind::Interrupted {
                    continue;
                }
                return Err(ActivationError::LockFailed(format!(
                    "flock failed on `{}`: {err}",
                    lock_path.display()
                )));
            }
        }

        #[cfg(windows)]
        {
            use std::ffi::c_void;
            use std::os::windows::io::AsRawHandle;

            const LOCKFILE_EXCLUSIVE_LOCK: u32 = 0x0000_0002;
            #[repr(C)]
            struct Overlapped {
                internal: usize,
                internal_high: usize,
                offset: u32,
                offset_high: u32,
                h_event: *mut c_void,
            }
            #[link(name = "kernel32")]
            extern "system" {
                fn LockFileEx(
                    h_file: *mut c_void,
                    dw_flags: u32,
                    dw_reserved: u32,
                    n_number_of_bytes_to_lock_low: u32,
                    n_number_of_bytes_to_lock_high: u32,
                    lp_overlapped: *mut Overlapped,
                ) -> i32;
            }
            let mut ov = Overlapped {
                internal: 0,
                internal_high: 0,
                offset: 0,
                offset_high: 0,
                h_event: std::ptr::null_mut(),
            };
            // SAFETY: `file` handle is open for read/write and `ov` lives for the call.
            let ok = unsafe {
                LockFileEx(
                    file.as_raw_handle(),
                    LOCKFILE_EXCLUSIVE_LOCK,
                    0,
                    1,
                    0,
                    &mut ov,
                )
            };
            if ok == 0 {
                return Err(ActivationError::LockFailed(format!(
                    "LockFileEx failed on `{}`: {}",
                    lock_path.display(),
                    std::io::Error::last_os_error()
                )));
            }
        }

        Ok(Self { file })
    }
}

impl Drop for ActivationLockGuard {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            use std::os::unix::io::AsRawFd;
            // SAFETY: `self.file` is open until drop completes.
            unsafe {
                let _ = libc::flock(self.file.as_raw_fd(), libc::LOCK_UN);
            }
        }
        #[cfg(windows)]
        {
            use std::ffi::c_void;
            use std::os::windows::io::AsRawHandle;
            #[repr(C)]
            struct Overlapped {
                internal: usize,
                internal_high: usize,
                offset: u32,
                offset_high: u32,
                h_event: *mut c_void,
            }
            #[link(name = "kernel32")]
            extern "system" {
                fn UnlockFileEx(
                    h_file: *mut c_void,
                    dw_reserved: u32,
                    n_number_of_bytes_to_unlock_low: u32,
                    n_number_of_bytes_to_unlock_high: u32,
                    lp_overlapped: *mut Overlapped,
                ) -> i32;
            }
            let mut ov = Overlapped {
                internal: 0,
                internal_high: 0,
                offset: 0,
                offset_high: 0,
                h_event: std::ptr::null_mut(),
            };
            // SAFETY: `self.file` handle is valid and was locked via `LockFileEx`.
            unsafe {
                let _ = UnlockFileEx(self.file.as_raw_handle(), 0, 1, 0, &mut ov);
            }
        }
    }
}

fn check_non_root_daemon_policy() -> Result<(), ActivationError> {
    if std::env::var("CUPRUM_ALLOW_ROOT_DAEMON").as_deref() == Ok("1") {
        return Ok(());
    }
    #[cfg(unix)]
    {
        // SAFETY: `geteuid` is always safe to call and cannot fail.
        let euid = unsafe { libc::geteuid() };
        if euid == 0 {
            return Err(ActivationError::PrivilegeError(
                "Refusing to activate Cuprum as root (uid=0). Run `cuprum --activate` as a regular user to preserve rootless Podman execution.".into(),
            ));
        }
    }
    Ok(())
}

fn validate_debian_host() -> Result<(), ActivationError> {
    if std::env::var("CUPRUM_ACTIVATE_TEST_ALLOW_NON_DEBIAN").as_deref() == Ok("1") {
        return Ok(());
    }
    #[cfg(windows)]
    {
        Err(ActivationError::HostUnsupported(
            "cuprum --activate must run inside the authoritative Debian environment (use `launcher\\cuprum.ps1 --activate` to enter WSL2 Debian)."
                .into(),
        ))
    }
    #[cfg(unix)]
    {
        let lp = environment_engine::discover_linux_platform(None, false, false, false, &[]);
        let distro = lp.os_release.id.trim();
        if !distro.eq_ignore_ascii_case("debian") {
            return Err(ActivationError::HostUnsupported(format!(
                "cuprum --activate requires Debian as the authoritative execution environment (detected `{distro}`)."
            )));
        }
        if lp.tier == environment_engine::PlatformSupportTier::Tier3UnsupportedOrBlocked {
            return Err(ActivationError::HostUnsupported(format!(
                "Debian host failed platform capability preflight: {}",
                lp.tier_reason
            )));
        }
        Ok(())
    }
}

fn validate_workspace() -> Result<environment_engine::CuprumWorkspaceInfo, ActivationError> {
    if std::env::var_os("CUPRUM_HOME")
        .filter(|v| !v.is_empty())
        .is_none()
    {
        if let Some(ws_root) = std::env::var_os("CUPRUM_WORKSPACE_ROOT").filter(|v| !v.is_empty()) {
            let p = PathBuf::from(&ws_root);
            let ws = environment_engine::discover_workspace_info(Some(&p), None, true)
                .map_err(|e| ActivationError::WorkspaceInvalid(e.to_string()))?;
            if !ws.valid || !ws.missing_files.is_empty() {
                return Err(ActivationError::WorkspaceInvalid(format!(
                    "Workspace `{}` is incomplete; missing: {}",
                    ws.root.display(),
                    ws.missing_files.join(", ")
                )));
            }
            return Ok(ws);
        }
    }

    let ws = environment_engine::discover_workspace_info(None, None, true)
        .map_err(|e| ActivationError::WorkspaceInvalid(e.to_string()))?;
    if !ws.valid || !ws.missing_files.is_empty() {
        return Err(ActivationError::WorkspaceInvalid(format!(
            "Workspace `{}` is incomplete; missing: {}",
            ws.root.display(),
            ws.missing_files.join(", ")
        )));
    }
    Ok(ws)
}

fn resolve_daemon_binary() -> Result<PathBuf, ActivationError> {
    if let Ok(explicit) = std::env::var("CUPRUM_DAEMON_BIN") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            if p.exists() {
                return Ok(p);
            }
            return Err(ActivationError::DaemonStartupFailed(format!(
                "CUPRUM_DAEMON_BIN points to missing executable `{}`",
                p.display()
            )));
        }
    }

    let exe_name = if cfg!(windows) {
        "cuprumd.exe"
    } else {
        "cuprumd"
    };
    if let Ok(cur_exe) = std::env::current_exe() {
        if let Some(parent) = cur_exe.parent() {
            let sibling = parent.join(exe_name);
            if sibling.exists() {
                return Ok(sibling);
            }
        }
    }

    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(exe_name);
            if candidate.exists() {
                return Ok(candidate);
            }
        }
    }

    Err(ActivationError::DaemonStartupFailed(format!(
        "Could not locate `{exe_name}` binary next to `cuprum` or on PATH."
    )))
}

#[cfg(unix)]
fn recover_unix_socket_before_spawn(sock_path: &Path) -> Result<bool, ActivationError> {
    use std::os::unix::fs::FileTypeExt;
    use std::os::unix::net::UnixStream;

    let Ok(meta) = std::fs::symlink_metadata(sock_path) else {
        return Ok(false);
    };
    if !meta.file_type().is_socket() {
        return Err(ActivationError::SocketUnsafe(format!(
            "Refusing to remove non-socket path `{}`",
            sock_path.display()
        )));
    }
    match UnixStream::connect(sock_path) {
        Ok(_) => Ok(false),
        Err(e) if matches!(e.kind(), ErrorKind::ConnectionRefused | ErrorKind::NotFound) => {
            std::fs::remove_file(sock_path).map_err(|rm_err| {
                ActivationError::SocketUnsafe(format!(
                    "Failed removing stale socket `{}`: {rm_err}",
                    sock_path.display()
                ))
            })?;
            let mut pid_os = sock_path.as_os_str().to_os_string();
            pid_os.push(".pid");
            let _ = std::fs::remove_file(PathBuf::from(pid_os));
            Ok(true)
        }
        Err(e) => Err(ActivationError::SocketUnsafe(format!(
            "Cannot inspect existing socket `{}`: {e}",
            sock_path.display()
        ))),
    }
}

#[cfg(not(unix))]
fn recover_unix_socket_before_spawn(_sock_path: &Path) -> Result<bool, ActivationError> {
    Ok(false)
}

#[cfg(unix)]
fn try_start_systemd_service(endpoint: &ClientEndpoint) -> Option<String> {
    if std::env::var("CUPRUM_DISABLE_SYSTEMD").as_deref() == Ok("1") {
        return None;
    }
    if std::env::var("CUPRUM_DAEMON_BIN")
        .ok()
        .is_some_and(|s| !s.trim().is_empty())
    {
        return None;
    }
    let ClientEndpoint::UnixSocket(sock) = endpoint else {
        return None;
    };
    if sock != Path::new(ipc_server::DEFAULT_SOCKET_PATH) {
        return None;
    }

    if let Ok(status) = Command::new("systemctl")
        .args(["--user", "cat", "cuprumd.service"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
    {
        if status.success()
            && Command::new("systemctl")
                .args(["--user", "start", "cuprumd.service"])
                .status()
                .is_ok_and(|s| s.success())
        {
            return Some("systemd-user".to_string());
        }
    }

    if Path::new("/etc/systemd/system/cuprumd.service").exists()
        && Command::new("systemctl")
            .args(["start", "cuprumd.service"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    {
        return Some("systemd".to_string());
    }
    None
}

#[cfg(not(unix))]
fn try_start_systemd_service(_endpoint: &ClientEndpoint) -> Option<String> {
    None
}

fn spawn_detached_daemon(
    daemon_bin: &Path,
    endpoint: &ClientEndpoint,
    workspace: &environment_engine::CuprumWorkspaceInfo,
    log_path: &Path,
) -> Result<Child, ActivationError> {
    if let Some(parent) = log_path.parent() {
        ensure_private_dir(parent)?;
    }
    let mut log_opts = OpenOptions::new();
    log_opts.create(true).write(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        log_opts.mode(0o600);
    }
    let stdout_log = log_opts.open(log_path)?;
    let stderr_log = stdout_log.try_clone()?;

    let mut cmd = Command::new(daemon_bin);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::from(stdout_log))
        .stderr(Stdio::from(stderr_log))
        .env("CUPRUM_HOME", &workspace.root)
        .env("CUPRUM_WORKSPACE_ROOT", &workspace.root);

    match endpoint {
        ClientEndpoint::UnixSocket(sock) => {
            if let Some(parent) = sock.parent() {
                ensure_private_dir(parent)?;
            }
            cmd.env("CUPRUM_SOCKET_PATH", sock);
        }
        ClientEndpoint::WindowsNamedPipe(pipe) => {
            cmd.env("CUPRUM_WINDOWS_PIPE", pipe);
        }
    }

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::ffi::c_void;
        use std::os::windows::process::CommandExt;

        const STD_INPUT_HANDLE: u32 = (-10i32) as u32;
        const STD_OUTPUT_HANDLE: u32 = (-11i32) as u32;
        const STD_ERROR_HANDLE: u32 = (-12i32) as u32;
        const HANDLE_FLAG_INHERIT: u32 = 0x0000_0001;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

        #[link(name = "kernel32")]
        extern "system" {
            fn GetStdHandle(n_std_handle: u32) -> *mut c_void;
            fn SetHandleInformation(h_object: *mut c_void, dw_mask: u32, dw_flags: u32) -> i32;
        }
        // Prevent the long-lived daemon (or its grandchildren such as wsl.exe) from inheriting
        // the caller's stdout/stderr pipes, which would block `Command::output()` after exit.
        unsafe {
            for std_id in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
                let h = GetStdHandle(std_id);
                if !h.is_null() && h != (-1isize as *mut c_void) {
                    let _ = SetHandleInformation(h, HANDLE_FLAG_INHERIT, 0);
                }
            }
        }
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }

    cmd.spawn().map_err(|e| {
        ActivationError::DaemonStartupFailed(format!(
            "Failed spawning `{}`: {e}",
            daemon_bin.display()
        ))
    })
}

fn read_log_tail(log_path: &Path) -> String {
    let Ok(mut f) = File::open(log_path) else {
        return String::new();
    };
    let Ok(meta) = f.metadata() else {
        return String::new();
    };
    let len = meta.len();
    if len > 4096 {
        let _ = f.seek(SeekFrom::Start(len - 4096));
    }
    let mut buf = String::new();
    let _ = f.read_to_string(&mut buf);
    buf.trim().to_string()
}

fn find_check<'a>(doctor: &'a Value, name: &str) -> Option<&'a Value> {
    doctor
        .get("checks")
        .and_then(|c| c.as_array())
        .and_then(|arr| {
            arr.iter()
                .find(|item| item.get("name").and_then(|n| n.as_str()) == Some(name))
        })
}

fn extract_service_state(doctor: &Value, check_name: &str) -> ActivationExternalServiceState {
    if let Some(chk) = find_check(doctor, check_name) {
        let status = chk
            .get("status")
            .and_then(|v| v.as_str())
            .unwrap_or("UNKNOWN")
            .to_string();
        let detail = chk
            .get("detail")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        ActivationExternalServiceState { status, detail }
    } else {
        ActivationExternalServiceState {
            status: "UNKNOWN".to_string(),
            detail: "Diagnostic check not reported by daemon.".to_string(),
        }
    }
}

struct SpawnedDaemonGuard(Option<Child>);

impl SpawnedDaemonGuard {
    fn defuse(mut self) -> Option<Child> {
        self.0.take()
    }
}

impl Drop for SpawnedDaemonGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            #[cfg(windows)]
            {
                let pid = child.id().to_string();
                let _ = Command::new("taskkill")
                    .args(["/F", "/T", "/PID", &pid])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

pub async fn activate_cuprum(
    opts: &ActivationOptions,
) -> Result<ActivationReport, ActivationError> {
    check_non_root_daemon_policy()?;
    validate_debian_host()?;
    let workspace = validate_workspace()?;

    let endpoint =
        ClientEndpoint::discover(opts.explicit_socket.clone(), opts.explicit_pipe.clone());
    let _lock = ActivationLockGuard::acquire(&endpoint)?;

    let mut already_running = false;
    let mut stale_socket_recovered = false;
    let mut startup_method = "already_active".to_string();
    let mut spawned_child = SpawnedDaemonGuard(None);
    let log_path = resolve_state_dir().join("cuprumd.log");

    let mut health_val = match endpoint.call_with_wait("health_check", json!({}), 0).await {
        Ok(val) if val.get("status").and_then(|v| v.as_str()) == Some("ok") => {
            already_running = true;
            val
        }
        Ok(val) => {
            return Err(ActivationError::SubsystemFailed(format!(
                "Daemon returned unhealthy health_check payload: {val}"
            )));
        }
        Err(CliError::Rpc { code, message }) => {
            return Err(ActivationError::SubsystemFailed(format!(
                "Daemon RPC health_check failed ({code}): {message}"
            )));
        }
        Err(_) => {
            if let ClientEndpoint::UnixSocket(ref sock) = endpoint {
                stale_socket_recovered = recover_unix_socket_before_spawn(sock)?;
            }

            if let Some(systemd_mode) = try_start_systemd_service(&endpoint) {
                startup_method = systemd_mode;
            } else {
                let daemon_bin = resolve_daemon_binary()?;
                spawned_child = SpawnedDaemonGuard(Some(spawn_detached_daemon(
                    &daemon_bin,
                    &endpoint,
                    &workspace,
                    &log_path,
                )?));
                startup_method = "detached_process".to_string();
            }

            let timeout_ms = std::env::var("CUPRUM_ACTIVATE_TIMEOUT_MS")
                .ok()
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(30_000)
                .clamp(200, 120_000);
            let deadline = Instant::now() + Duration::from_millis(timeout_ms);

            loop {
                if let Some(ref mut child) = spawned_child.0 {
                    if let Ok(Some(exit_status)) = child.try_wait() {
                        let _ = spawned_child.0.take();
                        let tail = read_log_tail(&log_path);
                        let tail_msg = if tail.is_empty() {
                            String::new()
                        } else {
                            format!("\nLog tail ({}):\n{tail}", log_path.display())
                        };
                        return Err(ActivationError::DaemonStartupFailed(format!(
                            "cuprumd exited prematurely with status {exit_status}.{tail_msg}"
                        )));
                    }
                }

                if let Ok(val) = endpoint.call_with_wait("health_check", json!({}), 0).await {
                    if val.get("status").and_then(|v| v.as_str()) == Some("ok") {
                        break val;
                    }
                }

                if Instant::now() >= deadline {
                    drop(spawned_child);
                    let tail = read_log_tail(&log_path);
                    let tail_msg = if tail.is_empty() {
                        String::new()
                    } else {
                        format!("\nLog tail ({}):\n{tail}", log_path.display())
                    };
                    return Err(ActivationError::IpcTimeout(format!(
                        "Timed out after {timeout_ms}ms waiting for daemon at `{}`.{tail_msg}",
                        endpoint.endpoint_string()
                    )));
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    };

    let doctor_val = endpoint
        .call_with_wait("doctor", json!({}), 5_000)
        .await
        .map_err(|e| {
            ActivationError::SubsystemFailed(format!("doctor verification failed: {e}"))
        })?;

    // If health_check hit a busy lock before engine sampling settled, resample synchronously.
    if health_val.get("engine_state").and_then(|v| v.as_str()) == Some("not_sampled") {
        health_val = endpoint
            .call_with_wait("health_check", json!({}), 2_000)
            .await
            .map_err(|e| {
                ActivationError::SubsystemFailed(format!("health_check confirmation failed: {e}"))
            })?;
    }

    let notifications_val = endpoint
        .call_with_wait("startup_notifications", json!({}), 500)
        .await
        .ok();

    let tools_loaded = doctor_val
        .get("tools_loaded")
        .or_else(|| health_val.get("tools_loaded"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    if tools_loaded < 137 {
        return Err(ActivationError::SubsystemFailed(format!(
            "SQLite tool registry verification failed: expected >= 137 tools loaded, found {tools_loaded}."
        )));
    }

    let schema_version = doctor_val
        .get("schema_version")
        .or_else(|| health_val.get("schema_version"))
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    if schema_version < 11 {
        return Err(ActivationError::SubsystemFailed(format!(
            "SQLite schema verification failed: expected schema_version >= 11, found {schema_version}."
        )));
    }

    if let Some(ws_obj) = doctor_val.get("workspace") {
        let ws_valid = ws_obj
            .get("valid")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if !ws_valid {
            return Err(ActivationError::WorkspaceInvalid(format!(
                "Daemon reported invalid workspace state: {ws_obj}"
            )));
        }
    }

    let podman_check = find_check(&doctor_val, "rootless_podman_buildah_skopeo");
    let rootless_runtime_status = podman_check
        .and_then(|c| c.get("status"))
        .and_then(|v| v.as_str())
        .unwrap_or("UNKNOWN")
        .to_string();
    let rootless_runtime_detail = podman_check
        .and_then(|c| c.get("detail"))
        .and_then(|v| v.as_str())
        .unwrap_or("No container runtime diagnostics returned.")
        .to_string();

    if cfg!(unix)
        && rootless_runtime_status != "PASS"
        && std::env::var("CUPRUM_ACTIVATE_TEST_ALLOW_DEGRADED_PODMAN").as_deref() != Ok("1")
    {
        return Err(ActivationError::SubsystemFailed(format!(
            "Rootless Podman/Buildah/Skopeo check failed ({rootless_runtime_status}): {rootless_runtime_detail}"
        )));
    }

    if cfg!(unix) && std::env::var("CUPRUM_ACTIVATE_TEST_ALLOW_NON_DEBIAN").as_deref() != Ok("1") {
        let platform_check = find_check(&doctor_val, "linux_execution_platform");
        let platform_status = platform_check
            .and_then(|c| c.get("status"))
            .and_then(|v| v.as_str())
            .unwrap_or("FAIL");
        if platform_status != "PASS" {
            let detail = platform_check
                .and_then(|c| c.get("detail"))
                .and_then(|v| v.as_str())
                .unwrap_or("unknown");
            return Err(ActivationError::HostUnsupported(format!(
                "Daemon Linux execution platform check returned `{platform_status}`: {detail}"
            )));
        }
    }

    let google_drive = extract_service_state(&doctor_val, "google_drive_sync");
    let google_colab = extract_service_state(&doctor_val, "google_colab");
    let version = env!("CARGO_PKG_VERSION").to_string();
    let session_id = health_val
        .get("session_id")
        .and_then(|v| v.as_str())
        .unwrap_or("unknown")
        .to_string();
    let updates_available = notifications_val
        .as_ref()
        .and_then(|n| n.get("updates_available"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0);

    let distro_id = doctor_val
        .get("linux_platform")
        .and_then(|lp| lp.get("os_release"))
        .and_then(|os| os.get("id"))
        .and_then(|v| v.as_str())
        .unwrap_or("unknown");
    let distro_ver = doctor_val
        .get("linux_platform")
        .and_then(|lp| lp.get("os_release"))
        .and_then(|os| os.get("version_id"))
        .and_then(|v| v.as_str())
        .unwrap_or("rolling");
    let canonical_arch = doctor_val
        .get("architecture")
        .and_then(|a| a.get("canonical_target"))
        .and_then(|v| v.as_str())
        .unwrap_or("unknown")
        .to_string();

    let execution_environment = if cfg!(windows) {
        format!("windows-host ({distro_id})")
    } else {
        format!("{distro_id} {distro_ver}")
    };

    let report = ActivationReport {
        activated: true,
        application: "cuprum".to_string(),
        version,
        daemon_state: if already_running {
            "running (already active)".to_string()
        } else {
            "running (started)".to_string()
        },
        daemon_already_running: already_running,
        stale_socket_recovered,
        startup_method,
        endpoint: endpoint.endpoint_string(),
        session_id,
        workspace_root: workspace.root.display().to_string(),
        workspace_source: workspace.source,
        execution_environment,
        host_architecture: canonical_arch,
        tools_loaded,
        schema_version,
        podman_available: doctor_val
            .get("podman_available")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        buildah_available: doctor_val
            .get("buildah_available")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        rootless_runtime_status,
        rootless_runtime_detail,
        google_drive,
        google_colab,
        updates_available,
    };

    let _ = spawned_child.defuse();
    Ok(report)
}

#[cfg(test)]
mod unit_tests {
    use super::*;

    #[test]
    fn embedded_icon_is_valid_1024x935_png() {
        assert_eq!(png_dimensions(CUPRUM_ICON_PNG), Some((1024, 935)));
    }

    #[test]
    fn base64_matches_rfc4648_vectors() {
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
    }

    #[test]
    fn parse_activate_options_validates_flags() {
        assert_eq!(parse_activate_options(&["status".into()]).unwrap(), None);
        let opts = parse_activate_options(&[
            "--socket".into(),
            "/tmp/test.sock".into(),
            "--activate".into(),
            "--no-graphics".into(),
            "--json".into(),
        ])
        .unwrap()
        .unwrap();
        assert_eq!(opts.explicit_socket.as_deref(), Some("/tmp/test.sock"));
        assert!(opts.no_graphics);
        assert!(opts.json_output);
        assert!(parse_activate_options(&["--activate".into(), "--bogus".into()]).is_err());
    }

    #[test]
    fn rendering_switches_between_kitty_apc_and_ansi_fallback() {
        let rep = ActivationReport {
            activated: true,
            application: "cuprum".into(),
            version: "0.1.0".into(),
            daemon_state: "running (started)".into(),
            daemon_already_running: false,
            stale_socket_recovered: false,
            startup_method: "detached_process".into(),
            endpoint: "/run/cuprum/cuprum.sock".into(),
            session_id: "sess-123".into(),
            workspace_root: "/opt/cuprum".into(),
            workspace_source: "CUPRUM_HOME".into(),
            execution_environment: "debian 13".into(),
            host_architecture: "amd64".into(),
            tools_loaded: 137,
            schema_version: 11,
            podman_available: true,
            buildah_available: true,
            rootless_runtime_status: "PASS".into(),
            rootless_runtime_detail: "podman=true".into(),
            google_drive: ActivationExternalServiceState {
                status: "NOT CONFIGURED".into(),
                detail: "local-first mode active".into(),
            },
            google_colab: ActivationExternalServiceState {
                status: "NOT CONFIGURED".into(),
                detail: "not authenticated".into(),
            },
            updates_available: 0,
        };

        let mut plain_buf = Vec::new();
        render_activation_output_to_writer(
            &mut plain_buf,
            &rep,
            &ActivationOptions::default(),
            false,
        )
        .unwrap();
        let plain_str = String::from_utf8(plain_buf).unwrap();
        assert!(
            !plain_str.contains("\x1b_G"),
            "non-TTY must not emit Kitty APC"
        );
        assert!(plain_str.contains("[Cuprum]"));
        assert!(plain_str.contains("Platform Active"));

        // Direct Kitty protocol payload check
        let mut kitty_buf = Vec::new();
        render_kitty_logo_to_writer(&mut kitty_buf).unwrap();
        let kitty_str = String::from_utf8(kitty_buf).unwrap();
        assert!(kitty_str.starts_with("\x1b_Ga=T,f=100"));
        assert!(kitty_str.contains("\x1b\\"));
    }
}
