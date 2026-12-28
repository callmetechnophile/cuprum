//! H4: Rootless Podman runtime adapter executed strictly inside OpenPBS allocations.
//!
//! Security & architectural invariants (`ADR-009`, `docs/implementation/hpc/h4-rootless-podman-pbs.md`):
//! - Never executes outside an active OpenPBS allocation (`PBS_JOBID` + vnodes + bounds).
//! - Runs strictly as the unprivileged submitting user; refuses UID 0, `--privileged`,
//!   and any fallback to rootful Podman or Docker sockets.
//! - Enforces digest-pinned container images (`@sha256:...` or `sha256:...`), declared safe
//!   mounts, explicit network policy (`--network=none` default), `--cap-drop=ALL`,
//!   `--security-opt=no-new-privileges`, and PBS-bounded `--cpus` / `--memory`.
//! - Keeps GPU, MPI, and RDMA disabled by default until qualified separately.

use environment_engine::linux_platform::CapabilityState;
use environment_engine::CgroupVersion;
use environment_engine::{HostInventoryReport, PreflightCheckStatus};
use hpc_contracts::{is_valid_sha256_ref, ContractError, NetworkMode, RootlessPodmanJobPolicy};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use thiserror::Error;
use uuid::Uuid;

/// Maximum bytes drained per container stream during bounded PBS step capture.
const MAX_CONTAINER_LOG_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum HpcRuntimeError {
    #[error("execution refused outside active OpenPBS allocation: {0}")]
    NotInsidePbsAllocation(String),

    #[error("root, privileged, or rootful runtime fallback is prohibited: {0}")]
    PrivilegedOrRootFallbackDenied(String),

    #[error("container image must be digest-pinned (`@sha256:<64hex>`), got `{0}`")]
    UnpinnedImageRejected(String),

    #[error("requested container resources exceed OpenPBS allocation: {0}")]
    AllocationExceeded(String),

    #[error("hardware/fabric capability `{0}` is disabled in H4 until separately qualified")]
    FeatureDisabled(String),

    #[error("host runtime preflight blocked rootless Podman execution: {0}")]
    PreflightBlocked(String),

    #[error("contract validation failed: {0}")]
    Contract(#[from] ContractError),

    #[error("container workload exceeded PBS walltime ({0}s)")]
    WalltimeExceeded(u64),

    #[error("container workload cancelled by signal")]
    Cancelled,

    #[error("container runtime failure: {0}")]
    RuntimeFailed(String),
}

/// Active OpenPBS allocation metadata (`PBS_JOBID`, vnodes, and scheduler bounds).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PbsAllocationContext {
    pub pbs_job_id: String,
    pub submitting_user: String,
    pub assigned_vnodes: Vec<String>,
    pub allocated_cpus: u64,
    pub allocated_memory_bytes: u64,
    pub allocated_gpus: u64,
    pub walltime_secs: u64,
}

impl PbsAllocationContext {
    /// Validates that execution occurs inside a non-empty, scheduler-confirmed PBS allocation.
    pub fn validate(&self) -> Result<(), HpcRuntimeError> {
        if self.pbs_job_id.trim().is_empty() {
            return Err(HpcRuntimeError::NotInsidePbsAllocation(
                "missing PBS_JOBID".into(),
            ));
        }
        if self.pbs_job_id.starts_with('-')
            || !self
                .pbs_job_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'[' | b']'))
        {
            return Err(HpcRuntimeError::NotInsidePbsAllocation(format!(
                "invalid PBS_JOBID `{}`",
                self.pbs_job_id
            )));
        }
        if self.submitting_user.trim().is_empty() || self.submitting_user == "root" {
            return Err(HpcRuntimeError::PrivilegedOrRootFallbackDenied(format!(
                "invalid unprivileged submitting_user `{}`",
                self.submitting_user
            )));
        }
        if self.assigned_vnodes.is_empty() {
            return Err(HpcRuntimeError::NotInsidePbsAllocation(
                "assigned_vnodes cannot be empty".into(),
            ));
        }
        if self.allocated_cpus == 0 || self.allocated_memory_bytes == 0 || self.walltime_secs == 0 {
            return Err(HpcRuntimeError::NotInsidePbsAllocation(
                "allocated_cpus, allocated_memory_bytes, and walltime_secs must be >= 1".into(),
            ));
        }
        Ok(())
    }

    /// Reads OpenPBS allocation context from process environment (`PBS_JOBID`, `PBS_NODEFILE`, etc.).
    pub fn from_env(
        submitting_user: String,
        allocated_cpus: u64,
        allocated_memory_bytes: u64,
        walltime_secs: u64,
    ) -> Result<Self, HpcRuntimeError> {
        let pbs_job_id = std::env::var("PBS_JOBID").map_err(|_| {
            HpcRuntimeError::NotInsidePbsAllocation(
                "`PBS_JOBID` environment variable not set".into(),
            )
        })?;
        let assigned_vnodes = if let Ok(nodefile) = std::env::var("PBS_NODEFILE") {
            let raw = std::fs::read_to_string(&nodefile).map_err(|e| {
                HpcRuntimeError::NotInsidePbsAllocation(format!(
                    "failed reading PBS_NODEFILE `{nodefile}`: {e}"
                ))
            })?;
            let mut nodes: Vec<String> = raw
                .lines()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .collect();
            nodes.sort();
            nodes.dedup();
            nodes
        } else {
            return Err(HpcRuntimeError::NotInsidePbsAllocation(
                "`PBS_NODEFILE` environment variable not set".into(),
            ));
        };

        let ctx = Self {
            pbs_job_id,
            submitting_user,
            assigned_vnodes,
            allocated_cpus,
            allocated_memory_bytes,
            allocated_gpus: 0,
            walltime_secs,
        };
        ctx.validate()?;
        Ok(ctx)
    }
}

