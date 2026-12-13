//! Real process execution layer for Podman containers and Buildah image builds.

use registry_engine::ToolRecord;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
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

/// Executes external binaries with argument arrays (never shell string interpolation).
pub fn execute_command_with_timeout(
    binary: &str,
    args: &[String],
    working_dir: Option<&Path>,
    env_vars: &[(String, String)],
    timeout: Duration,
) -> Result<ProcessExecutionResult, ContainerError> {
    let mut cmd = Command::new(binary);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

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

    loop {
        match child.try_wait()? {
            Some(status) => {
                let mut stdout_buf = String::new();
                let mut stderr_buf = String::new();
                if let Some(mut out) = child.stdout.take() {
                    let _ = out.read_to_string(&mut stdout_buf);
                }
                if let Some(mut err) = child.stderr.take() {
                    let _ = err.read_to_string(&mut stderr_buf);
                }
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
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(ContainerError::Timeout(timeout.as_secs()));
                }
                std::thread::sleep(Duration::from_millis(25));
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
            return Err(ContainerError::RuntimeFailure("podman".to_string(), res.stderr));
        }
        Ok(res.stdout.trim().to_string())
    }

    pub fn pull_image(&self, image: &str, timeout: Duration) -> Result<ProcessExecutionResult, ContainerError> {
        execute_command_with_timeout(
            "podman",
            &["pull".to_string(), image.to_string()],
            None,
            &[],
            timeout,
        )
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
        let image = &tool.container.category_image;
        let mut args = vec![
            "run".to_string(),
            "--rm".to_string(),
            format!("--memory={}m", limits.memory_mb),
            format!("--cpus={:.2}", limits.cpu_cores),
            "-v".to_string(),
            format!("{project_host_dir}:/workspace:Z"),
            "-w".to_string(),
            "/workspace".to_string(),
        ];

        if tool.container.privileged && explicit_privilege_grant {
            args.push("--privileged".to_string());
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

    pub fn create_container(
        &self,
        name: &str,
        image: &str,
        project_host_dir: &str,
        limits: &ResourceLimits,
    ) -> Result<ProcessExecutionResult, ContainerError> {
        let args = vec![
            "create".to_string(),
            "--name".to_string(),
            name.to_string(),
            format!("--memory={}m", limits.memory_mb),
            format!("--cpus={:.2}", limits.cpu_cores),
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
        let warnings = validate_containerfile(containerfile)?;
        let args = vec![
            "bud".to_string(),
            "-f".to_string(),
            containerfile.display().to_string(),
            "-t".to_string(),
            format!("localhost/{category_image}:latest"),
            context_dir.display().to_string(),
        ];
        let res = execute_command_with_timeout("buildah", &args, Some(context_dir), &[], timeout)?;
        Ok((warnings, res))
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
            return Err(ContainerError::RuntimeFailure("podman images".to_string(), res.stderr));
        }
        let parsed: Vec<serde_json::Value> = serde_json::from_str(&res.stdout).unwrap_or_default();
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
                .filter(|s| !s.is_empty());
            let size_bytes = item.get("Size").and_then(|v| v.as_u64());
            for n in names {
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
            return Err(ContainerError::RuntimeFailure("skopeo inspect".to_string(), res.stderr));
        }
        serde_json::from_str(&res.stdout)
            .map_err(|e| ContainerError::RuntimeFailure("skopeo inspect json".to_string(), e.to_string()))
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

    pub fn terminate_pid(pid: u32) -> Result<(), ContainerError> {
        #[cfg(unix)]
        let (bin, args) = ("kill", vec!["-TERM".to_string(), pid.to_string()]);
        #[cfg(windows)]
        let (bin, args) = (
            "taskkill",
            vec!["/PID".to_string(), pid.to_string(), "/T".to_string(), "/F".to_string()],
        );
        let res = execute_command_with_timeout(bin, &args, None, &[], Duration::from_secs(10))?;
        if res.exit_code != 0 {
            return Err(ContainerError::RuntimeFailure(bin.to_string(), res.stderr));
        }
        Ok(())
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
        let folder = match category_image {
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
        };
        repo_root.join("environments").join(folder).join("Containerfile")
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
            "[storage]\ndriver = \"overlay\"\ngraphroot = \"/mnt/d/Electronics/podman/storage\"\n".to_string()
        });
        let root_str = install_root.display().to_string().trim_end_matches('/').to_string();
        Ok(template.replace("/mnt/d/Electronics", &root_str))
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
                vec!["/C".to_string(), "echo".to_string(), "cuprum_ok".to_string()],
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
        assert!(mgr.plan_buildah_build(saleae, "Containerfile", ".").is_err());

        let tcad_cf = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("..")
            .join("..")
            .join("environments")
            .join("tcad")
            .join("Containerfile");
        let warnings = validate_containerfile(&tcad_cf).expect("valid Containerfile");
        assert!(!warnings.is_empty());
    }
}
