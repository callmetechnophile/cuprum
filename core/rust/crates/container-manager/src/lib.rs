//! Real process execution layer for Podman containers and Buildah image builds.

use registry_engine::ToolRecord;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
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
    #[error("container retention policy `{0:?}` prevented removal")]
    RetentionBlocked(ContainerRetentionPolicy),
    #[error("command `{0}` failed: {1}")]
    RuntimeFailure(String, String),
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalImageInfo {
    pub image_name: String,
    pub digest: Option<String>,
    pub size_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContainerInvocationPlan {
    pub binary: String,
    pub args: Vec<String>,
    pub category_image: String,
    pub isolated_volumes: Vec<String>,
    pub rootless: bool,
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

/// Immediately terminates `pid` and its child process tree on Windows.
#[cfg(windows)]
pub fn terminate_process_tree(pid: u32) {
    let _ = Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

type LineCallback = Arc<dyn Fn(&str, bool) + Send + Sync>;

fn spawn_pipe_reader_streaming<R: Read + Send + 'static>(
    pipe: Option<R>,
    is_stderr: bool,
    on_line: LineCallback,
) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let Some(reader) = pipe else {
            return String::new();
        };
        let mut buf_reader = BufReader::new(reader);
        let mut full_buf = Vec::new();
        let mut line_bytes = Vec::new();
        loop {
            line_bytes.clear();
            match buf_reader.read_until(b'\n', &mut line_bytes) {
                Ok(0) => break,
                Ok(n) => {
                    if full_buf.len() < MAX_PIPE_CAPTURE_BYTES {
                        let remaining = MAX_PIPE_CAPTURE_BYTES - full_buf.len();
                        let take_len = n.min(remaining);
                        full_buf.extend_from_slice(&line_bytes[..take_len]);
                    }
                    let mut text = String::from_utf8_lossy(&line_bytes).into_owned();
                    while text.ends_with('\n') || text.ends_with('\r') {
                        text.pop();
                    }
                    if !text.is_empty() {
                        let capped = if text.len() > 8192 {
                            format!("{}...[truncated]", &text[..8192])
                        } else {
                            text
                        };
                        on_line(&capped, is_stderr);
                    }
                }
                Err(_) => break,
            }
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
    let mut cmd = Command::new(binary);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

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
        match child.try_wait()? {
            Some(status) => {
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
                    let _ = out_handle.join();
                    let _ = err_handle.join();
                    return Err(ContainerError::Timeout(timeout.as_secs()));
                }
                std::thread::sleep(Duration::from_millis(15));
            }
        }
    }
}