/// Container workload execution request inside an OpenPBS allocation (`H4`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PbsPodmanExecSpec {
    pub workload_id: Uuid,
    pub tool_id: String,
    pub tool_version: String,
    pub image_ref: String,
    pub allocation: PbsAllocationContext,
    pub requested_cpus: u64,
    pub requested_memory_bytes: u64,
    pub request_gpu: bool,
    pub request_mpi: bool,
    pub request_rdma: bool,
    pub policy: RootlessPodmanJobPolicy,
    pub workdir: String,
    pub command: Vec<String>,
    /// Optional explicit scoped GPU devices (CDI `nvidia.com/gpu=<id>`, `/dev/dri/renderD<N>`, `/dev/kfd`).
    #[serde(default)]
    pub gpu_device_ids: Vec<String>,
    /// Optional explicit MPI hostfile path mounted read-only when `request_mpi` is enabled.
    #[serde(default)]
    pub mpi_hostfile_path: Option<String>,
    /// Optional explicit PMIx socket path mounted read-write when `request_mpi` is enabled.
    #[serde(default)]
    pub pmix_socket_path: Option<String>,
    /// Optional explicit RDMA device nodes (`/dev/infiniband/uverbs<N>`, `/dev/infiniband/rdma_cm`).
    #[serde(default)]
    pub rdma_devices: Vec<String>,
    /// Optional node-local scratch directory bind-mounted rw and exported as `TMPDIR`.
    #[serde(default)]
    pub local_scratch_dir: Option<String>,
    /// Optional shared filesystem staging directory for verified input/output transfers.
    #[serde(default)]
    pub shared_staging_dir: Option<String>,
    /// Optional file-backed streaming log destination.
    #[serde(default)]
    pub log_file_path: Option<String>,
}

/// Extracts and validates the immutable `sha256:<64hex>` digest from `<repo>@sha256:...`.
pub fn extract_pinned_image_digest(image_ref: &str) -> Result<String, HpcRuntimeError> {
    let trimmed = image_ref.trim();
    if is_valid_sha256_ref(trimmed) {
        return Ok(trimmed.to_string());
    }
    if let Some((_, digest_part)) = trimmed.rsplit_once("@sha256:") {
        let candidate = format!("sha256:{digest_part}");
        if is_valid_sha256_ref(&candidate) && !trimmed.starts_with('-') {
            return Ok(candidate);
        }
    }
    Err(HpcRuntimeError::UnpinnedImageRejected(
        image_ref.to_string(),
    ))
}

/// Verifies H1 rootless Podman host prerequisites fail-closed prior to launching a PBS job step.
pub fn validate_host_preflight_for_pbs_podman(
    report: &HostInventoryReport,
) -> Result<(), HpcRuntimeError> {
    if !report.podman.installed
        || report.podman.rootless_capable != CapabilityState::Available
        || report.podman.status != PreflightCheckStatus::Pass
    {
        return Err(HpcRuntimeError::PreflightBlocked(
            "rootless Podman not installed or functional".into(),
        ));
    }
    if report.security_and_cgroups.user_namespaces != CapabilityState::Available {
        return Err(HpcRuntimeError::PreflightBlocked(
            "unprivileged user namespaces unavailable".into(),
        ));
    }
    if report.security_and_cgroups.subuid_subgid != CapabilityState::Available {
        return Err(HpcRuntimeError::PreflightBlocked(
            "/etc/subuid or /etc/subgid ranges unconfigured".into(),
        ));
    }
    if report.security_and_cgroups.cgroup_version != CgroupVersion::V2 {
        return Err(HpcRuntimeError::PreflightBlocked(format!(
            "cgroups v2 required, found {:?}",
            report.security_and_cgroups.cgroup_version
        )));
    }
    Ok(())
}

/// Deterministic rootless `podman run` invocation plan bounded by PBS allocation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PodmanRunPlan {
    pub container_name: String,
    pub image_digest: String,
    pub args: Vec<String>,
    pub cpu_limit: u64,
    pub memory_limit_bytes: u64,
    pub walltime_secs: u64,
}

fn validate_safe_abs_path(path: &str, label: &str) -> Result<(), HpcRuntimeError> {
    let trimmed = path.trim();
    if trimmed.is_empty()
        || !trimmed.starts_with('/')
        || trimmed.starts_with('-')
        || trimmed.contains('\0')
        || trimmed.contains(':')
        || trimmed.split('/').any(|s| s == "..")
    {
        return Err(HpcRuntimeError::RuntimeFailed(format!(
            "unsafe {label} path `{path}`"
        )));
    }
    Ok(())
}

fn validate_scoped_gpu_device(dev: &str) -> Result<(), HpcRuntimeError> {
    let trimmed = dev.trim();
    if let Some(id) = trimmed.strip_prefix("nvidia.com/gpu=") {
        if !id.is_empty()
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
        {
            return Ok(());
        }
    }
    if let Some(idx) = trimmed.strip_prefix("/dev/dri/renderD") {
        if !idx.is_empty() && idx.bytes().all(|b| b.is_ascii_digit()) {
            return Ok(());
        }
    }
    if trimmed == "/dev/kfd" {
        return Ok(());
    }
    Err(HpcRuntimeError::PrivilegedOrRootFallbackDenied(format!(
        "unsupported or overly broad GPU device selector `{dev}` (use CDI `nvidia.com/gpu=<id>`, `/dev/dri/renderD<N>`, or `/dev/kfd`)"
    )))
}

