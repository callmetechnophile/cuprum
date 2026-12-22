//! Real process execution layer for Podman containers and Buildah image builds.

pub mod pbs_podman;

use environment_engine::{ArchitecturePreflightGate, CanonicalArch};
use registry_engine::ToolRecord;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ContainerError {
    #[error("refused to launch unrelated container `{requested}` when active category image is `{expected}`")]
    UnrelatedContainerRejected { requested: String, expected: String },
    #[error("proprietary tool `{0}` cannot be bundled into automated container builds")]
    ProprietaryRedistributionBlocked(String),
    #[error("privileged container execution denied for `{0}` without explicit authorization")]
    PrivilegedDenied(String),
    #[error("Containerfile validation failed for `{0}`: {1}")]
    InvalidContainerfile(String, String),
    #[error("process execution timed out after {0}s")]
    Timeout(u64),
    #[error("process execution cancelled")]
    Cancelled,
    #[error("container retention policy `{0:?}` prevented removal")]
    RetentionBlocked(ContainerRetentionPolicy),
    #[error("command `{0}` failed: {1}")]
    RuntimeFailure(String, String),
    #[error("architecture mismatch for `{target}`: {reason}")]
    ArchitectureMismatch { target: String, reason: String },
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContainerRetentionPolicy {
    RemoveAfterSuccess,
    KeepOnFailure,
    AlwaysKeep,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResourceLimits {
    pub memory_mb: u64,
    pub cpu_cores: f64,
}

#[derive(Debug, Clone, Copy)]
pub struct StagedBuildSpec<'a> {
    pub build_args: &'a [(&'a str, &'a str)],
    pub labels: &'a [(&'a str, &'a str)],
    pub target_arch: Option<&'a CanonicalArch>,
    pub timeout: Duration,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LocalImageInfo {
    pub image_name: String,
    pub digest: Option<String>,
    #[serde(default)]
    pub image_id: Option<String>,
    #[serde(default)]
    pub manifest_digest: Option<String>,
    #[serde(default)]
    pub repo_digests: Vec<String>,
    #[serde(default)]
    pub size_bytes: Option<u64>,
    #[serde(default)]
    pub architecture: Option<String>,
    #[serde(default)]
    pub os: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkAccessProfile {
    #[default]
    None,
    RestrictedEgress,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NetworkAuthorizationGrant {
    pub granted: bool,
    pub actor: String,
    pub project_id: String,
    pub tool_id: String,
    pub tool_digest: Option<String>,
    pub profile: NetworkAccessProfile,
    pub allowed_destinations: Vec<String>,
    pub expires_at: Option<String>,
    pub revoked: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PrivilegedExecutionApproval {
    pub approved: bool,
    pub reason: String,
    pub approved_by: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NetworkDecisionAudit {
    pub requested: bool,
    pub allowed: bool,
    pub effective_profile: NetworkAccessProfile,
    pub reason: String,
    pub approved_destinations: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HardwarePassthroughSpec {
    pub explicit_grant: bool,
    pub device_nodes: Vec<String>,
    pub cdi_devices: Vec<String>,
    pub group_adds: Vec<String>,
    pub allow_gpu_cuda: bool,
    pub allow_dri: bool,
    pub allow_gui: bool,
    #[serde(default)]
    pub network_grant: Option<NetworkAuthorizationGrant>,
    #[serde(default)]
    pub network_actor: Option<String>,
    #[serde(default)]
    pub network_project_id: Option<String>,
    #[serde(default)]
    pub privileged_approval: Option<PrivilegedExecutionApproval>,
    #[serde(default)]
    pub global_deny_privileged: bool,
}

/// Validates CDI device identifiers (`<vendor.domain>/<class>=<id>`) strictly separated from host
/// filesystem device paths (`AUD-004`).
pub fn validate_cdi_device_id(raw: &str) -> Result<String, ContainerError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('/')
        || trimmed.contains("..")
        || trimmed.contains(':')
        || trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(ContainerError::RuntimeFailure(
            "cdi validation".to_string(),
            format!("Unsafe CDI identifier `{raw}`"),
        ));
    }
    let Some(id_part) = trimmed.strip_prefix("nvidia.com/gpu=") else {
        return Err(ContainerError::RuntimeFailure(
            "cdi validation".to_string(),
            format!("Unsupported CDI identifier `{raw}` (expected nvidia.com/gpu=<id>)"),
        ));
    };
    if id_part.is_empty()
        || !id_part
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err(ContainerError::RuntimeFailure(
            "cdi validation".to_string(),
            format!("Invalid CDI device selector `{raw}`"),
        ));
    }
    Ok(trimmed.to_string())
}

fn is_ascii_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// Strictly validates host hardware device node paths using exact numeric grammars rather than
/// broad string prefixes (`AUD-004`).
pub fn validate_device_node_path(raw: &str) -> Result<String, ContainerError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains("..")
        || trimmed.contains(':')
        || trimmed.contains('\0')
        || trimmed.contains('\n')
        || trimmed.contains('\r')
        || trimmed.chars().any(char::is_whitespace)
    {
        return Err(ContainerError::RuntimeFailure(
            "device passthrough validation".to_string(),
            format!("Unsafe device path `{raw}`"),
        ));
    }

    let valid_exact = matches!(
        trimmed,
        "/dev/dxg"
            | "/dev/kfd"
            | "/dev/nvidiactl"
            | "/dev/nvidia-uvm"
            | "/dev/nvidia-uvm-tools"
            | "/dev/nvidia-modeset"
    );
    let valid_indexed = trimmed
        .strip_prefix("/dev/nvidia")
        .is_some_and(is_ascii_digits)
        || trimmed
            .strip_prefix("/dev/dri/card")
            .is_some_and(is_ascii_digits)
        || trimmed
            .strip_prefix("/dev/dri/renderD")
            .is_some_and(is_ascii_digits)
        || trimmed
            .strip_prefix("/dev/ttyUSB")
            .is_some_and(is_ascii_digits)
        || trimmed
            .strip_prefix("/dev/ttyACM")
            .is_some_and(is_ascii_digits)
        || trimmed
            .strip_prefix("/dev/video")
            .is_some_and(is_ascii_digits);
    let valid_usb = trimmed.strip_prefix("/dev/bus/usb/").is_some_and(|rest| {
        let mut segs = rest.split('/');
        matches!(
            (segs.next(), segs.next(), segs.next()),
            (Some(bus), Some(dev), None)
                if bus.len() == 3 && dev.len() == 3 && is_ascii_digits(bus) && is_ascii_digits(dev)
        )
    });

    if !(valid_exact || valid_indexed || valid_usb) {
        return Err(ContainerError::RuntimeFailure(
            "device passthrough validation".to_string(),
            format!("Device `{raw}` is outside the strict engineering hardware allowlist"),
        ));
    }
    Ok(trimmed.to_string())
}

/// Validates device-node grammar and, when the path exists on the host, inspects `symlink_metadata`
/// to reject symlinks and non-device files (`AUD-004`).
pub fn validate_host_device_node(raw: &str) -> Result<String, ContainerError> {
    let clean = validate_device_node_path(raw)?;
    let p = Path::new(&clean);
    if let Ok(meta) = std::fs::symlink_metadata(p) {
        if meta.file_type().is_symlink() {
            return Err(ContainerError::RuntimeFailure(
                "device passthrough validation".to_string(),
                format!("Refusing symlinked hardware device `{clean}`"),
            ));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::FileTypeExt;
            let ft = meta.file_type();
            if !ft.is_char_device() && !ft.is_block_device() {
                return Err(ContainerError::RuntimeFailure(
                    "device passthrough validation".to_string(),
                    format!("Host path `{clean}` is not a character or block device"),
                ));
            }
        }
    }
    Ok(clean)
}

pub fn validate_group_add(raw: &str) -> Result<String, ContainerError> {
    let trimmed = raw.trim();
    if matches!(
        trimmed,
        "video" | "render" | "dialout" | "plugdev" | "audio" | "keep-groups"
    ) {
        Ok(trimmed.to_string())
    } else {
        Err(ContainerError::RuntimeFailure(
            "group-add validation".to_string(),
            format!("Group `{raw}` is not in the hardware device group allowlist"),
        ))
    }
}

pub fn normalize_sha256_id(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "<none>" {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix("sha256:") {
        let hex = rest.trim();
        (!hex.is_empty()).then(|| format!("sha256:{hex}"))
    } else if trimmed.len() >= 12 && trimmed.chars().all(|c| c.is_ascii_hexdigit()) {
        Some(format!("sha256:{trimmed}"))
    } else {
        Some(trimmed.to_string())
    }
}

#[derive(Debug)]
pub struct ImageOpLockGuard {
    _in_proc: MutexGuard<'static, ()>,
    lock_file: PathBuf,
    nonce: u64,
}

impl Drop for ImageOpLockGuard {
    fn drop(&mut self) {
        let should_remove = match std::fs::read_to_string(&self.lock_file) {
            Ok(content) => content
                .lines()
                .find_map(|l| l.strip_prefix("nonce="))
                .and_then(|v| v.trim().parse::<u64>().ok())
                .is_none_or(|n| n == self.nonce),
            Err(_) => true,
        };
        if should_remove {
            let _ = std::fs::remove_file(&self.lock_file);
        }
    }
}

fn parse_lock_pid(lock_file: &Path) -> Option<u32> {
    let raw = std::fs::read_to_string(lock_file).ok()?;
    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("pid=") {
            if let Ok(pid) = rest.trim().parse::<u32>() {
                return Some(pid);
            }
        }
    }
    None
}

/// Acquires an exclusive cross-process and in-process lock for container/image mutations under `lock_dir`.
/// Dead-PID stale locks are reclaimed immediately without waiting for file mtime expiration.
pub fn acquire_image_op_lock_in(
    lock_dir: &Path,
    key: &str,
    timeout: Duration,
) -> Result<ImageOpLockGuard, ContainerError> {
    static LOCK_MAP: OnceLock<Mutex<HashMap<String, &'static Mutex<()>>>> = OnceLock::new();
    static NONCE_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

    let sanitized: String = key
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    std::fs::create_dir_all(lock_dir)?;
    let lock_file = lock_dir.join(format!("{sanitized}.lock"));
    let mutex_key = lock_file.to_string_lossy().into_owned();
    let mutex_ref: &'static Mutex<()> = {
        let map_mutex = LOCK_MAP.get_or_init(|| Mutex::new(HashMap::new()));
        let mut map = map_mutex.lock().unwrap_or_else(|e| e.into_inner());
        map.entry(mutex_key)
            .or_insert_with(|| Box::leak(Box::new(Mutex::new(()))))
    };

    let deadline = Instant::now() + timeout;
    let in_proc_guard = loop {
        match mutex_ref.try_lock() {
            Ok(g) => break g,
            Err(std::sync::TryLockError::Poisoned(e)) => break e.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => {
                if Instant::now() >= deadline {
                    return Err(ContainerError::RuntimeFailure(
                        format!("lock {sanitized}"),
                        format!(
                            "Timed out waiting for in-process concurrent lock `{}`",
                            lock_file.display()
                        ),
                    ));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    };

    loop {
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&lock_file)
        {
            Ok(mut f) => {
                use std::io::Write;
                let nonce = NONCE_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                writeln!(f, "pid={}\nnonce={nonce}", std::process::id())?;
                return Ok(ImageOpLockGuard {
                    _in_proc: in_proc_guard,
                    lock_file,
                    nonce,
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let mut reclaimed = false;
                let holder_pid = parse_lock_pid(&lock_file);
                if let Some(pid) = holder_pid {
                    if !ContainerManager::is_pid_alive(pid) {
                        let _ = std::fs::remove_file(&lock_file);
                        reclaimed = true;
                    }
                } else if let Ok(meta) = std::fs::metadata(&lock_file) {
                    if meta
                        .modified()
                        .ok()
                        .and_then(|m| m.elapsed().ok())
                        .is_some_and(|el| el > Duration::from_secs(5))
                    {
                        let _ = std::fs::remove_file(&lock_file);
                        reclaimed = true;
                    }
                }
                if !reclaimed {
                    if let Ok(meta) = std::fs::metadata(&lock_file) {
                        if meta
                            .modified()
                            .ok()
                            .and_then(|m| m.elapsed().ok())
                            .is_some_and(|el| el > Duration::from_secs(1800))
                        {
                            let _ = std::fs::remove_file(&lock_file);
                            reclaimed = true;
                        }
                    }
                }
                if reclaimed {
                    continue;
                }
                if Instant::now() >= deadline {
                    let holder_desc = holder_pid
                        .map(|p| format!(" (held by live PID {p})"))
                        .unwrap_or_default();
                    return Err(ContainerError::RuntimeFailure(
                        format!("lock {sanitized}"),
                        format!(
                            "Timed out waiting for concurrent lock `{}`{holder_desc}",
                            lock_file.display()
                        ),
                    ));
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(e) => return Err(ContainerError::Io(e)),
        }
    }
}

pub fn acquire_image_op_lock(key: &str) -> Result<ImageOpLockGuard, ContainerError> {
    let lock_dir = std::env::temp_dir().join("cuprum-locks");
    acquire_image_op_lock_in(&lock_dir, key, Duration::from_secs(2))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContainerInvocationPlan {
    pub binary: String,
    pub args: Vec<String>,
    pub category_image: String,
    pub isolated_volumes: Vec<String>,
    pub rootless: bool,
    #[serde(default)]
    pub network_decision: Option<NetworkDecisionAudit>,
    #[serde(default)]
    pub effective_privileges: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProcessExecutionResult {
    pub pid: u32,
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
    pub duration_ms: u128,
}

pub const MAX_PIPE_CAPTURE_BYTES: usize = 16 * 1024 * 1024;

#[cfg(unix)]
fn send_unix_signal(pid: u32, signal: libc::c_int) -> bool {
    if pid == 0 || pid > i32::MAX as u32 {
        return false;
    }
    let raw_pid = pid as libc::pid_t;
    let pgid = -raw_pid;
    // SAFETY: `raw_pid` is strictly positive (1..=i32::MAX), so `pgid` targets only that process
    // group and never special values `0` or `-1`.
    let pg_ok = unsafe { libc::kill(pgid, signal) == 0 };
    if pg_ok {
        return true;
    }
    // SAFETY: `raw_pid` is a validated positive PID.
    unsafe { libc::kill(raw_pid, signal) == 0 }
}

/// Immediately terminates `pid` (and its process group on Unix, or `/T /F` tree on Windows).
#[cfg(unix)]
pub fn terminate_process_tree(pid: u32) {
    let _ = send_unix_signal(pid, libc::SIGKILL);
}

#[cfg(unix)]
fn wait_for_process_group_quiesce(pgid: u32, max_wait: Duration) {
    if pgid == 0 || pgid > i32::MAX as u32 {
        return;
    }
    let deadline = Instant::now() + max_wait;
    let pgid_i32 = pgid as i32;
    loop {
        let mut any_live = false;
        if let Ok(entries) = std::fs::read_dir("/proc") {
            for entry in entries.flatten() {
                let name = entry.file_name();
                let Some(name_str) = name.to_str() else {
                    continue;
                };
                if !name_str.bytes().all(|b| b.is_ascii_digit()) {
                    continue;
                }
                if let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) {
                    if let Some(rparen) = stat.rfind(')') {
                        let fields: Vec<&str> = stat[rparen + 1..].split_whitespace().collect();
                        // fields[0]=state, fields[2]=pgrp
                        if fields.len() >= 3 {
                            let state = fields[0].chars().next().unwrap_or('?');
                            let pgrp = fields[2].parse::<i32>().unwrap_or(0);
                            if pgrp == pgid_i32 && !matches!(state, 'Z' | 'X') {
                                any_live = true;
                                break;
                            }
                        }
                    }
                }
            }
        } else {
            any_live = unsafe { libc::kill(-pgid_i32, 0) } == 0;
        }
        if !any_live || Instant::now() >= deadline {
            break;
        }
        let _ = unsafe { libc::kill(-pgid_i32, libc::SIGKILL) };
        std::thread::sleep(Duration::from_millis(5));
    }
}

type LineCallback = Arc<dyn Fn(&str, bool) + Send + Sync>;

const MAX_STREAM_LINE_BYTES: usize = 8192;

/// Drains a child pipe in fixed-size reads. Both total capture and individual streamed
/// lines are bounded, even when a child emits an arbitrarily long line without a newline.
fn spawn_pipe_reader_streaming<R: Read + Send + 'static>(
    pipe: Option<R>,
    is_stderr: bool,
    on_line: LineCallback,
) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let Some(mut reader) = pipe else {
            return String::new();
        };
        let mut full_buf = Vec::new();
        let mut chunk = [0u8; 8192];
        let mut line = Vec::with_capacity(MAX_STREAM_LINE_BYTES);
        let mut line_truncated = false;

        let emit_line = |bytes: &[u8], truncated: bool| {
            if bytes.is_empty() && !truncated {
                return;
            }
            let mut text = String::from_utf8_lossy(bytes).into_owned();
            while text.ends_with('\n') || text.ends_with('\r') {
                text.pop();
            }
            if truncated {
                text.push_str("...[truncated]");
            }
            on_line(&text, is_stderr);
        };

        loop {
            let count = match reader.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            };

            if full_buf.len() < MAX_PIPE_CAPTURE_BYTES {
                let take = count.min(MAX_PIPE_CAPTURE_BYTES - full_buf.len());
                full_buf.extend_from_slice(&chunk[..take]);
            }

            for byte in &chunk[..count] {
                if *byte == b'\n' {
                    emit_line(&line, line_truncated);
                    line.clear();
                    line_truncated = false;
                } else if line.len() < MAX_STREAM_LINE_BYTES {
                    line.push(*byte);
                } else {
                    line_truncated = true;
                }
            }
        }

        if !line.is_empty() || line_truncated {
            emit_line(&line, line_truncated);
        }
        String::from_utf8_lossy(&full_buf).into_owned()
    })
}

/// Executes external binaries with argument arrays (never shell string interpolation),
/// draining stdout/stderr concurrently on background threads to prevent OS pipe deadlocks.
pub fn execute_command_with_timeout(
    binary: &str,
    args: &[String],
    working_dir: Option<&Path>,
    env_vars: &[(String, String)],
    timeout: Duration,
) -> Result<ProcessExecutionResult, ContainerError> {
    execute_command_with_timeout_hook(binary, args, working_dir, env_vars, timeout, |_| {})
}

/// Variant of `execute_command_with_timeout` invoking `on_spawn(pid)` as soon as the child starts.
pub fn execute_command_with_timeout_hook<F: FnOnce(u32)>(
    binary: &str,
    args: &[String],
    working_dir: Option<&Path>,
    env_vars: &[(String, String)],
    timeout: Duration,
    on_spawn: F,
) -> Result<ProcessExecutionResult, ContainerError> {
    execute_command_with_timeout_streaming(
        binary,
        args,
        working_dir,
        env_vars,
        timeout,
        on_spawn,
        |_, _| {},
    )
}

/// Variant of `execute_command_with_timeout_hook` invoking `on_line(line, is_stderr)` incrementally while running.
pub fn execute_command_with_timeout_streaming<F, L>(
    binary: &str,
    args: &[String],
    working_dir: Option<&Path>,
    env_vars: &[(String, String)],
    timeout: Duration,
    on_spawn: F,
    on_line: L,
) -> Result<ProcessExecutionResult, ContainerError>
where
    F: FnOnce(u32),
    L: Fn(&str, bool) + Send + Sync + 'static,
{
    execute_command_with_timeout_streaming_and_cancel(
        binary,
        args,
        working_dir,
        env_vars,
        timeout,
        on_spawn,
        on_line,
        || false,
    )
}

/// Variant of `execute_command_with_timeout_streaming` checking `should_cancel()` before spawn and while waiting.
#[allow(clippy::too_many_arguments)]
pub fn execute_command_with_timeout_streaming_and_cancel<F, L, C>(
    binary: &str,
    args: &[String],
    working_dir: Option<&Path>,
    env_vars: &[(String, String)],
    timeout: Duration,
    on_spawn: F,
    on_line: L,
    should_cancel: C,
) -> Result<ProcessExecutionResult, ContainerError>
where
    F: FnOnce(u32),
    L: Fn(&str, bool) + Send + Sync + 'static,
    C: Fn() -> bool,
{
    if should_cancel() {
        return Err(ContainerError::Cancelled);
    }

    let mut cmd = Command::new(binary);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    for (k, _) in std::env::vars_os() {
        let key_lossy = k.to_string_lossy();
        if is_sensitive_host_env_key(&key_lossy) {
            cmd.env_remove(&k);
        }
    }

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }

    if let Some(dir) = working_dir {
        cmd.current_dir(dir);
    }
    for (k, v) in env_vars {
        cmd.env(k, v);
    }

    let start = Instant::now();
    let mut child = cmd
        .spawn()
        .map_err(|e| ContainerError::RuntimeFailure(binary.to_string(), e.to_string()))?;
    let pid = child.id();
    on_spawn(pid);

    let line_cb: LineCallback = Arc::new(on_line);
    let out_handle = spawn_pipe_reader_streaming(child.stdout.take(), false, Arc::clone(&line_cb));
    let err_handle = spawn_pipe_reader_streaming(child.stderr.take(), true, line_cb);

    loop {
        if should_cancel() {
            terminate_process_tree(pid);
            let _ = child.kill();
            let _ = child.wait();
            #[cfg(unix)]
            wait_for_process_group_quiesce(pid, Duration::from_millis(500));
            let _ = out_handle.join();
            let _ = err_handle.join();
            return Err(ContainerError::Cancelled);
        }
        match child.try_wait()? {
            Some(status) => {
                // A command is the whole process group, not only its leader. If descendants
                // outlive the leader and inherited either pipe, joining readers would hang
                // forever and bypass the configured timeout. Reap the remaining group before
                // waiting for EOF on the captured pipes.
                #[cfg(unix)]
                if ContainerManager::is_process_group_alive(pid) {
                    terminate_process_tree(pid);
                    wait_for_process_group_quiesce(pid, Duration::from_millis(500));
                }
                let stdout_buf = out_handle.join().unwrap_or_default();
                let stderr_buf = err_handle.join().unwrap_or_default();
                return Ok(ProcessExecutionResult {
                    pid,
                    exit_code: status.code().unwrap_or(-1),
                    stdout: stdout_buf,
                    stderr: stderr_buf,
                    timed_out: false,
                    duration_ms: start.elapsed().as_millis(),
                });
            }
            None => {
                if start.elapsed() >= timeout {
                    terminate_process_tree(pid);
                    let _ = child.kill();
                    let _ = child.wait();
                    #[cfg(unix)]
                    wait_for_process_group_quiesce(pid, Duration::from_millis(500));
                    let _ = out_handle.join();
                    let _ = err_handle.join();
                    return Err(ContainerError::Timeout(timeout.as_secs()));
                }
                std::thread::sleep(Duration::from_millis(15));
            }
        }
    }
}

/// Validates a Containerfile before passing it to Buildah (strictly blocking `-march=native` unless opted in).
pub fn validate_containerfile(path: &Path) -> Result<Vec<String>, ContainerError> {
    validate_portable_containerfile(path, false)
}

pub fn validate_portable_containerfile(
    path: &Path,
    allow_native_march: bool,
) -> Result<Vec<String>, ContainerError> {
    if !path.exists() {
        return Err(ContainerError::InvalidContainerfile(
            path.display().to_string(),
            "Containerfile does not exist".to_string(),
        ));
    }
    let content = std::fs::read_to_string(path)?;
    let mut from_lines = Vec::new();
    let mut warnings = Vec::new();
    for line in content.lines() {
        let trimmed = line.trim();
        let lower = trimmed.to_ascii_lowercase();
        if !trimmed.starts_with('#')
            && !allow_native_march
            && (lower.contains("-march=native") || lower.contains("-mtune=native"))
        {
            return Err(ContainerError::InvalidContainerfile(
                path.display().to_string(),
                "Portable builds forbid `-march=native` / `-mtune=native`; target explicit ISA baselines instead.".to_string(),
            ));
        }
        if trimmed.to_ascii_uppercase().starts_with("FROM ") {
            from_lines.push(trimmed.to_string());
            if !trimmed.contains("@sha256:") {
                warnings.push(format!(
                    "Base image `{trimmed}` is not pinned by @sha256 digest."
                ));
            }
        }
    }
    if from_lines.is_empty() {
        return Err(ContainerError::InvalidContainerfile(
            path.display().to_string(),
            "Missing required FROM instruction".to_string(),
        ));
    }
    Ok(warnings)
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContainerfileSchemaLabels {
    pub schema_sha256: Option<String>,
    pub pod_spec_sha256: Option<String>,
    pub category_pod_sha256: Option<String>,
    pub pod_buildable: Option<bool>,
}

fn extract_label_attr(line: &str, key: &str) -> Option<String> {
    let needle = format!("{key}=\"");
    let pos = line.find(&needle)?;
    let rest = &line[pos + needle.len()..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

pub fn parse_containerfile_schema_labels(path: &Path) -> ContainerfileSchemaLabels {
    let Ok(content) = std::fs::read_to_string(path) else {
        return ContainerfileSchemaLabels::default();
    };
    let mut out = ContainerfileSchemaLabels::default();
    for line in content.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with("LABEL ") {
            continue;
        }
        if let Some(v) = extract_label_attr(trimmed, "org.cuprum.schema_sha256") {
            out.schema_sha256 = Some(v);
        }
        if let Some(v) = extract_label_attr(trimmed, "org.cuprum.pod_spec_sha256") {
            out.pod_spec_sha256 = Some(v);
        }
        if let Some(v) = extract_label_attr(trimmed, "org.cuprum.category_pod_sha256") {
            out.category_pod_sha256 = Some(v);
        }
        if let Some(v) = extract_label_attr(trimmed, "org.cuprum.pod_buildable") {
            out.pod_buildable = match v.as_str() {
                "true" => Some(true),
                "false" => Some(false),
                _ => None,
            };
        }
    }
    out
}

/// Validates a Containerfile's portability AND ensures any schema/pod hashes match expected schema provenance.
pub fn verify_containerfile_matches_schema(
    path: &Path,
    expected_schema_sha256: Option<&str>,
    expected_pod_sha256: Option<&str>,
    is_per_tool: bool,
) -> Result<ContainerfileSchemaLabels, ContainerError> {
    let _ = validate_portable_containerfile(path, false)?;
    let labels = parse_containerfile_schema_labels(path);
    if let (Some(exp_schema), Some(got_schema)) =
        (expected_schema_sha256, labels.schema_sha256.as_deref())
    {
        if exp_schema != got_schema {
            return Err(ContainerError::InvalidContainerfile(
                path.display().to_string(),
                format!(
                    "Containerfile org.cuprum.schema_sha256 `{got_schema}` drifted from schema `{exp_schema}`; run `cuprum schema sync`."
                ),
            ));
        }
    }
    if is_per_tool {
        if let (Some(exp_pod), Some(got_pod)) =
            (expected_pod_sha256, labels.pod_spec_sha256.as_deref())
        {
            if !exp_pod.is_empty() && exp_pod != got_pod {
                return Err(ContainerError::InvalidContainerfile(
                    path.display().to_string(),
                    format!(
                        "Containerfile org.cuprum.pod_spec_sha256 `{got_pod}` drifted from schema pod_spec `{exp_pod}`; run `cuprum schema sync`."
                    ),
                ));
            }
        }
    }
    Ok(labels)
}

#[derive(Debug, Default)]
pub struct ContainerManager {
    active_category_images: HashSet<String>,
    installed_tools_by_image: HashMap<String, HashSet<String>>,
}

impl ContainerManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_podman_available() -> bool {
        Command::new("podman")
            .arg("--version")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }

    pub fn podman_version() -> Result<String, ContainerError> {
        let res = execute_command_with_timeout(
            "podman",
            &["--version".to_string()],
            None,
            &[],
            Duration::from_secs(10),
        )?;
        if res.exit_code != 0 {
            return Err(ContainerError::RuntimeFailure(
                "podman".to_string(),
                res.stderr,
            ));
        }
        Ok(res.stdout.trim().to_string())
    }

    pub fn pull_image(
        &self,
        image: &str,
        timeout: Duration,
    ) -> Result<ProcessExecutionResult, ContainerError> {
        execute_command_with_timeout(
            "podman",
            &["pull".to_string(), image.to_string()],
            None,
            &[],
            timeout,
        )
    }

    fn is_forbidden_system_mount(path_str: &str) -> bool {
        let norm = path_str.trim_end_matches('/');
        if norm.is_empty() {
            return true;
        }
        const FORBIDDEN_EXACT: &[&str] = &[
            "/etc", "/proc", "/sys", "/dev", "/boot", "/root", "/var", "/usr", "/bin", "/sbin",
            "/lib", "/lib64", "/run",
        ];
        if FORBIDDEN_EXACT.contains(&norm) {
            return true;
        }
        const FORBIDDEN_PREFIXES: &[&str] = &[
            "/etc/", "/proc/", "/sys/", "/dev/", "/boot/", "/root/", "/var/run", "/var/lib",
            "/usr/", "/bin/", "/sbin/",
        ];
        FORBIDDEN_PREFIXES.iter().any(|p| norm.starts_with(p))
    }

    fn validate_host_mount_dir(project_host_dir: &str) -> Result<(), ContainerError> {
        let trimmed = project_host_dir.trim();
        if trimmed.is_empty()
            || trimmed.contains(':')
            || trimmed.contains('\0')
            || trimmed.contains('\n')
            || trimmed.contains('\r')
            || trimmed.starts_with('-')
        {
            return Err(ContainerError::RuntimeFailure(
                "podman mount validation".to_string(),
                format!("Invalid or unsafe project host directory `{project_host_dir}`"),
            ));
        }
        if Self::is_forbidden_system_mount(trimmed) {
            return Err(ContainerError::RuntimeFailure(
                "podman mount validation".to_string(),
                format!("Refusing to mount sensitive host system path `{project_host_dir}`"),
            ));
        }
        let path = Path::new(trimmed);
        if path.exists() {
            if let Ok(canon) = std::fs::canonicalize(path) {
                let canon_str = canon.to_string_lossy();
                if Self::is_forbidden_system_mount(&canon_str) {
                    return Err(ContainerError::RuntimeFailure(
                        "podman mount validation".to_string(),
                        format!(
                            "Canonical project host directory `{canon_str}` resolves to sensitive host path"
                        ),
                    ));
                }
            }
        }
        Ok(())
    }

    pub fn plan_podman_run(
        &self,
        tool: &ToolRecord,
        project_host_dir: &str,
        limits: &ResourceLimits,
        command: &[String],
        explicit_privilege_grant: bool,
    ) -> Result<ContainerInvocationPlan, ContainerError> {
        let default_image = format!("localhost/{}:latest", tool.container.category_image);
        self.plan_podman_run_with_image(
            tool,
            &default_image,
            project_host_dir,
            limits,
            command,
            explicit_privilege_grant,
        )
    }

    pub fn plan_podman_run_for_repo(
        &self,
        repo_root: &Path,
        tool: &ToolRecord,
        project_host_dir: &str,
        limits: &ResourceLimits,
        command: &[String],
        explicit_privilege_grant: bool,
    ) -> Result<ContainerInvocationPlan, ContainerError> {
        let (image_ref, _, _) = Self::resolve_image_ref_for_tool(
            repo_root,
            &tool.container.category_image,
            &tool.tool_id,
        );
        self.plan_podman_run_with_image(
            tool,
            &image_ref,
            project_host_dir,
            limits,
            command,
            explicit_privilege_grant,
        )
    }

    pub fn split_image_name_tag(image_ref: &str) -> (&str, &str) {
        let last_slash = image_ref.rfind('/');
        let tag_colon = image_ref.rfind(':');
        match (last_slash, tag_colon) {
            (Some(s), Some(c)) if c > s => (&image_ref[..c], &image_ref[c + 1..]),
            (None, Some(c)) => (&image_ref[..c], &image_ref[c + 1..]),
            _ => (image_ref, "latest"),
        }
    }

    pub fn plan_podman_run_with_image(
        &self,
        tool: &ToolRecord,
        image_ref: &str,
        project_host_dir: &str,
        limits: &ResourceLimits,
        command: &[String],
        explicit_privilege_grant: bool,
    ) -> Result<ContainerInvocationPlan, ContainerError> {
        let hw = HardwarePassthroughSpec {
            explicit_grant: explicit_privilege_grant,
            allow_gui: tool.container.gui_required && explicit_privilege_grant,
            ..Default::default()
        };
        self.plan_podman_run_with_hardware(tool, image_ref, project_host_dir, limits, command, &hw)
    }

    pub fn plan_podman_run_with_hardware(
        &self,
        tool: &ToolRecord,
        image_ref: &str,
        project_host_dir: &str,
        limits: &ResourceLimits,
        command: &[String],
        hw: &HardwarePassthroughSpec,
    ) -> Result<ContainerInvocationPlan, ContainerError> {
        if tool.proprietary_restrictions.is_proprietary
            && !tool.proprietary_restrictions.redistribution_allowed
        {
            return Err(ContainerError::ProprietaryRedistributionBlocked(
                tool.tool_id.clone(),
            ));
        }
        if tool.container.privileged {
            if hw.global_deny_privileged {
                return Err(ContainerError::PrivilegedDenied(format!(
                    "{} (privileged mode is globally prohibited by policy)",
                    tool.tool_id
                )));
            }
            let Some(ref priv_app) = hw.privileged_approval else {
                return Err(ContainerError::PrivilegedDenied(format!(
                    "{} (full --privileged mode requires a separate high-risk approval, not hw.explicit_grant)",
                    tool.tool_id
                )));
            };
            if !priv_app.approved || priv_app.reason.trim().is_empty() {
                return Err(ContainerError::PrivilegedDenied(format!(
                    "{} (privileged approval missing confirmed consent/reason)",
                    tool.tool_id
                )));
            }
        }
        if (!hw.device_nodes.is_empty()
            || !hw.cdi_devices.is_empty()
            || hw.allow_gpu_cuda
            || hw.allow_dri)
            && !hw.explicit_grant
        {
            return Err(ContainerError::PrivilegedDenied(format!(
                "{} (hardware passthrough requires explicit grant)",
                tool.tool_id
            )));
        }
        Self::enforce_hardware_access(tool, hw.explicit_grant)?;
        Self::validate_host_mount_dir(project_host_dir)?;
        let image = &tool.container.category_image;
        let resolved_ref = if image_ref.contains('/') || image_ref.contains(':') {
            image_ref.to_string()
        } else {
            format!("localhost/{image_ref}:latest")
        };
        let mut args = vec![
            "run".to_string(),
            "--rm".to_string(),
            format!("--memory={}m", limits.memory_mb),
            format!("--cpus={:.2}", limits.cpu_cores),
            "--pids-limit=512".to_string(),
            "-v".to_string(),
            format!("{project_host_dir}:/workspace:Z"),
            "-w".to_string(),
            "/workspace".to_string(),
        ];

        let mut effective_privileges = Vec::new();
        if tool.container.privileged {
            args.push("--privileged".to_string());
            effective_privileges.push("privileged".to_string());
        } else {
            args.push("--cap-drop=ALL".to_string());
            args.push("--security-opt=no-new-privileges".to_string());
        }

        // P0.3: Replace metadata `CUPRUM_ALLOW_NETWORK=1` with typed runtime authorization.
        let metadata_bypass = tool
            .container
            .environment_variables
            .iter()
            .any(|v| v.starts_with("CUPRUM_ALLOW_NETWORK="));
        if metadata_bypass {
            return Err(ContainerError::RuntimeFailure(
                "network policy".to_string(),
                format!(
                    "tool `{}` carries legacy `CUPRUM_ALLOW_NETWORK` metadata bypass; typed authorized network policy required",
                    tool.tool_id
                ),
            ));
        }

        let network_requested = tool.container.network_requested
            || hw.network_grant.as_ref().is_some_and(|g| g.granted);
        let network_decision = if !network_requested {
            args.push("--network=none".to_string());
            NetworkDecisionAudit {
                requested: false,
                allowed: false,
                effective_profile: NetworkAccessProfile::None,
                reason: "default_deny_network_none".to_string(),
                approved_destinations: Vec::new(),
            }
        } else {
            let Some(ref grant) = hw.network_grant else {
                return Err(ContainerError::PrivilegedDenied(format!(
                    "{} (network access requested in tool manifest without runtime NetworkAuthorizationGrant)",
                    tool.tool_id
                )));
            };
            if !grant.granted || grant.revoked || grant.tool_id != tool.tool_id {
                return Err(ContainerError::PrivilegedDenied(format!(
                    "{} (network authorization grant is disabled, revoked, or targets another tool)",
                    tool.tool_id
                )));
            }
            if let Some(ref exp_actor) = hw.network_actor {
                if grant.actor != *exp_actor {
                    return Err(ContainerError::PrivilegedDenied(format!(
                        "{} (network grant actor `{}` does not match `{exp_actor}`)",
                        tool.tool_id, grant.actor
                    )));
                }
            }
            if let Some(ref exp_proj) = hw.network_project_id {
                if grant.project_id != *exp_proj {
                    return Err(ContainerError::PrivilegedDenied(format!(
                        "{} (network grant project `{}` does not match `{exp_proj}`)",
                        tool.tool_id, grant.project_id
                    )));
                }
            }
            if let Some(ref exp) = grant.expires_at {
                if !exp.trim().is_empty()
                    && exp.as_str() <= jiff::Timestamp::now().to_string().as_str()
                {
                    return Err(ContainerError::PrivilegedDenied(format!(
                        "{} (network grant expired at `{exp}`)",
                        tool.tool_id
                    )));
                }
            }
            match grant.profile {
                NetworkAccessProfile::None => {
                    args.push("--network=none".to_string());
                    NetworkDecisionAudit {
                        requested: true,
                        allowed: false,
                        effective_profile: NetworkAccessProfile::None,
                        reason: "grant_profile_none".to_string(),
                        approved_destinations: Vec::new(),
                    }
                }
                NetworkAccessProfile::RestrictedEgress => {
                    args.push("--network=slirp4netns".to_string());
                    if !grant.allowed_destinations.is_empty() {
                        args.push("-e".to_string());
                        args.push(format!(
                            "CUPRUM_ALLOWED_EGRESS_DESTINATIONS={}",
                            grant.allowed_destinations.join(",")
                        ));
                    }
                    effective_privileges.push("network:restricted_egress".to_string());
                    NetworkDecisionAudit {
                        requested: true,
                        allowed: true,
                        effective_profile: NetworkAccessProfile::RestrictedEgress,
                        reason: "explicit_scoped_network_grant".to_string(),
                        approved_destinations: grant.allowed_destinations.clone(),
                    }
                }
            }
        };

        for grp in &hw.group_adds {
            let safe_grp = validate_group_add(grp)?;
            args.push(format!("--group-add={safe_grp}"));
            effective_privileges.push(format!("group:{safe_grp}"));
        }
        for cdi in &hw.cdi_devices {
            let safe_cdi = validate_cdi_device_id(cdi)?;
            args.push("--device".to_string());
            args.push(safe_cdi.clone());
            effective_privileges.push(format!("cdi:{safe_cdi}"));
        }
        for dev in &hw.device_nodes {
            let safe_dev = validate_host_device_node(dev)?;
            args.push("--device".to_string());
            args.push(safe_dev.clone());
            effective_privileges.push(format!("device:{safe_dev}"));
        }
        if hw.allow_dri && Path::new("/dev/dri/renderD128").exists() {
            args.push("--device".to_string());
            args.push("/dev/dri/renderD128".to_string());
        }
        if hw.allow_gpu_cuda {
            if environment_engine::hardware::is_valid_nvidia_cdi_spec(Path::new(
                "/etc/cdi/nvidia.yaml",
            )) || environment_engine::hardware::is_valid_nvidia_cdi_spec(Path::new(
                "/var/run/cdi/nvidia.yaml",
            )) {
                args.push("--device".to_string());
                args.push("nvidia.com/gpu=all".to_string());
            } else if Path::new("/dev/dxg").exists() && Path::new("/usr/lib/wsl/lib").exists() {
                args.push("--device".to_string());
                args.push("/dev/dxg".to_string());
                args.push("-v".to_string());
                args.push("/usr/lib/wsl/lib:/usr/lib/wsl/lib:ro".to_string());
                if Path::new("/usr/lib/wsl/drivers").exists() {
                    args.push("-v".to_string());
                    args.push("/usr/lib/wsl/drivers:/usr/lib/wsl/drivers:ro".to_string());
                }
                args.push("-e".to_string());
                args.push("LD_LIBRARY_PATH=/usr/lib/wsl/lib".to_string());
            } else if Path::new("/dev/nvidia0").exists() {
                args.push("--device".to_string());
                args.push("/dev/nvidia0".to_string());
                if Path::new("/dev/nvidiactl").exists() {
                    args.push("--device".to_string());
                    args.push("/dev/nvidiactl".to_string());
                }
                if Path::new("/dev/nvidia-uvm").exists() {
                    args.push("--device".to_string());
                    args.push("/dev/nvidia-uvm".to_string());
                }
            }
        }

        for env_var in &tool.container.environment_variables {
            let key = env_var.split('=').next().unwrap_or("").trim();
            if matches!(key, "LD_PRELOAD" | "LD_AUDIT" | "BASH_ENV" | "ENV") {
                return Err(ContainerError::RuntimeFailure(
                    "podman env validation".to_string(),
                    format!("Refusing unsafe container environment override `{key}`"),
                ));
            }
            args.push("-e".to_string());
            args.push(env_var.clone());
        }

        if tool.container.gui_required {
            args.push("-e".to_string());
            args.push("DISPLAY".to_string());
            if hw.allow_gui {
                if Path::new("/mnt/wslg/.X11-unix").exists() {
                    args.push("-v".to_string());
                    args.push("/mnt/wslg/.X11-unix:/tmp/.X11-unix:ro".to_string());
                } else if Path::new("/tmp/.X11-unix").exists() {
                    args.push("-v".to_string());
                    args.push("/tmp/.X11-unix:/tmp/.X11-unix:ro".to_string());
                }
            }
        }

        args.push(resolved_ref);
        args.extend(command.iter().cloned());

        Ok(ContainerInvocationPlan {
            binary: "podman".to_string(),
            args,
            category_image: image.clone(),
            isolated_volumes: vec![format!("{project_host_dir}:/workspace:Z")],
            rootless: !tool.container.privileged,
            network_decision: Some(network_decision),
            effective_privileges,
        })
    }

    pub fn execute_podman_plan(
        &self,
        plan: &ContainerInvocationPlan,
        working_dir: Option<&Path>,
        timeout: Duration,
    ) -> Result<ProcessExecutionResult, ContainerError> {
        execute_command_with_timeout(&plan.binary, &plan.args, working_dir, &[], timeout)
    }

    pub fn execute_podman_plan_with_pid<F: FnOnce(u32)>(
        &self,
        plan: &ContainerInvocationPlan,
        working_dir: Option<&Path>,
        timeout: Duration,
        on_spawn: F,
    ) -> Result<ProcessExecutionResult, ContainerError> {
        self.execute_podman_plan_streaming(plan, working_dir, timeout, on_spawn, |_, _| {})
    }

    pub fn execute_podman_plan_streaming<F, L>(
        &self,
        plan: &ContainerInvocationPlan,
        working_dir: Option<&Path>,
        timeout: Duration,
        on_spawn: F,
        on_line: L,
    ) -> Result<ProcessExecutionResult, ContainerError>
    where
        F: FnOnce(u32),
        L: Fn(&str, bool) + Send + Sync + 'static,
    {
        self.execute_podman_plan_with_cancel_hooks(
            plan,
            working_dir,
            timeout,
            on_spawn,
            on_line,
            || false,
        )
    }

    pub fn execute_podman_plan_with_cancel_hooks<F, L, C>(
        &self,
        plan: &ContainerInvocationPlan,
        working_dir: Option<&Path>,
        timeout: Duration,
        on_spawn: F,
        on_line: L,
        should_cancel: C,
    ) -> Result<ProcessExecutionResult, ContainerError>
    where
        F: FnOnce(u32),
        L: Fn(&str, bool) + Send + Sync + 'static,
        C: Fn() -> bool,
    {
        execute_command_with_timeout_streaming_and_cancel(
            &plan.binary,
            &plan.args,
            working_dir,
            &[],
            timeout,
            on_spawn,
            on_line,
            should_cancel,
        )
    }

    pub fn create_container(
        &self,
        name: &str,
        image: &str,
        project_host_dir: &str,
        limits: &ResourceLimits,
    ) -> Result<ProcessExecutionResult, ContainerError> {
        Self::validate_host_mount_dir(project_host_dir)?;
        let args = vec![
            "create".to_string(),
            "--name".to_string(),
            name.to_string(),
            format!("--memory={}m", limits.memory_mb),
            format!("--cpus={:.2}", limits.cpu_cores),
            "--pids-limit=512".to_string(),
            "--cap-drop=ALL".to_string(),
            "--security-opt=no-new-privileges".to_string(),
            "-v".to_string(),
            format!("{project_host_dir}:/workspace:Z"),
            image.to_string(),
        ];
        execute_command_with_timeout("podman", &args, None, &[], Duration::from_secs(30))
    }

    pub fn start_container(&self, name: &str) -> Result<ProcessExecutionResult, ContainerError> {
        execute_command_with_timeout(
            "podman",
            &["start".to_string(), name.to_string()],
            None,
            &[],
            Duration::from_secs(30),
        )
    }

    pub fn exec_in_container(
        &self,
        name: &str,
        command: &[String],
        timeout: Duration,
    ) -> Result<ProcessExecutionResult, ContainerError> {
        let mut args = vec!["exec".to_string(), name.to_string()];
        args.extend(command.iter().cloned());
        execute_command_with_timeout("podman", &args, None, &[], timeout)
    }

    pub fn inspect_container(&self, name: &str) -> Result<ProcessExecutionResult, ContainerError> {
        execute_command_with_timeout(
            "podman",
            &["inspect".to_string(), name.to_string()],
            None,
            &[],
            Duration::from_secs(15),
        )
    }

    pub fn collect_logs(&self, name: &str) -> Result<ProcessExecutionResult, ContainerError> {
        execute_command_with_timeout(
            "podman",
            &["logs".to_string(), name.to_string()],
            None,
            &[],
            Duration::from_secs(15),
        )
    }

    pub fn stop_container(&self, name: &str) -> Result<ProcessExecutionResult, ContainerError> {
        execute_command_with_timeout(
            "podman",
            &["stop".to_string(), name.to_string()],
            None,
            &[],
            Duration::from_secs(30),
        )
    }

    pub fn remove_container(
        &self,
        name: &str,
        succeeded: bool,
        policy: ContainerRetentionPolicy,
    ) -> Result<Option<ProcessExecutionResult>, ContainerError> {
        let should_remove = match policy {
            ContainerRetentionPolicy::RemoveAfterSuccess => succeeded,
            ContainerRetentionPolicy::KeepOnFailure => succeeded,
            ContainerRetentionPolicy::AlwaysKeep => false,
        };
        if !should_remove {
            return Err(ContainerError::RetentionBlocked(policy));
        }
        let res = execute_command_with_timeout(
            "podman",
            &["rm".to_string(), name.to_string()],
            None,
            &[],
            Duration::from_secs(20),
        )?;
        Ok(Some(res))
    }

    pub fn plan_buildah_build(
        &self,
        tool: &ToolRecord,
        containerfile_path: &str,
        context_dir: &str,
    ) -> Result<ContainerInvocationPlan, ContainerError> {
        if tool.proprietary_restrictions.is_proprietary
            && !tool.proprietary_restrictions.redistribution_allowed
        {
            return Err(ContainerError::ProprietaryRedistributionBlocked(
                tool.tool_id.clone(),
            ));
        }

        let image = &tool.container.category_image;
        let args = vec![
            "bud".to_string(),
            "--layers".to_string(),
            "--pull=ifnewer".to_string(),
            "-f".to_string(),
            containerfile_path.to_string(),
            "-t".to_string(),
            format!("localhost/{image}:latest"),
            context_dir.to_string(),
        ];

        Ok(ContainerInvocationPlan {
            binary: "buildah".to_string(),
            args,
            category_image: image.clone(),
            isolated_volumes: Vec::new(),
            rootless: true,
            network_decision: None,
            effective_privileges: Vec::new(),
        })
    }

    pub fn build_image_with_buildah(
        &self,
        category_image: &str,
        containerfile: &Path,
        context_dir: &Path,
        timeout: Duration,
    ) -> Result<(Vec<String>, ProcessExecutionResult), ContainerError> {
        self.build_image_with_buildah_args(category_image, containerfile, context_dir, &[], timeout)
    }

    pub fn build_image_with_buildah_args(
        &self,
        image_or_category: &str,
        containerfile: &Path,
        context_dir: &Path,
        build_args: &[(&str, &str)],
        timeout: Duration,
    ) -> Result<(Vec<String>, ProcessExecutionResult), ContainerError> {
        self.build_image_for_arch_with_args(
            image_or_category,
            containerfile,
            context_dir,
            build_args,
            None,
            timeout,
        )
    }

    pub fn build_image_for_arch_with_args(
        &self,
        image_or_category: &str,
        containerfile: &Path,
        context_dir: &Path,
        build_args: &[(&str, &str)],
        target_arch: Option<&CanonicalArch>,
        timeout: Duration,
    ) -> Result<(Vec<String>, ProcessExecutionResult), ContainerError> {
        let (warnings, res, _) = self.build_image_for_arch_staged(
            image_or_category,
            containerfile,
            context_dir,
            build_args,
            target_arch,
            timeout,
        )?;
        Ok((warnings, res))
    }

    pub fn build_image_for_arch_staged(
        &self,
        image_or_category: &str,
        containerfile: &Path,
        context_dir: &Path,
        build_args: &[(&str, &str)],
        target_arch: Option<&CanonicalArch>,
        timeout: Duration,
    ) -> Result<(Vec<String>, ProcessExecutionResult, Option<String>), ContainerError> {
        let spec = StagedBuildSpec {
            build_args,
            labels: &[],
            target_arch,
            timeout,
        };
        self.build_image_for_arch_staged_with_spec(
            image_or_category,
            containerfile,
            context_dir,
            &spec,
        )
    }

    pub fn build_image_for_arch_staged_with_spec(
        &self,
        image_or_category: &str,
        containerfile: &Path,
        context_dir: &Path,
        spec: &StagedBuildSpec<'_>,
    ) -> Result<(Vec<String>, ProcessExecutionResult, Option<String>), ContainerError> {
        let warnings = validate_containerfile(containerfile)?;
        let image_ref = if image_or_category.contains('/') || image_or_category.contains(':') {
            image_or_category.to_string()
        } else {
            format!("localhost/{image_or_category}:latest")
        };
        static IID_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let seq = IID_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let ns = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let iid_path = std::env::temp_dir().join(format!(
            "cuprum-buildah-iid-{}-{}-{}.txt",
            std::process::id(),
            ns,
            seq
        ));
        let mut args = vec![
            "bud".to_string(),
            "--layers".to_string(),
            "--pull=ifnewer".to_string(),
            "--network=host".to_string(),
            "--iidfile".to_string(),
            iid_path.display().to_string(),
        ];
        if let Some(arch) = spec.target_arch {
            let (Some(oci_arch), Some(oci_plat)) = (arch.debian_arch(), arch.oci_platform()) else {
                return Err(ContainerError::ArchitectureMismatch {
                    target: image_ref,
                    reason: format!(
                        "Unsupported build target architecture `{}`",
                        arch.canonical_id()
                    ),
                });
            };
            args.push("--platform".to_string());
            args.push(oci_plat.to_string());
            args.push("--build-arg".to_string());
            args.push(format!("TARGETARCH={oci_arch}"));
        }
        for (k, v) in spec.build_args {
            args.push("--build-arg".to_string());
            args.push(format!("{k}={v}"));
        }
        for (k, v) in spec.labels {
            args.push("--label".to_string());
            args.push(format!("{k}={v}"));
        }
        args.extend([
            "-f".to_string(),
            containerfile.display().to_string(),
            "-t".to_string(),
            image_ref,
            context_dir.display().to_string(),
        ]);
        let res =
            execute_command_with_timeout("buildah", &args, Some(context_dir), &[], spec.timeout);
        let built_iid = std::fs::read_to_string(&iid_path)
            .ok()
            .and_then(|s| normalize_sha256_id(&s));
        let _ = std::fs::remove_file(&iid_path);
        Ok((warnings, res?, built_iid))
    }

    pub fn snapshot_image_tag(source_ref: &str, backup_ref: &str) -> Result<bool, ContainerError> {
        let exists = execute_command_with_timeout(
            "podman",
            &[
                "image".to_string(),
                "exists".to_string(),
                source_ref.to_string(),
            ],
            None,
            &[],
            Duration::from_secs(10),
        )?;
        if exists.exit_code != 0 {
            return Ok(false);
        }
        let tagged = execute_command_with_timeout(
            "podman",
            &[
                "tag".to_string(),
                source_ref.to_string(),
                backup_ref.to_string(),
            ],
            None,
            &[],
            Duration::from_secs(10),
        )?;
        if tagged.exit_code != 0 {
            return Err(ContainerError::RuntimeFailure(
                format!("podman tag {source_ref} {backup_ref}"),
                tagged.stderr,
            ));
        }
        Ok(true)
    }

    /// Snapshots an existing image tag strictly by verifying BOTH immutable `image_id` AND backup tag creation.
    /// If `source_ref` exists locally, fails closed (`Err`) rather than silently continuing if backup fails.
    pub fn snapshot_image_immutable(
        &self,
        source_ref: &str,
        backup_ref: &str,
    ) -> Result<Option<String>, ContainerError> {
        let exists = execute_command_with_timeout(
            "podman",
            &[
                "image".to_string(),
                "exists".to_string(),
                source_ref.to_string(),
            ],
            None,
            &[],
            Duration::from_secs(10),
        )?;
        if exists.exit_code != 0 {
            return Ok(None);
        }
        let src_info = self.inspect_image_identity(source_ref)?;
        let src_id = src_info.image_id.clone().ok_or_else(|| {
            ContainerError::RuntimeFailure(
                format!("podman image inspect {source_ref}"),
                "Existing image lacks immutable image_id; aborting destructive update.".to_string(),
            )
        })?;
        Self::snapshot_image_tag(source_ref, backup_ref)?;
        let bk_info = self.inspect_image_identity(backup_ref)?;
        if bk_info.image_id.as_deref() != Some(src_id.as_str()) {
            Self::remove_image_tag(backup_ref);
            return Err(ContainerError::RuntimeFailure(
                format!("snapshot verification {backup_ref}"),
                format!(
                    "Snapshot immutable ID `{:?}` did not match source `{src_id}`.",
                    bk_info.image_id
                ),
            ));
        }
        Ok(Some(src_id))
    }

    pub fn promote_staged_image(staged_ref: &str, target_ref: &str) -> Result<(), ContainerError> {
        let tagged = execute_command_with_timeout(
            "podman",
            &[
                "tag".to_string(),
                staged_ref.to_string(),
                target_ref.to_string(),
            ],
            None,
            &[],
            Duration::from_secs(10),
        )?;
        if tagged.exit_code != 0 {
            return Err(ContainerError::RuntimeFailure(
                format!("podman tag {staged_ref} {target_ref}"),
                tagged.stderr,
            ));
        }
        Ok(())
    }

    pub fn restore_image_tag(backup_ref: &str, target_ref: &str) -> Result<(), ContainerError> {
        let tagged = execute_command_with_timeout(
            "podman",
            &[
                "tag".to_string(),
                backup_ref.to_string(),
                target_ref.to_string(),
            ],
            None,
            &[],
            Duration::from_secs(10),
        )?;
        if tagged.exit_code != 0 {
            // CRITICAL: preserve `backup_ref` intact if restoring onto `target_ref` failed!
            return Err(ContainerError::RuntimeFailure(
                format!("podman tag {backup_ref} {target_ref}"),
                tagged.stderr,
            ));
        }
        Self::remove_image_tag(backup_ref);
        Ok(())
    }

    /// Stage 0 guarded image recovery: strictly verifies backup snapshot OS/architecture before restoring tag.
    pub fn restore_image_tag_for_arch(
        backup_ref: &str,
        target_ref: &str,
        expected_arch: &CanonicalArch,
    ) -> Result<(), ContainerError> {
        let mgr = Self::new();
        let (os_opt, arch_opt) = mgr.inspect_image_platform(backup_ref)?;
        if let Err(err) = ArchitecturePreflightGate::check_image_platform(
            backup_ref,
            os_opt.as_deref(),
            arch_opt.as_deref(),
            expected_arch,
        ) {
            return Err(ContainerError::ArchitectureMismatch {
                target: backup_ref.to_string(),
                reason: err.to_string(),
            });
        }
        Self::restore_image_tag(backup_ref, target_ref)
    }

    pub fn remove_image_tag(tag_ref: &str) {
        let _ = execute_command_with_timeout(
            "podman",
            &["rmi".to_string(), "-f".to_string(), tag_ref.to_string()],
            None,
            &[],
            Duration::from_secs(15),
        );
    }

    /// Removes leftover `:staging-<pid>-*` image tags on `image_base` whose owner PID is dead.
    /// Live concurrent staging tags owned by active processes are preserved untouched.
    pub fn cleanup_dangling_staging_tags(image_base: &str) -> Vec<String> {
        let res = match execute_command_with_timeout(
            "podman",
            &[
                "images".to_string(),
                "--format".to_string(),
                "{{.Repository}}:{{.Tag}}".to_string(),
                image_base.to_string(),
            ],
            None,
            &[],
            Duration::from_secs(10),
        ) {
            Ok(r) if r.exit_code == 0 => r,
            _ => return Vec::new(),
        };

        let staging_prefix = format!("{image_base}:staging-");
        let mut removed = Vec::new();
        for line in res.stdout.lines() {
            let tag_ref = line.trim();
            if let Some(rest) = tag_ref.strip_prefix(&staging_prefix) {
                if let Some(pid_str) = rest.split('-').next() {
                    if let Ok(pid) = pid_str.parse::<u32>() {
                        if !Self::is_pid_alive(pid) {
                            Self::remove_image_tag(tag_ref);
                            removed.push(tag_ref.to_string());
                        }
                    }
                }
            }
        }
        removed
    }

    pub fn track_installed_tool(&mut self, category_image: &str, tool_id: &str) {
        self.active_category_images
            .insert(category_image.to_string());
        self.installed_tools_by_image
            .entry(category_image.to_string())
            .or_default()
            .insert(tool_id.to_string());
    }

    pub fn installed_tools_for(&self, category_image: &str) -> Vec<String> {
        let mut items: Vec<String> = self
            .installed_tools_by_image
            .get(category_image)
            .map(|s| s.iter().cloned().collect())
            .unwrap_or_default();
        items.sort();
        items
    }

    pub fn inspect_local_images(&self) -> Result<Vec<LocalImageInfo>, ContainerError> {
        let res = execute_command_with_timeout(
            "podman",
            &[
                "images".to_string(),
                "--digests".to_string(),
                "--format".to_string(),
                "json".to_string(),
            ],
            None,
            &[],
            Duration::from_secs(15),
        )?;
        if res.exit_code != 0 {
            return Err(ContainerError::RuntimeFailure(
                "podman images".to_string(),
                res.stderr,
            ));
        }
        let parsed: Vec<serde_json::Value> = serde_json::from_str(&res.stdout).map_err(|e| {
            ContainerError::RuntimeFailure("podman images json".to_string(), e.to_string())
        })?;
        let mut inspect_ids: Vec<String> = Vec::new();
        let mut seen_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
        for item in &parsed {
            if let Some(id) = item
                .get("Id")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                if seen_ids.insert(id.to_string()) {
                    inspect_ids.push(id.to_string());
                }
            }
        }
        struct InspectedMeta {
            os: Option<String>,
            arch: Option<String>,
            image_id: Option<String>,
            repo_digests: Vec<String>,
        }
        let mut meta_by_id: HashMap<String, InspectedMeta> = HashMap::new();
        if !inspect_ids.is_empty() {
            let mut insp_args = vec![
                "image".to_string(),
                "inspect".to_string(),
                "--format".to_string(),
                "{{.Id}}|{{.Os}}|{{.Architecture}}|{{json .RepoDigests}}".to_string(),
            ];
            insp_args.extend(inspect_ids.iter().cloned());
            if let Ok(insp) = execute_command_with_timeout(
                "podman",
                &insp_args,
                None,
                &[],
                Duration::from_secs(15),
            ) {
                if insp.exit_code == 0 {
                    for line in insp.stdout.lines() {
                        let parts: Vec<&str> = line.trim().splitn(4, '|').collect();
                        if parts.len() == 4 {
                            let raw_id = parts[0].trim().to_string();
                            let norm_id = normalize_sha256_id(&raw_id);
                            let os_v = (!parts[1].trim().is_empty())
                                .then(|| parts[1].trim().to_ascii_lowercase());
                            let arch_v = (!parts[2].trim().is_empty()).then(|| {
                                CanonicalArch::parse(parts[2].trim())
                                    .canonical_id()
                                    .to_string()
                            });
                            let repo_digests: Vec<String> =
                                serde_json::from_str(parts[3].trim()).unwrap_or_default();
                            meta_by_id.insert(
                                raw_id,
                                InspectedMeta {
                                    os: os_v,
                                    arch: arch_v,
                                    image_id: norm_id,
                                    repo_digests,
                                },
                            );
                        }
                    }
                }
            }
        }

        let mut out = Vec::new();
        for item in parsed {
            let img_id_raw = item
                .get("Id")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .unwrap_or("");
            let names: Vec<String> = item
                .get("Names")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let raw_digest = item
                .get("Digest")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty() && *s != "<none>")
                .map(ToString::to_string);
            let size_bytes = item.get("Size").and_then(|v| v.as_u64());
            let mut arch = item
                .get("Architecture")
                .and_then(|v| v.as_str())
                .map(|s| CanonicalArch::parse(s).canonical_id().to_string());
            let mut os = item
                .get("Os")
                .and_then(|v| v.as_str())
                .map(ToString::to_string);
            let mut image_id = normalize_sha256_id(img_id_raw);
            let mut repo_digests = Vec::new();
            if let Some(m) = meta_by_id.get(img_id_raw) {
                if os.is_none() {
                    os = m.os.clone();
                }
                if arch.is_none() {
                    arch = m.arch.clone();
                }
                if image_id.is_none() {
                    image_id = m.image_id.clone();
                }
                repo_digests = m.repo_digests.clone();
            }
            let manifest_digest = raw_digest.or_else(|| {
                repo_digests.iter().find_map(|rd| {
                    rd.split_once('@')
                        .map(|(_, d)| d.to_string())
                        .filter(|d| !d.is_empty())
                })
            });
            let canonical_digest = manifest_digest.clone().or_else(|| image_id.clone());
            for n in names {
                if n.contains("<none>") {
                    continue;
                }
                out.push(LocalImageInfo {
                    image_name: n,
                    digest: canonical_digest.clone(),
                    image_id: image_id.clone(),
                    manifest_digest: manifest_digest.clone(),
                    repo_digests: repo_digests.clone(),
                    size_bytes,
                    architecture: arch.clone(),
                    os: os.clone(),
                });
            }
        }
        Ok(out)
    }

    pub fn inspect_image_identity(
        &self,
        image_ref: &str,
    ) -> Result<LocalImageInfo, ContainerError> {
        let res = execute_command_with_timeout(
            "podman",
            &[
                "image".to_string(),
                "inspect".to_string(),
                "--format".to_string(),
                "{{.Id}}|{{.Os}}|{{.Architecture}}|{{.Size}}|{{.Digest}}|{{json .RepoDigests}}"
                    .to_string(),
                image_ref.to_string(),
            ],
            None,
            &[],
            Duration::from_secs(10),
        )?;
        if res.exit_code != 0 {
            return Err(ContainerError::RuntimeFailure(
                format!("podman image inspect {image_ref}"),
                res.stderr,
            ));
        }
        let line = res.stdout.lines().next().unwrap_or("").trim();
        let parts: Vec<&str> = line.splitn(6, '|').collect();
        if parts.len() != 6 {
            return Err(ContainerError::RuntimeFailure(
                format!("podman image inspect {image_ref}"),
                format!("Unexpected inspect output: {line}"),
            ));
        }
        let image_id = normalize_sha256_id(parts[0]);
        let os = (!parts[1].trim().is_empty()).then(|| parts[1].trim().to_ascii_lowercase());
        let arch = (!parts[2].trim().is_empty()).then(|| {
            CanonicalArch::parse(parts[2].trim())
                .canonical_id()
                .to_string()
        });
        let size_bytes = parts[3].trim().parse::<u64>().ok();
        let raw_dig = parts[4].trim();
        let repo_digests: Vec<String> = serde_json::from_str(parts[5].trim()).unwrap_or_default();
        let manifest_digest = (!raw_dig.is_empty() && raw_dig != "<none>")
            .then(|| raw_dig.to_string())
            .or_else(|| {
                repo_digests.iter().find_map(|rd| {
                    rd.split_once('@')
                        .map(|(_, d)| d.to_string())
                        .filter(|d| !d.is_empty())
                })
            });
        Ok(LocalImageInfo {
            image_name: image_ref.to_string(),
            digest: manifest_digest.clone().or_else(|| image_id.clone()),
            image_id,
            manifest_digest,
            repo_digests,
            size_bytes,
            architecture: arch,
            os,
        })
    }

    pub fn inspect_image_platform(
        &self,
        image_ref: &str,
    ) -> Result<(Option<String>, Option<String>), ContainerError> {
        let res = execute_command_with_timeout(
            "podman",
            &[
                "image".to_string(),
                "inspect".to_string(),
                "--format".to_string(),
                "{{.Os}}|{{.Architecture}}".to_string(),
                image_ref.to_string(),
            ],
            None,
            &[],
            Duration::from_secs(10),
        )?;
        if res.exit_code != 0 {
            return Err(ContainerError::RuntimeFailure(
                format!("podman image inspect {image_ref}"),
                res.stderr,
            ));
        }
        let line = res.stdout.lines().next().unwrap_or("").trim();
        if let Some((os, arch)) = line.split_once('|') {
            let os_val = (!os.trim().is_empty()).then(|| os.trim().to_ascii_lowercase());
            let arch_val = (!arch.trim().is_empty())
                .then(|| CanonicalArch::parse(arch.trim()).canonical_id().to_string());
            return Ok((os_val, arch_val));
        }
        Ok((None, None))
    }

    /// Selects the matching platform digest from a parsed OCI manifest / manifest-list JSON document.
    pub fn select_oci_manifest_platform(
        image_ref: &str,
        raw_manifest: &serde_json::Value,
        expected: &CanonicalArch,
    ) -> Result<(String, Option<String>), ContainerError> {
        if let Some(manifests) = raw_manifest.get("manifests").and_then(|v| v.as_array()) {
            for entry in manifests {
                let plat = entry.get("platform");
                let os = plat.and_then(|p| p.get("os")).and_then(|v| v.as_str());
                let arch = plat
                    .and_then(|p| p.get("architecture"))
                    .and_then(|v| v.as_str());
                let variant = plat.and_then(|p| p.get("variant")).and_then(|v| v.as_str());
                let combined_arch = match (arch, variant) {
                    (Some("arm"), Some(v)) => Some(format!("arm/{v}")),
                    (Some(a), _) => Some(a.to_string()),
                    _ => None,
                };
                if ArchitecturePreflightGate::check_image_platform(
                    image_ref,
                    os,
                    combined_arch.as_deref(),
                    expected,
                )
                .is_ok()
                {
                    let dig = entry
                        .get("digest")
                        .and_then(|v| v.as_str())
                        .map(ToString::to_string);
                    let os_str = os.unwrap_or("linux");
                    let plat_str = expected.oci_platform().unwrap_or(os_str).to_string();
                    return Ok((plat_str, dig));
                }
            }
            return Err(ContainerError::ArchitectureMismatch {
                target: image_ref.to_string(),
                reason: format!(
                    "Multi-arch manifest list for `{image_ref}` does not include platform `{}`",
                    expected.oci_platform().unwrap_or(expected.canonical_id())
                ),
            });
        }

        let os = raw_manifest
            .get("Os")
            .or_else(|| raw_manifest.get("os"))
            .and_then(|v| v.as_str());
        let arch = raw_manifest
            .get("Architecture")
            .or_else(|| raw_manifest.get("architecture"))
            .and_then(|v| v.as_str());
        ArchitecturePreflightGate::check_image_platform(image_ref, os, arch, expected).map_err(
            |e| ContainerError::ArchitectureMismatch {
                target: image_ref.to_string(),
                reason: e.to_string(),
            },
        )?;
        Ok((
            expected.oci_platform().unwrap_or("linux").to_string(),
            raw_manifest
                .get("Digest")
                .and_then(|v| v.as_str())
                .map(ToString::to_string),
        ))
    }

    pub fn skopeo_inspect_raw(&self, image_ref: &str) -> Result<serde_json::Value, ContainerError> {
        let res = execute_command_with_timeout(
            "skopeo",
            &[
                "inspect".to_string(),
                "--raw".to_string(),
                image_ref.to_string(),
            ],
            None,
            &[],
            Duration::from_secs(20),
        )?;
        if res.exit_code != 0 {
            return Err(ContainerError::RuntimeFailure(
                "skopeo inspect --raw".to_string(),
                res.stderr,
            ));
        }
        serde_json::from_str(&res.stdout).map_err(|e| {
            ContainerError::RuntimeFailure("skopeo inspect --raw json".to_string(), e.to_string())
        })
    }

    pub fn skopeo_inspect(&self, image_ref: &str) -> Result<serde_json::Value, ContainerError> {
        let res = execute_command_with_timeout(
            "skopeo",
            &["inspect".to_string(), image_ref.to_string()],
            None,
            &[],
            Duration::from_secs(20),
        )?;
        if res.exit_code != 0 {
            return Err(ContainerError::RuntimeFailure(
                "skopeo inspect".to_string(),
                res.stderr,
            ));
        }
        serde_json::from_str(&res.stdout).map_err(|e| {
            ContainerError::RuntimeFailure("skopeo inspect json".to_string(), e.to_string())
        })
    }

    pub fn probe_podman_version() -> Option<String> {
        let res = execute_command_with_timeout(
            "podman",
            &["--version".to_string()],
            None,
            &[],
            Duration::from_secs(5),
        )
        .ok()?;
        if res.exit_code == 0 {
            Some(res.stdout.trim().to_string())
        } else {
            None
        }
    }

    #[cfg(unix)]
    fn is_pid_alive_non_zombie(pid: u32) -> bool {
        if pid == 0 || pid > i32::MAX as u32 {
            return false;
        }
        let stat_path = format!("/proc/{pid}/stat");
        if Path::new("/proc").is_dir() {
            match std::fs::read_to_string(&stat_path) {
                Ok(content) => {
                    if let Some(rparen) = content.rfind(')') {
                        let rest = content[rparen + 1..].trim_start();
                        if let Some(state_ch) = rest.chars().next() {
                            return !matches!(state_ch, 'Z' | 'X');
                        }
                    }
                    return true;
                }
                Err(_) => return false,
            }
        }
        // SAFETY: `pid` is in `1..=i32::MAX` and signal `0` performs an existence check only.
        let rc = unsafe { libc::kill(pid as libc::pid_t, 0) };
        rc == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }

    /// Returns true if `pid` corresponds to a live non-zombie process on this host.
    pub fn is_pid_alive(pid: u32) -> bool {
        if pid == 0 {
            return false;
        }
        Self::is_pid_alive_non_zombie(pid)
    }

    fn is_process_group_alive(pid: u32) -> bool {
        if pid == 0 || pid > i32::MAX as u32 {
            return false;
        }
        // SAFETY: a validated positive PID is negated to query only its process group.
        let rc = unsafe { libc::kill(-(pid as libc::pid_t), 0) };
        rc == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }

    pub fn terminate_pid(pid: u32) -> Result<(), ContainerError> {
        Self::terminate_pid_with_grace(pid, Duration::from_millis(500))
    }

    /// Terminates a process group gracefully (`SIGTERM` on Unix) and escalates to `SIGKILL`
    /// if still alive after `grace`.
    pub fn terminate_pid_with_grace(pid: u32, grace: Duration) -> Result<(), ContainerError> {
        let signalled = send_unix_signal(pid, libc::SIGTERM);
        if !signalled && !Self::is_pid_alive_non_zombie(pid) {
            return Ok(());
        }
        let start = Instant::now();
        while start.elapsed() < grace {
            // The direct child may exit before grandchildren. Keep waiting while the
            // process group exists; checking only the leader would orphan descendants.
            if !Self::is_process_group_alive(pid) {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        if Self::is_process_group_alive(pid) {
            terminate_process_tree(pid);
        }
        Ok(())
    }

    /// Verifies a tool command inside a built rootless container with network disabled and capabilities dropped,
    /// returning the first non-empty stdout/stderr line as probed version/banner output.
    pub fn verify_tool_in_image_full(
        image_ref: &str,
        verify_cmd: &str,
    ) -> Result<String, ContainerError> {
        let res = execute_command_with_timeout(
            "podman",
            &[
                "run".to_string(),
                "--rm".to_string(),
                "--network=none".to_string(),
                "--cap-drop=ALL".to_string(),
                "--security-opt=no-new-privileges".to_string(),
                image_ref.to_string(),
                "sh".to_string(),
                "-c".to_string(),
                verify_cmd.to_string(),
            ],
            None,
            &[],
            Duration::from_secs(60),
        )?;
        if res.exit_code != 0 {
            return Err(ContainerError::RuntimeFailure(
                format!("podman run {image_ref}"),
                format!(
                    "In-container verification command `{verify_cmd}` failed (exit {}): {}",
                    res.exit_code, res.stderr
                ),
            ));
        }
        let filtered: Vec<&str> = res
            .stdout
            .lines()
            .chain(res.stderr.lines())
            .map(str::trim)
            .filter(|l| {
                !l.is_empty()
                    && !l.contains("cgroupv2 manager")
                    && !l.contains("using systemd, you may need")
                    && !l.contains("enable lingering with")
                    && !l.contains("Falling back to --cgroup-manager")
            })
            .collect();
        Ok(filtered.join("\n"))
    }

    pub fn verify_tool_in_image(
        image_ref: &str,
        verify_cmd: &str,
    ) -> Result<Option<String>, ContainerError> {
        let full = Self::verify_tool_in_image_full(image_ref, verify_cmd)?;
        Ok(full.lines().next().map(|l| l.chars().take(512).collect()))
    }

    pub fn enforce_hardware_access(
        tool: &ToolRecord,
        explicit_hardware_grant: bool,
    ) -> Result<(), ContainerError> {
        if !tool.container.hardware_access.is_empty() && !explicit_hardware_grant {
            return Err(ContainerError::PrivilegedDenied(format!(
                "{} (hardware access `{}` requires explicit user permission)",
                tool.tool_id,
                tool.container.hardware_access.join(", ")
            )));
        }
        Ok(())
    }

    pub fn resolve_containerfile_for_category(repo_root: &Path, category_image: &str) -> PathBuf {
        let folder = Self::folder_for_category(category_image);
        repo_root
            .join("environments")
            .join(folder)
            .join("Containerfile")
    }

    pub fn resolve_image_ref_for_tool(
        repo_root: &Path,
        category_image: &str,
        tool_id: &str,
    ) -> (String, PathBuf, bool) {
        let cat_base = category_image
            .trim_start_matches("localhost/")
            .split(':')
            .next()
            .unwrap_or("cuprum-tcad");
        let (cf, is_per_tool) = Self::resolve_containerfile_for_tool(repo_root, cat_base, tool_id);
        let image_ref = if is_per_tool {
            format!("localhost/cuprum-tool-{}:latest", tool_id.replace('_', "-"))
        } else {
            format!("localhost/{cat_base}:latest")
        };
        (image_ref, cf, is_per_tool)
    }

    pub fn resolve_containerfile_for_tool(
        repo_root: &Path,
        category_image: &str,
        tool_id: &str,
    ) -> (PathBuf, bool) {
        let env_root = repo_root.join("environments");
        let tool_alt = tool_id.replace('-', "_");
        if let Some(folder) = Self::folder_for_category_opt(category_image) {
            for candidate in [tool_id, tool_alt.as_str()] {
                let per_tool = env_root
                    .join(folder)
                    .join("tools")
                    .join(format!("{candidate}.Containerfile"));
                if per_tool.is_file() {
                    return (per_tool, true);
                }
            }
        }
        // Per-tool registry entries (`localhost/cuprum-tool-<id>`) do not carry a
        // category-level image name, so search every environment's `tools/` directory
        // before falling back to a category Containerfile.
        for dir in Self::all_environment_folders() {
            for candidate in [tool_id, tool_alt.as_str()] {
                let per_tool = env_root
                    .join(dir)
                    .join("tools")
                    .join(format!("{candidate}.Containerfile"));
                if per_tool.is_file() {
                    return (per_tool, true);
                }
            }
        }
        let folder = Self::folder_for_category(category_image);
        (env_root.join(folder).join("Containerfile"), false)
    }

    fn all_environment_folders() -> &'static [&'static str] {
        &[
            "tcad",
            "icdesign",
            "fpga",
            "pcb",
            "embedded",
            "programming_build",
            "instrumentation",
            "rf-dsp",
            "aiml",
            "infrastructure_devops",
            "documentation",
        ]
    }

    fn folder_for_category_opt(category_image: &str) -> Option<&'static str> {
        match category_image
            .trim_start_matches("localhost/")
            .split(':')
            .next()
            .unwrap_or("")
        {
            "cuprum-tcad" => Some("tcad"),
            "cuprum-icdesign" => Some("icdesign"),
            "cuprum-fpga" => Some("fpga"),
            "cuprum-pcb" => Some("pcb"),
            "cuprum-embedded" => Some("embedded"),
            "cuprum-toolchain" => Some("programming_build"),
            "cuprum-instrumentation" => Some("instrumentation"),
            "cuprum-rf-dsp" => Some("rf-dsp"),
            "cuprum-aiml" => Some("aiml"),
            "cuprum-infra" => Some("infrastructure_devops"),
            "cuprum-docs" | "cuprum-documentation" => Some("documentation"),
            _ => None,
        }
    }

    fn folder_for_category(category_image: &str) -> &'static str {
        Self::folder_for_category_opt(category_image).unwrap_or("documentation")
    }

    pub fn render_storage_conf(
        repo_root: &Path,
        install_root: &Path,
    ) -> Result<String, ContainerError> {
        let tmpl_path = repo_root
            .join("adapters")
            .join("podman")
            .join("storage.conf.template");
        let template = std::fs::read_to_string(&tmpl_path).unwrap_or_else(|_| {
            "[storage]\ndriver = \"overlay\"\ngraphroot = \"/var/lib/containers/storage\"\n"
                .to_string()
        });
        let root_str = install_root
            .display()
            .to_string()
            .trim_end_matches(&['/', '\\'][..])
            .to_string();
        // Raw drvfs (/mnt/<drive>/...) lacks Linux overlay xattr semantics; preserve native ext4 storage paths.
        if root_str.starts_with("/mnt/") {
            return Ok(template);
        }
        let podman_graphroot = format!("{root_str}/podman/storage");
        let podman_runroot = format!("{root_str}/podman/runroot");
        Ok(template
            .replace("/var/lib/containers/storage", &podman_graphroot)
            .replace("/run/containers/storage", &podman_runroot)
            .replace("/mnt/d/Electronics", &root_str))
    }

    pub fn format_buildah_args(
        category_image: &str,
        containerfile: &Path,
        context_dir: &Path,
    ) -> Vec<String> {
        vec![
            "buildah".to_string(),
            "bud".to_string(),
            "-f".to_string(),
            containerfile.display().to_string(),
            "-t".to_string(),
            format!("localhost/{category_image}:latest"),
            context_dir.display().to_string(),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use registry_engine::RegistryStore;

    fn load_store() -> RegistryStore {
        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("..")
            .join("..")
            .join("registry")
            .join("data")
            .join("electronics-tools.json");
        RegistryStore::from_json_file(&p, None).expect("load store")
    }

    #[test]
    fn executes_real_subprocess_captures_pid_and_enforces_timeout() {
        let (bin, ok_args, sleep_args) = (
            "sh",
            vec!["-c".to_string(), "echo cuprum_ok".to_string()],
            vec!["-c".to_string(), "sleep 3".to_string()],
        );

        let ok_res =
            execute_command_with_timeout(bin, &ok_args, None, &[], Duration::from_secs(5)).unwrap();
        assert_eq!(ok_res.exit_code, 0);
        assert!(ok_res.pid > 0);
        assert!(ok_res.stdout.contains("cuprum_ok"));

        let timeout_res =
            execute_command_with_timeout(bin, &sleep_args, None, &[], Duration::from_millis(200));
        assert!(matches!(timeout_res, Err(ContainerError::Timeout(_))));
    }

    #[test]
    fn validates_containerfile_and_blocks_proprietary_buildah() {
        let store = load_store();
        let mgr = ContainerManager::new();
        let devsim = store.get_tool("devsim").unwrap();
        let plan = mgr
            .plan_podman_run(
                devsim,
                "/mnt/d/Electronics/projects/mosfet",
                &ResourceLimits {
                    memory_mb: 4096,
                    cpu_cores: 4.0,
                },
                &["python3".to_string(), "sim.py".to_string()],
                false,
            )
            .expect("plan devsim run");
        assert!(plan.rootless);
        assert_eq!(plan.category_image, "cuprum-tcad");

        let saleae = store.get_tool("saleae_logic").unwrap();
        assert!(mgr
            .plan_buildah_build(saleae, "Containerfile", ".")
            .is_err());

        let tcad_cf = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("..")
            .join("..")
            .join("environments")
            .join("tcad")
            .join("Containerfile");
        let warnings = validate_containerfile(&tcad_cf).expect("valid Containerfile");
        assert!(
            warnings.is_empty(),
            "pinned tcad Containerfile should have zero warnings: {warnings:?}"
        );

        let unpinned_cf =
            std::env::temp_dir().join(format!("cuprum_unpinned_{}.cf", std::process::id()));
        std::fs::write(
            &unpinned_cf,
            "FROM docker.io/library/debian:trixie-slim\nRUN true\n",
        )
        .unwrap();
        let unpinned_warnings = validate_containerfile(&unpinned_cf).expect("valid unpinned cf");
        let _ = std::fs::remove_file(&unpinned_cf);
        assert!(!unpinned_warnings.is_empty());
    }

    #[test]
    fn streams_large_stdout_without_pipe_deadlock() {
        let (bin, args) = (
            "sh",
            vec![
                "-c".to_string(),
                "head -c 131072 /dev/zero | tr '\\0' 'A'".to_string(),
            ],
        );
        let mut seen_pid = 0;
        let res = execute_command_with_timeout_hook(
            bin,
            &args,
            None,
            &[],
            Duration::from_secs(10),
            |pid| seen_pid = pid,
        )
        .expect("large stdout should not deadlock");
        assert_eq!(res.exit_code, 0);
        assert!(seen_pid > 0);
        assert!(res.stdout.len() >= 131072);
    }

    #[test]
    fn rejects_colon_in_mount_dir_and_renders_storage_conf() {
        let store = load_store();
        let mgr = ContainerManager::new();
        let devsim = store.get_tool("devsim").unwrap();
        let err = mgr.plan_podman_run(
            devsim,
            "/tmp/bad:mount",
            &ResourceLimits {
                memory_mb: 1024,
                cpu_cores: 1.0,
            },
            &["true".to_string()],
            false,
        );
        assert!(err.is_err());

        let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("..")
            .join("..");
        let rendered =
            ContainerManager::render_storage_conf(&repo_root, Path::new("/opt/electronics"))
                .expect("render storage.conf");
        assert!(rendered.contains("/opt/electronics/podman/storage"));
        assert!(!rendered.contains("/var/lib/containers/storage"));

        let drvfs_rendered =
            ContainerManager::render_storage_conf(&repo_root, Path::new("/mnt/d/Electronics"))
                .expect("render drvfs storage.conf");
        assert!(drvfs_rendered.contains("/var/lib/containers/storage"));
        assert!(!drvfs_rendered.contains("/mnt/d/Electronics/podman/storage"));
    }

    #[test]
    fn streams_lines_incrementally_while_process_runs() {
        let (bin, args) = (
            "sh",
            vec![
                "-c".to_string(),
                "printf 'line-1\\n'; sleep 0.12; printf 'line-2\\n'".to_string(),
            ],
        );
        let (tx, rx) = std::sync::mpsc::channel::<(Instant, String)>();
        let res = execute_command_with_timeout_streaming(
            bin,
            &args,
            None,
            &[],
            Duration::from_secs(10),
            |_| {},
            move |line, _is_err| {
                let _ = tx.send((Instant::now(), line.to_string()));
            },
        )
        .expect("streaming command");
        assert_eq!(res.exit_code, 0);
        let events: Vec<(Instant, String)> = rx.try_iter().collect();
        let line1 = events
            .iter()
            .find(|(_, s)| s == "line-1")
            .expect("saw line-1");
        let line2 = events
            .iter()
            .find(|(_, s)| s == "line-2")
            .expect("saw line-2");
        assert!(
            line2.0.duration_since(line1.0) >= Duration::from_millis(60),
            "expected incremental delivery gap between line-1 and line-2"
        );
    }

    #[cfg(unix)]
    #[test]
    fn terminate_pid_escalates_from_sigterm_to_sigkill_on_trapped_process() {
        use std::os::unix::process::CommandExt;
        let mut child = Command::new("sh")
            .args(["-c", "trap '' TERM; sleep 10"])
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn trapped sleep");
        let pid = child.id();
        std::thread::sleep(Duration::from_millis(50));
        ContainerManager::terminate_pid_with_grace(pid, Duration::from_millis(100))
            .expect("escalate termination");
        let status = child.wait().expect("wait terminated child");
        assert!(!status.success());
    }

    #[test]
    fn select_oci_manifest_platform_and_rejects_march_native() {
        let multi = serde_json::json!({
            "schemaVersion": 2,
            "mediaType": "application/vnd.oci.image.index.v1+json",
            "manifests": [
                {
                    "digest": "sha256:amd64digest",
                    "platform": { "os": "linux", "architecture": "amd64" }
                },
                {
                    "digest": "sha256:arm64digest",
                    "platform": { "os": "linux", "architecture": "arm64" }
                },
                {
                    "digest": "sha256:armhfdigest",
                    "platform": { "os": "linux", "architecture": "arm", "variant": "v7" }
                }
            ]
        });
        assert_eq!(
            ContainerManager::select_oci_manifest_platform(
                "ghcr.io/cuprum/test:latest",
                &multi,
                &environment_engine::CanonicalArch::Arm64
            )
            .unwrap(),
            (
                "linux/arm64".to_string(),
                Some("sha256:arm64digest".to_string())
            )
        );
        assert_eq!(
            ContainerManager::select_oci_manifest_platform(
                "ghcr.io/cuprum/test:latest",
                &multi,
                &environment_engine::CanonicalArch::Armhf
            )
            .unwrap(),
            (
                "linux/arm/v7".to_string(),
                Some("sha256:armhfdigest".to_string())
            )
        );
        assert!(ContainerManager::select_oci_manifest_platform(
            "ghcr.io/cuprum/test:latest",
            &multi,
            &environment_engine::CanonicalArch::X86
        )
        .is_err());

        let tmp = std::env::temp_dir().join(format!(
            "cuprum-nonportable-{}.Containerfile",
            std::process::id()
        ));
        std::fs::write(
            &tmp,
            "FROM debian:13-slim\nRUN gcc -O2 -march=native app.c\n",
        )
        .unwrap();
        assert!(matches!(
            validate_portable_containerfile(&tmp, false),
            Err(ContainerError::InvalidContainerfile(_, _))
        ));
        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn acquires_lock_reclaims_dead_pid_and_rejects_live_contention() {
        let dir = std::env::temp_dir().join(format!("cuprum-lock-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // 1. Dead PID stale lock is reclaimed immediately without waiting 30m
        let stale_path = dir.join("tool-dead-pid.lock");
        std::fs::write(&stale_path, "pid=999999\nnonce=1\n").unwrap();
        let started = Instant::now();
        let guard = acquire_image_op_lock_in(&dir, "tool-dead-pid", Duration::from_millis(500))
            .expect("dead PID lock should be reclaimed immediately");
        assert!(
            started.elapsed() < Duration::from_millis(400),
            "dead PID lock reclaim took unexpectedly long: {:?}",
            started.elapsed()
        );
        drop(guard);
        assert!(
            !stale_path.exists(),
            "lock file should be removed when guard drops"
        );

        // 2. Live child PID holding lock causes deterministic timeout rejection
        let mut child = Command::new("sleep")
            .arg("5")
            .spawn()
            .expect("spawn live sleep helper");

        let live_path = dir.join("tool-live-pid.lock");
        std::fs::write(&live_path, format!("pid={}\nnonce=99\n", child.id())).unwrap();
        let contended = acquire_image_op_lock_in(&dir, "tool-live-pid", Duration::from_millis(120));
        let _ = child.kill();
        let _ = child.wait();
        assert!(
            matches!(contended, Err(ContainerError::RuntimeFailure(_, _))),
            "live PID lock must fail with timeout contention, got: {contended:?}"
        );

        // Once child exited cleanly, its PID is dead and stale lock is reclaimed immediately
        let reclaimed = acquire_image_op_lock_in(&dir, "tool-live-pid", Duration::from_millis(300))
            .expect("exited child lock should now reclaim immediately");
        drop(reclaimed);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolves_icdesign_category_containerfile_and_image_reference() {
        let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("..")
            .join("..");
        let expected = repo_root
            .join("environments")
            .join("icdesign")
            .join("Containerfile");
        let (containerfile, is_per_tool) = ContainerManager::resolve_containerfile_for_tool(
            &repo_root,
            "cuprum-icdesign",
            "iverilog",
        );
        assert_eq!(containerfile, expected);
        assert!(!is_per_tool);

        let (image_ref, resolved, is_per_tool) = ContainerManager::resolve_image_ref_for_tool(
            &repo_root,
            "cuprum-icdesign",
            "verilator",
        );
        assert_eq!(image_ref, "localhost/cuprum-icdesign:latest");
        assert_eq!(resolved, expected);
        assert!(!is_per_tool);
    }

    #[test]
    fn resolves_per_tool_containerfile_even_when_image_is_cuprum_tool_prefix() {
        let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("..")
            .join("..");
        for (cat_img, tool_id, expected_dir) in [
            ("localhost/cuprum-tool-freertos", "freertos", "embedded"),
            (
                "localhost/cuprum-tool-rust-cargo",
                "rust_cargo",
                "programming_build",
            ),
            ("localhost/cuprum-tool-symbiyosys", "symbiyosys", "fpga"),
        ] {
            let expected = repo_root
                .join("environments")
                .join(expected_dir)
                .join("tools")
                .join(format!("{tool_id}.Containerfile"));
            let (cf, is_per_tool) =
                ContainerManager::resolve_containerfile_for_tool(&repo_root, cat_img, tool_id);
            assert_eq!(cf, expected);
            assert!(is_per_tool);
        }
    }
}

#[cfg(test)]
mod p1_2_process_regression_tests {
    #[cfg(unix)]
    use super::*;
    #[cfg(unix)]
    use std::sync::{Arc, Mutex};

    #[cfg(unix)]
    #[test]
    fn drains_large_stdout_and_stderr_without_pipe_deadlock() {
        let args = vec![
            "-c".to_string(),
            "head -c 262144 /dev/zero | tr '\\000' O; head -c 262144 /dev/zero | tr '\\000' E >&2"
                .to_string(),
        ];
        let result = execute_command_with_timeout("sh", &args, None, &[], Duration::from_secs(10))
            .expect("large-output process must complete");
        assert_eq!(result.exit_code, 0);
        assert_eq!(result.stdout.len(), MAX_PIPE_CAPTURE_BYTES.min(262144));
        assert_eq!(result.stderr.len(), MAX_PIPE_CAPTURE_BYTES.min(262144));
    }

    #[cfg(unix)]
    #[test]
    fn caps_unterminated_stream_line_without_stopping_pipe_drain() {
        let seen = Arc::new(Mutex::new(Vec::<String>::new()));
        let seen_cb = Arc::clone(&seen);
        let args = vec![
            "-c".to_string(),
            "head -c 1048576 /dev/zero | tr '\\000' X; printf '\\nfinished\\n'".to_string(),
        ];
        let result = execute_command_with_timeout_streaming(
            "sh",
            &args,
            None,
            &[],
            Duration::from_secs(10),
            |_| {},
            move |line, _| {
                seen_cb.lock().unwrap().push(line.to_string());
            },
        )
        .expect("long line must be drained");
        assert_eq!(result.exit_code, 0);
        let lines = seen.lock().unwrap();
        assert!(lines.iter().any(|line| line.ends_with("...[truncated]")));
        assert!(lines.iter().any(|line| line == "finished"));
        assert!(lines
            .iter()
            .all(|line| line.len() <= MAX_STREAM_LINE_BYTES + 32));
    }

    #[cfg(unix)]
    #[test]
    fn terminate_pid_kills_the_entire_process_group() {
        let args = vec![
            "-c".to_string(),
            "sleep 30 & child=$!; echo $child; wait".to_string(),
        ];
        let pid_slot = Arc::new(Mutex::new(0u32));
        let pid_cb = Arc::clone(&pid_slot);
        let child_slot = Arc::new(Mutex::new(0u32));
        let child_cb = Arc::clone(&child_slot);
        let args_clone = args.clone();
        let worker = std::thread::spawn(move || {
            execute_command_with_timeout_streaming(
                "sh",
                &args_clone,
                None,
                &[],
                Duration::from_secs(20),
                move |pid| {
                    *pid_cb.lock().unwrap() = pid;
                },
                move |line, _| {
                    if let Ok(child) = line.trim().parse::<u32>() {
                        *child_cb.lock().unwrap() = child;
                    }
                },
            )
        });
        let deadline = Instant::now() + Duration::from_secs(3);
        while *child_slot.lock().unwrap() == 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let leader = *pid_slot.lock().unwrap();
        let child = *child_slot.lock().unwrap();
        assert!(
            leader > 0 && child > 0,
            "leader and child PIDs must be captured"
        );
        ContainerManager::terminate_pid_with_grace(leader, Duration::from_millis(100))
            .expect("terminate process group");
        let _ = worker.join().expect("process runner thread");
        assert!(
            !ContainerManager::is_pid_alive(child),
            "descendant must be terminated"
        );
    }

    #[cfg(unix)]
    #[test]
    fn runner_does_not_hang_when_leader_exits_with_pipe_inheriting_child() {
        let child_slot = Arc::new(Mutex::new(0u32));
        let child_cb = Arc::clone(&child_slot);
        let args = vec![
            "-c".to_string(),
            "sleep 30 & child=$!; echo $child; exit 0".to_string(),
        ];
        let started = Instant::now();
        let result = execute_command_with_timeout_streaming(
            "sh",
            &args,
            None,
            &[],
            Duration::from_secs(3),
            |_| {},
            move |line, _| {
                if let Ok(child) = line.trim().parse::<u32>() {
                    *child_cb.lock().unwrap() = child;
                }
            },
        )
        .expect("leader exit must not block joining inherited pipes");
        assert_eq!(result.exit_code, 0);
        assert!(started.elapsed() < Duration::from_secs(3));
        let child = *child_slot.lock().unwrap();
        assert!(child > 0, "descendant PID must be captured");
        assert!(
            !ContainerManager::is_pid_alive(child),
            "orphan descendant must be killed"
        );
    }

    #[cfg(unix)]
    #[test]
    fn timeout_kills_process_group_and_descendants_and_returns_timeout() {
        let child_slot = Arc::new(Mutex::new(0u32));
        let child_cb = Arc::clone(&child_slot);
        let args = vec!["-c".to_string(), "sleep 30 & echo $!; wait".to_string()];
        let err = execute_command_with_timeout_streaming_and_cancel(
            "sh",
            &args,
            None,
            &[],
            Duration::from_millis(250),
            |_| {},
            move |line, _| {
                if let Ok(pid) = line.trim().parse::<u32>() {
                    *child_cb.lock().unwrap() = pid;
                }
            },
            || false,
        )
        .expect_err("sleeping process must time out");
        assert!(matches!(err, ContainerError::Timeout(_)));
        let child = *child_slot.lock().unwrap();
        assert!(child > 0, "grandchild PID must be captured");
        assert!(
            !ContainerManager::is_pid_alive(child),
            "timed-out process-group descendant must be killed"
        );
    }

    #[cfg(unix)]
    #[test]
    fn cancellation_aborts_before_and_during_wait_killing_descendants() {
        let pre_cancelled = execute_command_with_timeout_streaming_and_cancel(
            "sh",
            &["-c".to_string(), "echo should-not-run".to_string()],
            None,
            &[],
            Duration::from_secs(5),
            |_| panic!("pre-cancelled command must not spawn"),
            |_, _| {},
            || true,
        );
        assert!(matches!(pre_cancelled, Err(ContainerError::Cancelled)));

        let cancelled = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let cancelled_clone = Arc::clone(&cancelled);
        let spawned_pid = Arc::new(Mutex::new(0u32));
        let spawned_cb = Arc::clone(&spawned_pid);
        let args = vec!["-c".to_string(), "sleep 30 & echo $!; wait".to_string()];
        let res = execute_command_with_timeout_streaming_and_cancel(
            "sh",
            &args,
            None,
            &[],
            Duration::from_secs(10),
            move |pid| {
                *spawned_cb.lock().unwrap() = pid;
            },
            move |line, _| {
                if line.trim().parse::<u32>().is_ok() {
                    cancelled_clone.store(true, std::sync::atomic::Ordering::SeqCst);
                }
            },
            move || cancelled.load(std::sync::atomic::Ordering::SeqCst),
        );
        assert!(matches!(res, Err(ContainerError::Cancelled)));
        let leader = *spawned_pid.lock().unwrap();
        assert!(leader > 0);
        assert!(!ContainerManager::is_pid_alive(leader));
    }

    #[test]
    fn p1_5_plan_podman_run_blocks_proprietary_tool_and_splits_port_tags() {
        use super::{ContainerError, ContainerManager, ResourceLimits};
        use std::path::PathBuf;

        assert_eq!(
            ContainerManager::split_image_name_tag("localhost:5000/cuprum-fpga:0.50"),
            ("localhost:5000/cuprum-fpga", "0.50")
        );
        assert_eq!(
            ContainerManager::split_image_name_tag("localhost:5000/cuprum-fpga"),
            ("localhost:5000/cuprum-fpga", "latest")
        );
        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("..")
            .join("..")
            .join("registry")
            .join("data")
            .join("electronics-tools.json");
        let store = registry_engine::RegistryStore::from_json_file(&p, None).unwrap();
        let saleae = store.get_tool("saleae_logic").unwrap();
        let mgr = ContainerManager::new();
        let err = mgr
            .plan_podman_run_with_image(
                saleae,
                "localhost/cuprum-instrumentation:latest",
                ".",
                &ResourceLimits {
                    memory_mb: 1024,
                    cpu_cores: 1.0,
                },
                &["logic2".to_string()],
                false,
            )
            .expect_err("proprietary tool must be rejected at Podman runtime planning");
        assert!(matches!(
            err,
            ContainerError::ProprietaryRedistributionBlocked(_)
        ));
    }

    #[test]
    fn p1_2_hardware_passthrough_requires_grant_and_validates_device_allowlist() {
        use super::{
            validate_device_node_path, validate_group_add, ContainerError, ContainerManager,
            HardwarePassthroughSpec, ResourceLimits,
        };
        use std::path::PathBuf;

        for bad_dev in [
            "/dev",
            "/dev/mem",
            "/dev/sda",
            "/dev/dri/../mem",
            "/dev/ttyUSB0:rwm",
            "/etc/passwd",
        ] {
            assert!(
                validate_device_node_path(bad_dev).is_err(),
                "must reject {bad_dev}"
            );
        }
        assert!(validate_device_node_path("/dev/dri/renderD128").is_ok());
        assert!(validate_device_node_path("/dev/ttyUSB0").is_ok());
        assert!(validate_group_add("root").is_err());
        assert!(validate_group_add("dialout").is_ok());

        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("..")
            .join("..")
            .join("registry")
            .join("data")
            .join("electronics-tools.json");
        let store = registry_engine::RegistryStore::from_json_file(&p, None).unwrap();
        let iverilog = store.get_tool("iverilog").unwrap();
        let mgr = ContainerManager::new();
        let limits = ResourceLimits {
            memory_mb: 1024,
            cpu_cores: 1.0,
        };

        // Unapproved hardware device fails closed
        let denied = mgr.plan_podman_run_with_hardware(
            iverilog,
            "localhost/cuprum-icdesign:latest",
            ".",
            &limits,
            &["iverilog".into()],
            &HardwarePassthroughSpec {
                explicit_grant: false,
                device_nodes: vec!["/dev/dri/renderD128".into()],
                ..Default::default()
            },
        );
        assert!(matches!(denied, Err(ContainerError::PrivilegedDenied(_))));

        // Approved scoped passthrough keeps rootless cap-drop and network isolation
        let ok = mgr
            .plan_podman_run_with_hardware(
                iverilog,
                "localhost/cuprum-icdesign:latest",
                ".",
                &limits,
                &["iverilog".into()],
                &HardwarePassthroughSpec {
                    explicit_grant: true,
                    device_nodes: vec!["/dev/ttyUSB0".into()],
                    group_adds: vec!["dialout".into()],
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(ok.rootless);
        assert!(ok.args.contains(&"--cap-drop=ALL".to_string()));
        assert!(ok.args.contains(&"--network=none".to_string()));
        assert!(ok.args.contains(&"--group-add=dialout".to_string()));
        assert!(ok.args.contains(&"/dev/ttyUSB0".to_string()));
    }

    #[test]
    fn p0_3_sanitizes_host_env_and_blocks_sensitive_mounts() {
        let mgr = ContainerManager::new();
        for unsafe_dir in [
            "/", "/etc", "/etc/ssh", "/proc", "/sys", "/var/run", "a:b", "-flag",
        ] {
            assert!(
                ContainerManager::validate_host_mount_dir(unsafe_dir).is_err(),
                "must reject `{unsafe_dir}`"
            );
        }
        let temp_proj = std::env::temp_dir().join(format!("cuprum-mount-{}", std::process::id()));
        std::fs::create_dir_all(&temp_proj).unwrap();
        assert!(ContainerManager::validate_host_mount_dir(temp_proj.to_str().unwrap()).is_ok());
        let _ = std::fs::remove_dir_all(&temp_proj);

        let prev = std::env::var_os("GITHUB_TOKEN");
        std::env::set_var("GITHUB_TOKEN", "ghp_secret_must_never_leak");
        let res = execute_command_with_timeout(
            "sh",
            &[
                "-c".to_string(),
                "printf '%s' \"${GITHUB_TOKEN:-CLEAN}\"".to_string(),
            ],
            None,
            &[],
            Duration::from_secs(5),
        )
        .unwrap();
        match prev {
            Some(v) => std::env::set_var("GITHUB_TOKEN", v),
            None => std::env::remove_var("GITHUB_TOKEN"),
        }
        assert_eq!(res.stdout.trim(), "CLEAN");
        let _ = mgr;
    }

    #[test]
    fn schema_labels_parse_and_detect_containerfile_drift() {
        let cf = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("..")
            .join("..")
            .join("environments")
            .join("pcb")
            .join("tools")
            .join("kikit.Containerfile");
        let labels = parse_containerfile_schema_labels(&cf);
        let schema_sha = labels.schema_sha256.clone().expect("schema_sha256 label");
        let pod_sha = labels
            .pod_spec_sha256
            .clone()
            .expect("pod_spec_sha256 label");
        assert_eq!(labels.pod_buildable, Some(true));
        assert!(
            verify_containerfile_matches_schema(&cf, Some(&schema_sha), Some(&pod_sha), true,)
                .is_ok()
        );
        let drifted =
            verify_containerfile_matches_schema(&cf, Some(&"0".repeat(64)), Some(&pod_sha), true);
        assert!(drifted.is_err());
    }

    #[test]
    fn p0_3_aud_003_004_005_network_grant_strict_device_grammar_and_privilege_separation() {
        use super::{
            validate_cdi_device_id, validate_device_node_path, validate_host_device_node,
            ContainerError, ContainerManager, HardwarePassthroughSpec, NetworkAccessProfile,
            NetworkAuthorizationGrant, PrivilegedExecutionApproval, ResourceLimits,
        };
        use std::path::PathBuf;

        // AUD-004: strict numeric grammar + CDI separation + symlink/regular-file rejection
        for bad in [
            "/dev/nvidiafoo",
            "/dev/nvidia0foo",
            "/dev/dri/renderDfoo",
            "/dev/dri/foo0",
            "/dev/ttyUSBfoo",
            "/dev/ttyACM-1",
            "/dev/bus/usb/1/2",
            "/dev/bus/usb/001/002/extra",
            "nvidia.com/gpu=all", // separated to validate_cdi_device_id
        ] {
            assert!(
                validate_device_node_path(bad).is_err(),
                "must reject `{bad}` as filesystem device path"
            );
        }
        for ok in [
            "/dev/nvidia0",
            "/dev/nvidia-uvm",
            "/dev/dri/renderD128",
            "/dev/dri/card0",
            "/dev/ttyUSB0",
            "/dev/ttyACM1",
            "/dev/video0",
            "/dev/bus/usb/001/002",
        ] {
            assert!(validate_device_node_path(ok).is_ok(), "must accept `{ok}`");
        }
        assert!(validate_cdi_device_id("nvidia.com/gpu=all").is_ok());
        assert!(validate_cdi_device_id("nvidia.com/gpu=../bad").is_err());
        assert!(validate_cdi_device_id("/dev/nvidia0").is_err());
        assert!(validate_host_device_node("/dev/null").is_err());

        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../..")
            .join("registry/data/electronics-tools.json");
        let store = registry_engine::RegistryStore::from_json_file(&p, None).unwrap();
        let base_tool = store.get_tool("iverilog").unwrap();
        let mgr = ContainerManager::new();
        let limits = ResourceLimits {
            memory_mb: 512,
            cpu_cores: 1.0,
        };

        // P0.3 / AUD-003: Legacy CUPRUM_ALLOW_NETWORK=1 env bypass rejected
        let mut legacy_tool = base_tool.clone();
        legacy_tool
            .container
            .environment_variables
            .push("CUPRUM_ALLOW_NETWORK=1".into());
        assert!(matches!(
            mgr.plan_podman_run_with_hardware(
                &legacy_tool,
                "localhost/cuprum-icdesign:latest",
                ".",
                &limits,
                &["iverilog".into()],
                &HardwarePassthroughSpec::default(),
            ),
            Err(ContainerError::RuntimeFailure(_, _))
        ));

        // Typed network_requested without grant fails closed
        let mut net_tool = base_tool.clone();
        net_tool.container.network_requested = true;
        assert!(matches!(
            mgr.plan_podman_run_with_hardware(
                &net_tool,
                "localhost/cuprum-icdesign:latest",
                ".",
                &limits,
                &["iverilog".into()],
                &HardwarePassthroughSpec::default(),
            ),
            Err(ContainerError::PrivilegedDenied(_))
        ));

        // Valid scoped NetworkAuthorizationGrant succeeds; wrong project fails
        let grant = NetworkAuthorizationGrant {
            granted: true,
            actor: "uid:1000".into(),
            project_id: "proj_1".into(),
            tool_id: "iverilog".into(),
            tool_digest: None,
            profile: NetworkAccessProfile::RestrictedEgress,
            allowed_destinations: vec!["api.github.com".into()],
            expires_at: Some("2099-01-01T00:00:00Z".into()),
            revoked: false,
        };
        let net_ok = mgr
            .plan_podman_run_with_hardware(
                &net_tool,
                "localhost/cuprum-icdesign:latest",
                ".",
                &limits,
                &["iverilog".into()],
                &HardwarePassthroughSpec {
                    network_grant: Some(grant.clone()),
                    network_actor: Some("uid:1000".into()),
                    network_project_id: Some("proj_1".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(net_ok.network_decision.unwrap().allowed);
        assert!(net_ok.args.contains(&"--network=slirp4netns".to_string()));

        let mut wrong_proj = grant;
        wrong_proj.project_id = "proj_other".into();
        assert!(mgr
            .plan_podman_run_with_hardware(
                &net_tool,
                "localhost/cuprum-icdesign:latest",
                ".",
                &limits,
                &["iverilog".into()],
                &HardwarePassthroughSpec {
                    network_grant: Some(wrong_proj),
                    network_project_id: Some("proj_1".into()),
                    ..Default::default()
                },
            )
            .is_err());

        // AUD-005: explicit_grant ALONE does NOT unlock --privileged; requires PrivilegedExecutionApproval and respects global_deny_privileged
        let mut priv_tool = base_tool.clone();
        priv_tool.container.privileged = true;
        assert!(matches!(
            mgr.plan_podman_run_with_hardware(
                &priv_tool,
                "localhost/cuprum-icdesign:latest",
                ".",
                &limits,
                &["iverilog".into()],
                &HardwarePassthroughSpec {
                    explicit_grant: true,
                    ..Default::default()
                },
            ),
            Err(ContainerError::PrivilegedDenied(_))
        ));
        let priv_ok = mgr
            .plan_podman_run_with_hardware(
                &priv_tool,
                "localhost/cuprum-icdesign:latest",
                ".",
                &limits,
                &["iverilog".into()],
                &HardwarePassthroughSpec {
                    privileged_approval: Some(PrivilegedExecutionApproval {
                        approved: true,
                        reason: "explicit audit test".into(),
                        approved_by: "admin".into(),
                    }),
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(priv_ok.args.contains(&"--privileged".to_string()));
        assert!(mgr
            .plan_podman_run_with_hardware(
                &priv_tool,
                "localhost/cuprum-icdesign:latest",
                ".",
                &limits,
                &["iverilog".into()],
                &HardwarePassthroughSpec {
                    global_deny_privileged: true,
                    privileged_approval: Some(PrivilegedExecutionApproval {
                        approved: true,
                        reason: "overridden".into(),
                        approved_by: "admin".into(),
                    }),
                    ..Default::default()
                },
            )
            .is_err());
    }
}

fn is_sensitive_host_env_key(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "GITHUB_TOKEN"
            | "GH_TOKEN"
            | "LD_PRELOAD"
            | "LD_AUDIT"
            | "BASH_ENV"
            | "ENV"
            | "NPM_TOKEN"
            | "HF_TOKEN"
            | "HUGGING_FACE_HUB_TOKEN"
    ) || upper.starts_with("CUPRUM_SIGNING_")
        || upper.starts_with("CUPRUM_GOOGLE_")
        || upper.starts_with("GOOGLE_OAUTH_")
        || upper.starts_with("AWS_SECRET")
        || upper.starts_with("AWS_SESSION_TOKEN")
        || upper.starts_with("AZURE_CLIENT_SECRET")
        || upper.starts_with("OPENAI_API_KEY")
        || upper.starts_with("ANTHROPIC_API_KEY")
        || upper.starts_with("PYPI_API_TOKEN")
}