/// Validates a Containerfile before passing it to Buildah.
pub fn validate_containerfile(path: &Path) -> Result<Vec<String>, ContainerError> {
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

    fn validate_host_mount_dir(project_host_dir: &str) -> Result<(), ContainerError> {
        let trimmed = project_host_dir.trim();
        if trimmed.is_empty()
            || trimmed.contains(':')
            || trimmed.contains('\0')
            || trimmed.contains('\n')
            || trimmed.contains('\r')
        {
            return Err(ContainerError::RuntimeFailure(
                "podman mount validation".to_string(),
                format!("Invalid or unsafe project host directory `{project_host_dir}`"),
            ));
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
        if tool.container.privileged && !explicit_privilege_grant {
            return Err(ContainerError::PrivilegedDenied(tool.tool_id.clone()));
        }
        Self::enforce_hardware_access(tool, explicit_privilege_grant)?;
        Self::validate_host_mount_dir(project_host_dir)?;
        let image = &tool.container.category_image;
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

        if tool.container.privileged && explicit_privilege_grant {
            args.push("--privileged".to_string());
        } else {
            args.push("--cap-drop=ALL".to_string());
            args.push("--security-opt=no-new-privileges".to_string());
        }
        let allows_network = tool
            .container
            .environment_variables
            .iter()
            .any(|v| v == "CUPRUM_ALLOW_NETWORK=1");
        if !allows_network {
            args.push("--network=none".to_string());
        }

        for env_var in &tool.container.environment_variables {
            args.push("-e".to_string());
            args.push(env_var.clone());
        }

        if tool.container.gui_required {
            args.push("-e".to_string());
            args.push("DISPLAY".to_string());
        }

        args.push(format!("localhost/{image}:latest"));
        args.extend(command.iter().cloned());

        Ok(ContainerInvocationPlan {
            binary: "podman".to_string(),
            args,
            category_image: image.clone(),
            isolated_volumes: vec![format!("{project_host_dir}:/workspace:Z")],
            rootless: !tool.container.privileged,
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
        execute_command_with_timeout_streaming(
            &plan.binary,
            &plan.args,
            working_dir,
            &[],
            timeout,
            on_spawn,
            on_line,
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
        let warnings = validate_containerfile(containerfile)?;
        let image_ref = if image_or_category.contains('/') || image_or_category.contains(':') {
            image_or_category.to_string()
        } else {
            format!("localhost/{image_or_category}:latest")
        };
        let mut args = vec![
            "bud".to_string(),
            "--layers".to_string(),
            "--pull=ifnewer".to_string(),
            "--network=host".to_string(),
        ];
        for (k, v) in build_args {
            args.push("--build-arg".to_string());
            args.push(format!("{k}={v}"));
        }
        args.extend([
            "-f".to_string(),
            containerfile.display().to_string(),
            "-t".to_string(),
            image_ref,
            context_dir.display().to_string(),
        ]);
        let res = execute_command_with_timeout("buildah", &args, Some(context_dir), &[], timeout)?;
        Ok((warnings, res))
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
        Self::remove_image_tag(backup_ref);
        if tagged.exit_code != 0 {
            return Err(ContainerError::RuntimeFailure(
                format!("podman tag {backup_ref} {target_ref}"),
                tagged.stderr,
            ));
        }
        Ok(())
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
        let mut out = Vec::new();
        for item in parsed {
            let names: Vec<String> = item
                .get("Names")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let digest = item
                .get("Digest")
                .and_then(|v| v.as_str())
                .map(ToString::to_string)
                .filter(|s| !s.is_empty() && s != "<none>");
            let size_bytes = item.get("Size").and_then(|v| v.as_u64());
            for n in names {
                if n.contains("<none>") {
                    continue;
                }
                out.push(LocalImageInfo {
                    image_name: n,
                    digest: digest.clone(),
                    size_bytes,
                });
            }
        }
        Ok(out)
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
        if pid == 0 || pid > i32::MAX as u32 {
            return false;
        }
        // SAFETY: `pid` is in `1..=i32::MAX` and signal `0` performs an existence check only.
        unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
    }

    pub fn terminate_pid(pid: u32) -> Result<(), ContainerError> {
        Self::terminate_pid_with_grace(pid, Duration::from_millis(500))
    }

    /// Terminates a process group/tree gracefully (`SIGTERM` on Unix) and escalates to `SIGKILL`
    /// if still alive after `grace`. Uses `taskkill /PID ... /T /F` on Windows.
    pub fn terminate_pid_with_grace(pid: u32, grace: Duration) -> Result<(), ContainerError> {
        #[cfg(unix)]
        {
            let signalled = send_unix_signal(pid, libc::SIGTERM);
            if !signalled && !Self::is_pid_alive_non_zombie(pid) {
                return Ok(());
            }
            let start = Instant::now();
            while start.elapsed() < grace {
                if !Self::is_pid_alive_non_zombie(pid) {
                    return Ok(());
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            if Self::is_pid_alive_non_zombie(pid) {
                terminate_process_tree(pid);
            }
            Ok(())
        }
        #[cfg(windows)]
        {
            let _ = grace;
            let args = vec![
                "/PID".to_string(),
                pid.to_string(),
                "/T".to_string(),
                "/F".to_string(),
            ];
            let res = execute_command_with_timeout(
                "taskkill",
                &args,
                None,
                &[],
                Duration::from_secs(10),
            )?;
            if res.exit_code != 0 {
                return Err(ContainerError::RuntimeFailure(
                    "taskkill".to_string(),
                    res.stderr,
                ));
            }
            Ok(())
        }
    }

    /// Verifies a tool command inside a built rootless container with network disabled and capabilities dropped,
    /// returning the first non-empty stdout/stderr line as probed version/banner output.
    pub fn verify_tool_in_image(
        image_ref: &str,
        verify_cmd: &str,
    ) -> Result<Option<String>, ContainerError> {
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
        let line = res
            .stdout
            .lines()
            .chain(res.stderr.lines())
            .map(str::trim)
            .find(|l| {
                !l.is_empty()
                    && !l.contains("cgroupv2 manager")
                    && !l.contains("using systemd, you may need")
                    && !l.contains("enable lingering with")
                    && !l.contains("Falling back to --cgroup-manager")
            })
            .map(|l| l.chars().take(120).collect::<String>());
        Ok(line)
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

    pub fn resolve_containerfile_for_tool(
        repo_root: &Path,
        category_image: &str,
        tool_id: &str,
    ) -> (PathBuf, bool) {
        let folder = Self::folder_for_category(category_image);
        let per_tool = repo_root
            .join("environments")
            .join(folder)
            .join("tools")
            .join(format!("{tool_id}.Containerfile"));
        if per_tool.is_file() {
            (per_tool, true)
        } else {
            (
                repo_root
                    .join("environments")
                    .join(folder)
                    .join("Containerfile"),
                false,
            )
        }
    }

    fn folder_for_category(category_image: &str) -> &'static str {
        match category_image
            .trim_start_matches("localhost/")
            .split(':')
            .next()
            .unwrap_or("")
        {
            "cuprum-tcad" => "tcad",
            "cuprum-icdesign" => "icdesign",
            "cuprum-fpga" => "fpga",
            "cuprum-pcb" => "pcb",
            "cuprum-embedded" => "embedded",
            "cuprum-toolchain" => "programming_build",
            "cuprum-instrumentation" => "instrumentation",
            "cuprum-rf-dsp" => "rf-dsp",
            "cuprum-aiml" => "aiml",
            "cuprum-infra" => "infrastructure_devops",
            _ => "documentation",
        }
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
        let (bin, ok_args, sleep_args) = if cfg!(windows) {
            (
                "cmd",
                vec![
                    "/C".to_string(),
                    "echo".to_string(),
                    "cuprum_ok".to_string(),
                ],
                vec!["/C".to_string(), "ping -n 4 127.0.0.1 >nul".to_string()],
            )
        } else {
            (
                "sh",
                vec!["-c".to_string(), "echo cuprum_ok".to_string()],
                vec!["-c".to_string(), "sleep 3".to_string()],
            )
        };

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
        let (bin, args) = if cfg!(windows) {
            (
                "powershell",
                vec![
                    "-NoProfile".to_string(),
                    "-Command".to_string(),
                    "Write-Output ('A' * 131072)".to_string(),
                ],
            )
        } else {
            (
                "sh",
                vec![
                    "-c".to_string(),
                    "head -c 131072 /dev/zero | tr '\\0' 'A'".to_string(),
                ],
            )
        };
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
        let (bin, args) = if cfg!(windows) {
            (
                "powershell",
                vec![
                    "-NoProfile".to_string(),
                    "-Command".to_string(),
                    "Write-Output 'line-1'; Start-Sleep -Milliseconds 120; Write-Output 'line-2'"
                        .to_string(),
                ],
            )
        } else {
            (
                "sh",
                vec![
                    "-c".to_string(),
                    "printf 'line-1\\n'; sleep 0.12; printf 'line-2\\n'".to_string(),
                ],
            )
        };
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
}