fn validate_scoped_rdma_device(dev: &str) -> Result<(), HpcRuntimeError> {
    let trimmed = dev.trim();
    if trimmed == "/dev/infiniband/rdma_cm" {
        return Ok(());
    }
    if let Some(idx) = trimmed.strip_prefix("/dev/infiniband/uverbs") {
        if !idx.is_empty() && idx.bytes().all(|b| b.is_ascii_digit()) {
            return Ok(());
        }
    }
    Err(HpcRuntimeError::PrivilegedOrRootFallbackDenied(format!(
        "unsupported or overly broad RDMA device selector `{dev}` (use `/dev/infiniband/uverbs<N>` or `/dev/infiniband/rdma_cm`)"
    )))
}

/// Copies `src` to `dst` via a temporary sibling file and returns the verified `sha256:<hex>` digest.
pub fn stage_file_with_sha256(src: &Path, dst: &Path) -> Result<String, HpcRuntimeError> {
    if !src.is_file() {
        return Err(HpcRuntimeError::RuntimeFailed(format!(
            "staging source `{}` is not a regular file",
            src.display()
        )));
    }
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent).map_err(|e| {
            HpcRuntimeError::RuntimeFailed(format!(
                "failed creating staging directory `{}`: {e}",
                parent.display()
            ))
        })?;
    }
    let tmp = dst.with_extension(format!("staging-{}.tmp", Uuid::new_v4()));
    let mut reader = std::fs::File::open(src).map_err(|e| {
        HpcRuntimeError::RuntimeFailed(format!("failed opening `{}`: {e}", src.display()))
    })?;
    let mut writer = std::fs::File::create(&tmp).map_err(|e| {
        HpcRuntimeError::RuntimeFailed(format!("failed creating `{}`: {e}", tmp.display()))
    })?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buf).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            HpcRuntimeError::RuntimeFailed(format!("failed reading `{}`: {e}", src.display()))
        })?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        writer.write_all(&buf[..n]).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            HpcRuntimeError::RuntimeFailed(format!("failed writing `{}`: {e}", tmp.display()))
        })?;
    }
    writer.sync_all().map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        HpcRuntimeError::RuntimeFailed(format!("failed syncing `{}`: {e}", tmp.display()))
    })?;
    drop(writer);
    let src_digest = hpc_contracts::format_sha256_digest(&hasher.finalize());
    std::fs::rename(&tmp, dst).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        HpcRuntimeError::RuntimeFailed(format!(
            "failed finalizing staged file `{}`: {e}",
            dst.display()
        ))
    })?;
    let dst_digest = sha256_file_ref(dst)?;
    if src_digest != dst_digest {
        let _ = std::fs::remove_file(dst);
        return Err(HpcRuntimeError::RuntimeFailed(format!(
            "staging SHA-256 mismatch: expected {src_digest}, got {dst_digest}"
        )));
    }
    Ok(dst_digest)
}

/// Appends a single log line to a file-backed streaming workload log.
pub fn append_streaming_log_line(log_path: &Path, line: &str) -> Result<(), HpcRuntimeError> {
    if let Some(parent) = log_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| {
                HpcRuntimeError::RuntimeFailed(format!(
                    "failed creating log dir `{}`: {e}",
                    parent.display()
                ))
            })?;
        }
    }
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path)
        .map_err(|e| {
            HpcRuntimeError::RuntimeFailed(format!(
                "failed opening log file `{}`: {e}",
                log_path.display()
            ))
        })?;
    writeln!(f, "{line}").map_err(|e| {
        HpcRuntimeError::RuntimeFailed(format!(
            "failed writing log file `{}`: {e}",
            log_path.display()
        ))
    })?;
    Ok(())
}

/// Builds a direct-argv `skopeo copy` plan for pre-staging digest-pinned images into a cluster mirror.
pub fn build_registry_prestage_plan(
    image_ref: &str,
    mirror_registry: &str,
) -> Result<Vec<String>, HpcRuntimeError> {
    let _digest = extract_pinned_image_digest(image_ref)?;
    let mirror = mirror_registry.trim().trim_end_matches('/');
    if mirror.is_empty()
        || mirror.starts_with('-')
        || mirror.contains("://")
        || mirror.contains(char::is_whitespace)
    {
        return Err(HpcRuntimeError::RuntimeFailed(format!(
            "invalid mirror registry `{mirror_registry}`"
        )));
    }
    let path_part = image_ref
        .trim()
        .split_once('/')
        .map(|(_, rest)| rest)
        .unwrap_or(image_ref.trim());
    Ok(vec![
        "skopeo".to_string(),
        "copy".to_string(),
        "--preserve-digests".to_string(),
        format!("docker://{}", image_ref.trim()),
        format!("docker://{mirror}/{path_part}"),
    ])
}

/// Validates every H4 security, allocation, and policy invariant before producing `podman run` args.
pub fn build_podman_run_plan(
    spec: &PbsPodmanExecSpec,
    active_uid: u32,
    active_user: &str,
) -> Result<PodmanRunPlan, HpcRuntimeError> {
    if active_uid == 0 || active_user == "root" {
        return Err(HpcRuntimeError::PrivilegedOrRootFallbackDenied(
            "refusing root execution (UID 0) inside PBS allocation".into(),
        ));
    }
    spec.allocation.validate()?;
    if active_user != spec.allocation.submitting_user {
        return Err(HpcRuntimeError::PrivilegedOrRootFallbackDenied(format!(
            "active user `{active_user}` does not match PBS submitting_user `{}`",
            spec.allocation.submitting_user
        )));
    }
    if spec.request_gpu && (spec.gpu_device_ids.is_empty() || spec.allocation.allocated_gpus == 0) {
        return Err(HpcRuntimeError::FeatureDisabled("gpu".into()));
    }
    if spec.request_mpi && spec.mpi_hostfile_path.is_none() {
        return Err(HpcRuntimeError::FeatureDisabled("mpi".into()));
    }
    if spec.request_rdma && spec.rdma_devices.is_empty() {
        return Err(HpcRuntimeError::FeatureDisabled("rdma".into()));
    }
    if spec.policy.privileged || !spec.policy.rootless {
        return Err(HpcRuntimeError::PrivilegedOrRootFallbackDenied(
            "privileged or rootful container policy rejected".into(),
        ));
    }
    spec.policy.validate()?;

    if spec.request_gpu {
        for dev in &spec.gpu_device_ids {
            validate_scoped_gpu_device(dev)?;
        }
    }
    if spec.request_mpi {
        if let Some(ref hf) = spec.mpi_hostfile_path {
            validate_safe_abs_path(hf, "mpi_hostfile")?;
        }
        if let Some(ref pmix) = spec.pmix_socket_path {
            validate_safe_abs_path(pmix, "pmix_socket")?;
        }
    }
    if spec.request_rdma {
        for dev in &spec.rdma_devices {
            validate_scoped_rdma_device(dev)?;
        }
    }
    if let Some(ref scratch) = spec.local_scratch_dir {
        validate_safe_abs_path(scratch, "local_scratch_dir")?;
    }
    if let Some(ref staging) = spec.shared_staging_dir {
        validate_safe_abs_path(staging, "shared_staging_dir")?;
    }

    if spec.requested_cpus == 0 || spec.requested_memory_bytes == 0 {
        return Err(HpcRuntimeError::AllocationExceeded(
            "requested_cpus and requested_memory_bytes must be >= 1".into(),
        ));
    }
    if spec.requested_cpus > spec.allocation.allocated_cpus {
        return Err(HpcRuntimeError::AllocationExceeded(format!(
            "requested {} CPUs exceeds PBS allocation {}",
            spec.requested_cpus, spec.allocation.allocated_cpus
        )));
    }
    if spec.requested_memory_bytes > spec.allocation.allocated_memory_bytes {
        return Err(HpcRuntimeError::AllocationExceeded(format!(
            "requested {} memory bytes exceeds PBS allocation {}",
            spec.requested_memory_bytes, spec.allocation.allocated_memory_bytes
        )));
    }
    if spec.command.is_empty() || spec.tool_id.trim().is_empty() {
        return Err(HpcRuntimeError::RuntimeFailed(
            "command and tool_id must be non-empty".into(),
        ));
    }
    if !spec.workdir.starts_with('/') || spec.workdir.split('/').any(|s| s == "..") {
        return Err(HpcRuntimeError::RuntimeFailed(format!(
            "unsafe container workdir `{}`",
            spec.workdir
        )));
    }

    let image_digest = extract_pinned_image_digest(&spec.image_ref)?;
    let job_prefix: String = spec
        .allocation
        .pbs_job_id
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .take(24)
        .collect();
    let wl_prefix: String = spec.workload_id.to_string().chars().take(8).collect();
    let container_name = format!("cuprum-pbs-{job_prefix}-{wl_prefix}");
    let mem_mb = spec.requested_memory_bytes.div_ceil(1024 * 1024).max(1);

    let net_flag = match spec.policy.network_mode {
        NetworkMode::None => "--network=none",
        NetworkMode::JustifiedBridge => "--network=bridge",
    };

    let mut args = vec![
        "run".to_string(),
        "--rm".to_string(),
        "--name".to_string(),
        container_name.clone(),
        "--cpus".to_string(),
        spec.requested_cpus.to_string(),
        "--memory".to_string(),
        format!("{mem_mb}m"),
        "--cap-drop=ALL".to_string(),
        "--security-opt=no-new-privileges".to_string(),
        net_flag.to_string(),
        "--workdir".to_string(),
        spec.workdir.clone(),
    ];

    for m in &spec.policy.mounts {
        let mode = if m.read_only { "ro" } else { "rw" };
        args.push("--volume".to_string());
        args.push(format!("{}:{}:{},Z", m.host_path, m.container_path, mode));
    }

    if spec.request_gpu {
        for dev in &spec.gpu_device_ids {
            args.push("--device".to_string());
            args.push(dev.trim().to_string());
        }
    }

    if spec.request_mpi {
        if let Some(ref hf) = spec.mpi_hostfile_path {
            let trimmed = hf.trim();
            args.push("--volume".to_string());
            args.push(format!("{trimmed}:{trimmed}:ro,Z"));
            args.push("-e".to_string());
            args.push(format!("PBS_NODEFILE={trimmed}"));
        }
        if let Some(ref pmix) = spec.pmix_socket_path {
            let trimmed = pmix.trim();
            args.push("--volume".to_string());
            args.push(format!("{trimmed}:{trimmed}:rw,Z"));
        }
    }

    if spec.request_rdma {
        for dev in &spec.rdma_devices {
            args.push("--device".to_string());
            args.push(dev.trim().to_string());
        }
        args.push("--cap-add=IPC_LOCK".to_string());
        args.push("--ulimit=memlock=-1:-1".to_string());
    }

    if let Some(ref scratch) = spec.local_scratch_dir {
        let trimmed = scratch.trim();
        args.push("--volume".to_string());
        args.push(format!("{trimmed}:{trimmed}:rw,Z"));
        args.push("-e".to_string());
        args.push(format!("TMPDIR={trimmed}"));
    }

    args.push("--".to_string());
    args.push(spec.image_ref.clone());
    args.extend(spec.command.iter().cloned());

    Ok(PodmanRunPlan {
        container_name,
        image_digest,
        args,
        cpu_limit: spec.requested_cpus,
        memory_limit_bytes: spec.requested_memory_bytes,
        walltime_secs: spec.allocation.walltime_secs,
    })
}

/// Complete PBS + rootless Podman provenance emitted on every H4 execution attempt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HpcExecutionProvenance {
    pub workload_id: Uuid,
    pub pbs_job_id: String,
    pub submitting_user: String,
    pub assigned_vnodes: Vec<String>,
    pub tool_id: String,
    pub tool_version: String,
    pub image_ref: String,
    pub image_digest: String,
    pub cpu_limit: u64,
    pub memory_limit_bytes: u64,
    pub exit_code: i32,
    pub cleanup_executed: bool,
    pub artifact_sha256: BTreeMap<String, String>,
    pub started_at: Timestamp,
    pub completed_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PodmanExecOutput {
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
    pub cancelled: bool,
}

/// Backend process interface for running & cleaning up rootless Podman containers.
pub trait PodmanBackend: Send + Sync {
    fn current_uid_and_user(&self) -> Result<(u32, String), HpcRuntimeError>;

    fn run_with_walltime(
        &self,
        args: &[String],
        walltime: Duration,
        cancel_flag: &AtomicBool,
    ) -> Result<PodmanExecOutput, HpcRuntimeError>;

    fn force_remove_container(&self, container_name: &str) -> Result<(), HpcRuntimeError>;
}

/// Production rootless `podman` subprocess backend (no shell, bounded walltime, `rm -f` cleanup).
#[derive(Debug, Default, Clone)]
pub struct SystemPodmanBackend;

impl PodmanBackend for SystemPodmanBackend {
    fn current_uid_and_user(&self) -> Result<(u32, String), HpcRuntimeError> {
        #[cfg(unix)]
        let uid = unsafe { libc::geteuid() };
        #[cfg(not(unix))]
        let uid = 0u32;

        let out = Command::new("id")
            .arg("-un")
            .stdin(Stdio::null())
            .output()
            .map_err(|e| HpcRuntimeError::RuntimeFailed(format!("failed running `id -un`: {e}")))?;
        if !out.status.success() {
            return Err(HpcRuntimeError::RuntimeFailed("`id -un` failed".into()));
        }
        let user = String::from_utf8_lossy(&out.stdout).trim().to_string();
        Ok((uid, user))
    }

    fn run_with_walltime(
        &self,
        args: &[String],
        walltime: Duration,
        cancel_flag: &AtomicBool,
    ) -> Result<PodmanExecOutput, HpcRuntimeError> {
        let mut child = Command::new("podman")
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| {
                HpcRuntimeError::RuntimeFailed(format!("failed spawning `podman`: {e}"))
            })?;

        let stdout_p = child.stdout.take();
        let stderr_p = child.stderr.take();
        let out_t = std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(r) = stdout_p {
                let _ = r.take(MAX_CONTAINER_LOG_BYTES as u64).read_to_end(&mut buf);
            }
            buf
        });
        let err_t = std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(r) = stderr_p {
                let _ = r.take(MAX_CONTAINER_LOG_BYTES as u64).read_to_end(&mut buf);
            }
            buf
        });

        let deadline = Instant::now() + walltime.max(Duration::from_millis(100));
        loop {
            if cancel_flag.load(Ordering::SeqCst) {
                let _ = child.kill();
                let _ = child.wait();
                return Ok(PodmanExecOutput {
                    exit_code: None,
                    stdout: String::from_utf8_lossy(&out_t.join().unwrap_or_default()).into_owned(),
                    stderr: String::from_utf8_lossy(&err_t.join().unwrap_or_default()).into_owned(),
                    timed_out: false,
                    cancelled: true,
                });
            }
            match child.try_wait() {
                Ok(Some(status)) => {
                    return Ok(PodmanExecOutput {
                        exit_code: status.code(),
                        stdout: String::from_utf8_lossy(&out_t.join().unwrap_or_default())
                            .into_owned(),
                        stderr: String::from_utf8_lossy(&err_t.join().unwrap_or_default())
                            .into_owned(),
                        timed_out: false,
                        cancelled: false,
                    });
                }
                Ok(None) => {
                    if Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Ok(PodmanExecOutput {
                            exit_code: None,
                            stdout: String::from_utf8_lossy(&out_t.join().unwrap_or_default())
                                .into_owned(),
                            stderr: String::from_utf8_lossy(&err_t.join().unwrap_or_default())
                                .into_owned(),
                            timed_out: true,
                            cancelled: false,
                        });
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(e) => {
                    return Err(HpcRuntimeError::RuntimeFailed(format!(
                        "error polling `podman`: {e}"
                    )));
                }
            }
        }
    }

    fn force_remove_container(&self, container_name: &str) -> Result<(), HpcRuntimeError> {
        let _ = Command::new("podman")
            .args(["rm", "-f", "--", container_name])
            .stdin(Stdio::null())
            .output();
        Ok(())
    }
}

/// Authoritative H4 runtime adapter boundary for executing rootless containers inside PBS allocations.
pub trait HpcRuntimeAdapter: Send + Sync {
    fn plan_execution(&self, spec: &PbsPodmanExecSpec) -> Result<PodmanRunPlan, HpcRuntimeError>;

    fn execute_in_allocation(
        &self,
        spec: &PbsPodmanExecSpec,
        artifact_paths: &[&Path],
        cancel_flag: Arc<AtomicBool>,
    ) -> Result<HpcExecutionProvenance, HpcRuntimeError>;
}

/// Rootless Podman runtime adapter executing strictly inside OpenPBS allocations.
pub struct RootlessPodmanPbsRunner<B: PodmanBackend = SystemPodmanBackend> {
    backend: B,
}

impl RootlessPodmanPbsRunner<SystemPodmanBackend> {
    #[must_use]
    pub fn system_default() -> Self {
        Self::new(SystemPodmanBackend)
    }
}

impl<B: PodmanBackend> RootlessPodmanPbsRunner<B> {
    #[must_use]
    pub fn new(backend: B) -> Self {
        Self { backend }
    }
}

fn sha256_file_ref(path: &Path) -> Result<String, HpcRuntimeError> {
    let bytes = std::fs::read(path).map_err(|e| {
        HpcRuntimeError::RuntimeFailed(format!("failed hashing artifact `{}`: {e}", path.display()))
    })?;
    let mut h = Sha256::new();
    h.update(&bytes);
    Ok(hpc_contracts::format_sha256_digest(&h.finalize()))
}

impl<B: PodmanBackend> HpcRuntimeAdapter for RootlessPodmanPbsRunner<B> {
    fn plan_execution(&self, spec: &PbsPodmanExecSpec) -> Result<PodmanRunPlan, HpcRuntimeError> {
        let (uid, user) = self.backend.current_uid_and_user()?;
        build_podman_run_plan(spec, uid, &user)
    }

    fn execute_in_allocation(
        &self,
        spec: &PbsPodmanExecSpec,
        artifact_paths: &[&Path],
        cancel_flag: Arc<AtomicBool>,
    ) -> Result<HpcExecutionProvenance, HpcRuntimeError> {
        let plan = self.plan_execution(spec)?;
        let started_at = Timestamp::now();
        let exec = self.backend.run_with_walltime(
            &plan.args,
            Duration::from_secs(plan.walltime_secs),
            &cancel_flag,
        );
        // Always execute deterministic container cleanup regardless of success/timeout/cancel.
        let cleanup_executed = self
            .backend
            .force_remove_container(&plan.container_name)
            .is_ok();

        let out = exec?;
        if out.cancelled {
            return Err(HpcRuntimeError::Cancelled);
        }
        if out.timed_out {
            return Err(HpcRuntimeError::WalltimeExceeded(plan.walltime_secs));
        }
        let exit_code = out.exit_code.unwrap_or(1);

        let mut artifact_sha256 = BTreeMap::new();
        for &p in artifact_paths {
            let name = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("artifact")
                .to_string();
            artifact_sha256.insert(name, sha256_file_ref(p)?);
        }

        Ok(HpcExecutionProvenance {
            workload_id: spec.workload_id,
            pbs_job_id: spec.allocation.pbs_job_id.clone(),
            submitting_user: spec.allocation.submitting_user.clone(),
            assigned_vnodes: spec.allocation.assigned_vnodes.clone(),
            tool_id: spec.tool_id.clone(),
            tool_version: spec.tool_version.clone(),
            image_ref: spec.image_ref.clone(),
            image_digest: plan.image_digest,
            cpu_limit: plan.cpu_limit,
            memory_limit_bytes: plan.memory_limit_bytes,
            exit_code,
            cleanup_executed,
            artifact_sha256,
            started_at,
            completed_at: Timestamp::now(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    const FIX_VALID: &str =
        include_str!("../../../../../tests/fixtures/hpc/h4/exec_valid_verilator.json");
    const FIX_UNPINNED: &str =
        include_str!("../../../../../tests/fixtures/hpc/h4/exec_unpinned_tag_invalid.json");
    const FIX_PRIVILEGED: &str =
        include_str!("../../../../../tests/fixtures/hpc/h4/exec_privileged_invalid.json");
    const FIX_NO_ALLOC: &str =
        include_str!("../../../../../tests/fixtures/hpc/h4/exec_no_pbs_allocation_invalid.json");
    const FIX_OVERCOMMIT: &str =
        include_str!("../../../../../tests/fixtures/hpc/h4/exec_overcommit_invalid.json");
    const FIX_GPU_DISABLED: &str =
        include_str!("../../../../../tests/fixtures/hpc/h4/exec_gpu_mpi_disabled_invalid.json");
    const FIX_H1_DEBIAN_READY: &str =
        include_str!("../../../../../tests/fixtures/hpc/h1/inventory_debian13_amd64_valid.json");

    struct ScriptedPodmanBackend {
        uid: u32,
        user: String,
        output: Mutex<PodmanExecOutput>,
        removed: Mutex<Vec<String>>,
    }

    impl ScriptedPodmanBackend {
        fn new(uid: u32, user: &str, out: PodmanExecOutput) -> Self {
            Self {
                uid,
                user: user.to_string(),
                output: Mutex::new(out),
                removed: Mutex::new(Vec::new()),
            }
        }
    }

    impl PodmanBackend for ScriptedPodmanBackend {
        fn current_uid_and_user(&self) -> Result<(u32, String), HpcRuntimeError> {
            Ok((self.uid, self.user.clone()))
        }

        fn run_with_walltime(
            &self,
            _args: &[String],
            _walltime: Duration,
            cancel_flag: &AtomicBool,
        ) -> Result<PodmanExecOutput, HpcRuntimeError> {
            let mut out = self.output.lock().unwrap().clone();
            if cancel_flag.load(Ordering::SeqCst) {
                out.cancelled = true;
            }
            Ok(out)
        }

        fn force_remove_container(&self, container_name: &str) -> Result<(), HpcRuntimeError> {
            self.removed
                .lock()
                .unwrap()
                .push(container_name.to_string());
            Ok(())
        }
    }

    #[test]
    fn valid_multinode_pbs_execution_builds_bounded_plan_and_provenance() {
        let h1_rep: HostInventoryReport = serde_json::from_str(FIX_H1_DEBIAN_READY).unwrap();
        assert!(validate_host_preflight_for_pbs_podman(&h1_rep).is_ok());

        let spec: PbsPodmanExecSpec = serde_json::from_str(FIX_VALID).unwrap();
        let backend = ScriptedPodmanBackend::new(
            1000,
            "engineer01",
            PodmanExecOutput {
                exit_code: Some(0),
                stdout: "Verilator 5.034\n".into(),
                stderr: String::new(),
                timed_out: false,
                cancelled: false,
            },
        );
        let tmp = std::env::temp_dir().join(format!("cuprum-h4-prov-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let out_file = tmp.join("sim.out");
        std::fs::write(&out_file, b"ok").unwrap();

        let runner = RootlessPodmanPbsRunner::new(backend);
        let plan = runner.plan_execution(&spec).unwrap();
        assert!(plan.args.contains(&"--cap-drop=ALL".to_string()));
        assert!(plan
            .args
            .contains(&"--security-opt=no-new-privileges".to_string()));
        assert!(plan.args.contains(&"--network=none".to_string()));
        assert!(!plan.args.contains(&"--privileged".to_string()));

        let prov = runner
            .execute_in_allocation(
                &spec,
                &[out_file.as_path()],
                Arc::new(AtomicBool::new(false)),
            )
            .unwrap();
        assert_eq!(prov.exit_code, 0);
        assert_eq!(
            prov.assigned_vnodes,
            vec!["pbs-exec-01".to_string(), "pbs-exec-02".to_string()]
        );
        assert!(prov.cleanup_executed);
        assert!(prov
            .artifact_sha256
            .get("sim.out")
            .is_some_and(|d| d.starts_with("sha256:")));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn rejects_unpinned_privileged_outside_alloc_overcommit_root_and_disabled_features() {
        let backend = ScriptedPodmanBackend::new(
            1000,
            "engineer01",
            PodmanExecOutput {
                exit_code: Some(0),
                stdout: String::new(),
                stderr: String::new(),
                timed_out: false,
                cancelled: false,
            },
        );
        let runner = RootlessPodmanPbsRunner::new(backend);

        let unpinned: PbsPodmanExecSpec = serde_json::from_str(FIX_UNPINNED).unwrap();
        assert!(matches!(
            runner.plan_execution(&unpinned),
            Err(HpcRuntimeError::UnpinnedImageRejected(_))
        ));

        let privileged: PbsPodmanExecSpec = serde_json::from_str(FIX_PRIVILEGED).unwrap();
        assert!(matches!(
            runner.plan_execution(&privileged),
            Err(HpcRuntimeError::PrivilegedOrRootFallbackDenied(_))
        ));

        let no_alloc: PbsPodmanExecSpec = serde_json::from_str(FIX_NO_ALLOC).unwrap();
        assert!(matches!(
            runner.plan_execution(&no_alloc),
            Err(HpcRuntimeError::NotInsidePbsAllocation(_))
        ));

        let overcommit: PbsPodmanExecSpec = serde_json::from_str(FIX_OVERCOMMIT).unwrap();
        assert!(matches!(
            runner.plan_execution(&overcommit),
            Err(HpcRuntimeError::AllocationExceeded(_))
        ));

        let gpu_req: PbsPodmanExecSpec = serde_json::from_str(FIX_GPU_DISABLED).unwrap();
        assert!(matches!(
            runner.plan_execution(&gpu_req),
            Err(HpcRuntimeError::FeatureDisabled(_))
        ));

        // Root UID 0 must always be refused
        let valid: PbsPodmanExecSpec = serde_json::from_str(FIX_VALID).unwrap();
        let root_backend = ScriptedPodmanBackend::new(
            0,
            "root",
            PodmanExecOutput {
                exit_code: Some(0),
                stdout: String::new(),
                stderr: String::new(),
                timed_out: false,
                cancelled: false,
            },
        );
        let root_runner = RootlessPodmanPbsRunner::new(root_backend);
        assert!(matches!(
            root_runner.plan_execution(&valid),
            Err(HpcRuntimeError::PrivilegedOrRootFallbackDenied(_))
        ));
    }

    #[test]
    fn walltime_timeout_and_signal_cancel_trigger_container_cleanup() {
        let valid: PbsPodmanExecSpec = serde_json::from_str(FIX_VALID).unwrap();

        let timeout_backend = ScriptedPodmanBackend::new(
            1000,
            "engineer01",
            PodmanExecOutput {
                exit_code: None,
                stdout: String::new(),
                stderr: String::new(),
                timed_out: true,
                cancelled: false,
            },
        );
        let timeout_runner = RootlessPodmanPbsRunner::new(timeout_backend);
        let err = timeout_runner
            .execute_in_allocation(&valid, &[], Arc::new(AtomicBool::new(false)))
            .unwrap_err();
        assert!(matches!(err, HpcRuntimeError::WalltimeExceeded(1800)));
        assert_eq!(timeout_runner.backend.removed.lock().unwrap().len(), 1);

        let cancel_backend = ScriptedPodmanBackend::new(
            1000,
            "engineer01",
            PodmanExecOutput {
                exit_code: None,
                stdout: String::new(),
                stderr: String::new(),
                timed_out: false,
                cancelled: false,
            },
        );
        let cancel_runner = RootlessPodmanPbsRunner::new(cancel_backend);
        let err_c = cancel_runner
            .execute_in_allocation(&valid, &[], Arc::new(AtomicBool::new(true)))
            .unwrap_err();
        assert!(matches!(err_c, HpcRuntimeError::Cancelled));
        assert_eq!(cancel_runner.backend.removed.lock().unwrap().len(), 1);
    }

    #[test]
    fn preflight_blocks_when_cgroups_v1_or_userns_missing() {
        let mut h1_rep: HostInventoryReport = serde_json::from_str(FIX_H1_DEBIAN_READY).unwrap();
        h1_rep.security_and_cgroups.cgroup_version = CgroupVersion::V1;
        assert!(matches!(
            validate_host_preflight_for_pbs_podman(&h1_rep),
            Err(HpcRuntimeError::PreflightBlocked(_))
        ));
    }

    #[test]
    fn opt_in_scoped_gpu_mpi_rdma_and_scratch_stay_unprivileged() {
        let mut spec: PbsPodmanExecSpec = serde_json::from_str(FIX_VALID).unwrap();
        spec.allocation.allocated_gpus = 2;
        spec.request_gpu = true;
        spec.gpu_device_ids = vec!["nvidia.com/gpu=0".into(), "/dev/dri/renderD128".into()];
        spec.request_mpi = true;
        spec.mpi_hostfile_path = Some("/var/spool/pbs/aux/101.nodefile".into());
        spec.pmix_socket_path = Some("/run/pmix/pmix.sock".into());
        spec.request_rdma = true;
        spec.rdma_devices = vec![
            "/dev/infiniband/uverbs0".into(),
            "/dev/infiniband/rdma_cm".into(),
        ];
        spec.local_scratch_dir = Some("/scratch/local/job-101".into());

        let plan = build_podman_run_plan(&spec, 1000, "engineer01").unwrap();
        assert!(plan.args.contains(&"--device".to_string()));
        assert!(plan.args.contains(&"nvidia.com/gpu=0".to_string()));
        assert!(plan.args.contains(&"/dev/dri/renderD128".to_string()));
        assert!(plan.args.contains(
            &"/var/spool/pbs/aux/101.nodefile:/var/spool/pbs/aux/101.nodefile:ro,Z".to_string()
        ));
        assert!(plan
            .args
            .contains(&"PBS_NODEFILE=/var/spool/pbs/aux/101.nodefile".to_string()));
        assert!(plan
            .args
            .contains(&"/run/pmix/pmix.sock:/run/pmix/pmix.sock:rw,Z".to_string()));
        assert!(plan.args.contains(&"/dev/infiniband/uverbs0".to_string()));
        assert!(plan.args.contains(&"--cap-add=IPC_LOCK".to_string()));
        assert!(plan.args.contains(&"--ulimit=memlock=-1:-1".to_string()));
        assert!(plan
            .args
            .contains(&"TMPDIR=/scratch/local/job-101".to_string()));
        assert!(!plan.args.contains(&"--privileged".to_string()));
    }

    #[test]
    fn rejects_broad_gpu_rdma_selectors_and_unallocated_gpu() {
        let mut spec: PbsPodmanExecSpec = serde_json::from_str(FIX_VALID).unwrap();
        spec.request_gpu = true;
        spec.gpu_device_ids = vec!["nvidia.com/gpu=0".into()];
        spec.allocation.allocated_gpus = 0;
        assert!(matches!(
            build_podman_run_plan(&spec, 1000, "engineer01"),
            Err(HpcRuntimeError::FeatureDisabled(ref f)) if f == "gpu"
        ));

        spec.allocation.allocated_gpus = 1;
        spec.gpu_device_ids = vec!["/dev/nvidia0".into()];
        assert!(matches!(
            build_podman_run_plan(&spec, 1000, "engineer01"),
            Err(HpcRuntimeError::PrivilegedOrRootFallbackDenied(_))
        ));

        spec.request_gpu = false;
        spec.gpu_device_ids.clear();
        spec.request_rdma = true;
        spec.rdma_devices = vec!["/dev/infiniband".into()];
        assert!(matches!(
            build_podman_run_plan(&spec, 1000, "engineer01"),
            Err(HpcRuntimeError::PrivilegedOrRootFallbackDenied(_))
        ));
    }

    #[test]
    fn staging_streaming_log_and_skopeo_prestage_helpers_work() {
        let tmp = std::env::temp_dir().join(format!("cuprum-h4-hpc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let src = tmp.join("input.v");
        let dst = tmp.join("staged/input.v");
        std::fs::write(&src, b"module top; endmodule\n").unwrap();
        let digest = stage_file_with_sha256(&src, &dst).unwrap();
        assert!(digest.starts_with("sha256:"));
        assert_eq!(std::fs::read(&dst).unwrap(), b"module top; endmodule\n");

        let log_file = tmp.join("logs/run.log");
        append_streaming_log_line(&log_file, "line 1").unwrap();
        append_streaming_log_line(&log_file, "line 2").unwrap();
        assert_eq!(
            std::fs::read_to_string(&log_file).unwrap(),
            "line 1\nline 2\n"
        );

        let img = "ghcr.io/cuprum/verilator@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let plan = build_registry_prestage_plan(img, "mirror.hpc.internal:5000").unwrap();
        assert_eq!(plan[0], "skopeo");
        assert_eq!(plan[1], "copy");
        assert_eq!(plan[2], "--preserve-digests");
        assert_eq!(plan[3], format!("docker://{img}"));
        assert_eq!(
            plan[4],
            "docker://mirror.hpc.internal:5000/cuprum/verilator@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
        );
        assert!(build_registry_prestage_plan(
            "ghcr.io/cuprum/verilator:latest",
            "mirror.hpc.internal"
        )
        .is_err());

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
