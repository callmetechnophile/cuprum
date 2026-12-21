//! Authoritative OpenPBS scheduler adapter (`ADR-009`, H2).
//!
//! Invokes `qsub`, `qstat`, `qdel`, `pbsnodes`, and read-only `qmgr` strictly via
//! direct argument vectors (never shell interpolation), preserves the submitting
//! user's unprivileged identity, passes `CUPRUM_IDEMPOTENCY_KEY` for ambiguous
//! submit & restart reconciliation, and never implements a competing scheduler.

use hpc_contracts::{
    AllocationSpec, ContractError, HpcJobState, HpcJobSubmissionSpec, MeasuredQuantity,
    MeasuredResourceVector, QueueSpec, ResourceQuality, SchedulerAdapter, SchedulerCapabilities,
    SchedulerJobId, SchedulerJobRecord, SubmissionIdempotencyKey, VnodeSpec,
};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// Pinned initial OpenPBS release target verified in H2 parser fixtures and single-host lab.
pub const PINNED_OPENPBS_VERSION: &str = "23.06.06";
pub const PINNED_OPENPBS_MAJOR: u32 = 23;
const MAX_OUTPUT_BYTES: usize = 4 * 1024 * 1024;
const DEFAULT_COMMAND_TIMEOUT: Duration = Duration::from_secs(10);

/// Captured output of a bounded OpenPBS CLI invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PbsCommandOutput {
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
}

/// Abstract process runner allowing deterministic fixture-backed tests and live OpenPBS calls.
pub trait PbsCommandRunner: Send + Sync {
    fn run(
        &self,
        bin: &str,
        args: &[String],
        stdin_payload: Option<&[u8]>,
        timeout: Duration,
    ) -> Result<PbsCommandOutput, ContractError>;

    /// Returns the active unprivileged Linux username executing OpenPBS client commands.
    fn current_user(&self) -> Result<String, ContractError>;
}

/// Production runner executing OpenPBS binaries directly with `Command::new(bin).args(args)` (no shell).
#[derive(Debug, Default, Clone)]
pub struct ProcessPbsCommandRunner;

impl PbsCommandRunner for ProcessPbsCommandRunner {
    fn run(
        &self,
        bin: &str,
        args: &[String],
        stdin_payload: Option<&[u8]>,
        timeout: Duration,
    ) -> Result<PbsCommandOutput, ContractError> {
        let mut child = Command::new(bin)
            .args(args)
            .stdin(if stdin_payload.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| ContractError::Scheduler(format!("failed to invoke `{bin}`: {e}")))?;

        if let Some(bytes) = stdin_payload {
            if let Some(mut stdin) = child.stdin.take() {
                stdin.write_all(bytes).map_err(|e| {
                    ContractError::Scheduler(format!("failed writing `{bin}` stdin: {e}"))
                })?;
            }
        }

        let stdout_pipe = child.stdout.take();
        let stderr_pipe = child.stderr.take();
        let out_thread = std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(r) = stdout_pipe {
                let _ = r.take(MAX_OUTPUT_BYTES as u64).read_to_end(&mut buf);
            }
            buf
        });
        let err_thread = std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(r) = stderr_pipe {
                let _ = r.take(MAX_OUTPUT_BYTES as u64).read_to_end(&mut buf);
            }
            buf
        });

        let deadline = Instant::now() + timeout.max(Duration::from_millis(100));
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    let stdout = String::from_utf8_lossy(&out_thread.join().unwrap_or_default())
                        .into_owned();
                    let stderr = String::from_utf8_lossy(&err_thread.join().unwrap_or_default())
                        .into_owned();
                    return Ok(PbsCommandOutput {
                        exit_code: status.code(),
                        stdout,
                        stderr,
                        timed_out: false,
                    });
                }
                Ok(None) => {
                    if Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        let stdout =
                            String::from_utf8_lossy(&out_thread.join().unwrap_or_default())
                                .into_owned();
                        let stderr =
                            String::from_utf8_lossy(&err_thread.join().unwrap_or_default())
                                .into_owned();
                        return Ok(PbsCommandOutput {
                            exit_code: None,
                            stdout,
                            stderr,
                            timed_out: true,
                        });
                    }
                    std::thread::sleep(Duration::from_millis(15));
                }
                Err(e) => {
                    return Err(ContractError::Scheduler(format!(
                        "error waiting for `{bin}`: {e}"
                    )));
                }
            }
        }
    }

    fn current_user(&self) -> Result<String, ContractError> {
        let out = self.run("id", &["-un".to_string()], None, Duration::from_secs(2))?;
        if out.exit_code == Some(0) {
            let user = out.stdout.trim().to_string();
            if !user.is_empty() {
                return Ok(user);
            }
        }
        std::env::var("USER")
            .ok()
            .map(|u| u.trim().to_string())
            .filter(|u| !u.is_empty())
            .ok_or_else(|| {
                ContractError::Scheduler("cannot determine active submitting UNIX identity".into())
            })
    }
}

/// Validates an unprivileged submitting username (rejects empty, `root`, or injection characters).
pub fn validate_submitting_user(user: &str) -> Result<(), ContractError> {
    if user.is_empty() || user.len() > 64 {
        return Err(ContractError::Scheduler(
            "submitting_user must be 1..=64 characters".into(),
        ));
    }
    if user == "root" {
        return Err(ContractError::Scheduler(
            "submitting jobs as privileged identity `root` is forbidden (ADR-009)".into(),
        ));
    }
    if user.starts_with('-')
        || !user
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
    {
        return Err(ContractError::Scheduler(format!(
            "invalid submitting_user identifier `{user}`"
        )));
    }
    Ok(())
}

/// Validates an OpenPBS queue name against flag or shell-metacharacter injection.
pub fn validate_queue_name(queue: &str) -> Result<(), ContractError> {
    if queue.is_empty() || queue.len() > 64 || queue.starts_with('-') {
        return Err(ContractError::Scheduler(format!(
            "invalid OpenPBS queue name `{queue}`"
        )));
    }
    if !queue
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
    {
        return Err(ContractError::Scheduler(format!(
            "unsafe characters in OpenPBS queue name `{queue}`"
        )));
    }
    Ok(())
}

/// Validates an opaque OpenPBS job ID (`<seq>.<server>` or `<seq>[].<server>`).
pub fn validate_pbs_job_id(raw: &str) -> Result<(), ContractError> {
    if raw.is_empty() || raw.len() > 128 || raw.starts_with('-') {
        return Err(ContractError::Scheduler(format!(
            "invalid OpenPBS job ID `{raw}`"
        )));
    }
    if !raw
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'[' | b']'))
    {
        return Err(ContractError::Scheduler(format!(
            "unsafe characters in OpenPBS job ID `{raw}`"
        )));
    }
    Ok(())
}

/// Read-only `qmgr` target selector (`ADR-009`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QmgrPrintTarget {
    Server,
    Queue(String),
    Nodes,
}

/// Builds safe read-only `qmgr` argument vectors (`-c "print ..."`).
pub fn build_qmgr_readonly_args(target: &QmgrPrintTarget) -> Result<Vec<String>, ContractError> {
    let subcmd = match target {
        QmgrPrintTarget::Server => "print server".to_string(),
        QmgrPrintTarget::Queue(q) => {
            validate_queue_name(q)?;
            format!("print queue {q}")
        }
        QmgrPrintTarget::Nodes => "print node @default".to_string(),
    };
    Ok(vec!["-c".to_string(), subcmd])
}

/// Parses read-only `qmgr -c "print server"` output into key/value attributes.
pub fn parse_qmgr_server_attributes(raw: &str) -> BTreeMap<String, String> {
    let mut attrs = BTreeMap::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("set server ") {
            if let Some((k, v)) = rest.split_once('=') {
                attrs.insert(k.trim().to_string(), v.trim().to_string());
            }
        }
    }
    attrs
}

/// Builds deterministic `qsub` argument vector + POSIX job script piped on stdin (no shell flags).
pub fn build_qsub_invocation(
    spec: &HpcJobSubmissionSpec,
) -> Result<(Vec<String>, String), ContractError> {
    validate_submitting_user(&spec.submitting_user)?;
    validate_queue_name(&spec.queue)?;
    spec.requested_resources.validate()?;
    if spec.walltime_secs == 0 {
        return Err(ContractError::Scheduler(
            "walltime_secs must be >= 1".into(),
        ));
    }

    let safe_name = format!(
        "cuprum_{}",
        spec.workload_id
            .to_string()
            .chars()
            .take(8)
            .collect::<String>()
    );
    let mem_mb = spec
        .requested_resources
        .memory_bytes
        .div_ceil(1024 * 1024)
        .max(1);
    let mut select_clause = format!(
        "select=1:ncpus={}:mem={}mb",
        spec.requested_resources.cpu_cores, mem_mb
    );
    if spec.requested_resources.gpu_count > 0 {
        select_clause.push_str(&format!(":ngpus={}", spec.requested_resources.gpu_count));
    }
    let hh = spec.walltime_secs / 3600;
    let mm = (spec.walltime_secs % 3600) / 60;
    let ss = spec.walltime_secs % 60;
    let walltime_clause = format!("walltime={hh:02}:{mm:02}:{ss:02}");

    let env_vars = format!(
        "CUPRUM_IDEMPOTENCY_KEY={},CUPRUM_WORKLOAD_ID={}",
        spec.idempotency_key.as_str(),
        spec.workload_id
    );

    let args = vec![
        "-N".to_string(),
        safe_name,
        "-q".to_string(),
        spec.queue.clone(),
        "-l".to_string(),
        select_clause,
        "-l".to_string(),
        walltime_clause,
        "-v".to_string(),
        env_vars,
    ];

    // Minimal placeholder job body for H2 lab lifecycle validation; H4 replaces this
    // inside-allocation payload with rootless Podman execution using the pinned digest.
    let script = format!(
        "#!/bin/sh\n# CUPRUM_WORKLOAD_ID={}\n# CUPRUM_IMAGE_DIGEST={}\nexit 0\n",
        spec.workload_id, spec.image_digest
    );

    Ok((args, script))
}

/// Parses `qstat --version` stdout (e.g. `pbs_version = 23.06.06`).
pub fn parse_qstat_version(raw: &str) -> Result<String, ContractError> {
    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("pbs_version") {
            let ver = rest.trim_start_matches([' ', '=']).trim();
            if !ver.is_empty() {
                return Ok(ver.to_string());
            }
        }
    }
    Err(ContractError::Scheduler(format!(
        "unrecognized `qstat --version` output: `{}`",
        raw.trim()
    )))
}

fn parse_walltime_hms(raw: &str) -> Option<u64> {
    let parts: Vec<&str> = raw.trim().split(':').collect();
    if parts.len() != 3 {
        return None;
    }
    let h: u64 = parts[0].parse().ok()?;
    let m: u64 = parts[1].parse().ok()?;
    let s: u64 = parts[2].parse().ok()?;
    Some(h.saturating_mul(3600) + m.saturating_mul(60) + s)
}

fn parse_pbs_memory_bytes(val: &Value) -> Option<u64> {
    if let Some(n) = val.as_u64() {
        return Some(n);
    }
    let raw = val.as_str()?.trim().to_ascii_lowercase();
    let units: &[(&str, u64)] = &[
        ("tb", 1024 * 1024 * 1024 * 1024),
        ("gb", 1024 * 1024 * 1024),
        ("mb", 1024 * 1024),
        ("kb", 1024),
        ("b", 1),
    ];
    for (suffix, mult) in units {
        if let Some(num_str) = raw.strip_suffix(suffix) {
            if let Ok(num) = num_str.trim().parse::<u64>() {
                return Some(num.saturating_mul(*mult));
            }
        }
    }
    raw.parse::<u64>().ok()
}

fn json_bool_str(val: Option<&Value>) -> bool {
    match val {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => s.trim().eq_ignore_ascii_case("true"),
        _ => false,
    }
}

/// Parses `qstat -Q -F json` output into H0 `QueueSpec` records.
pub fn parse_qstat_queues_json(raw: &str) -> Result<Vec<QueueSpec>, ContractError> {
    let root: Value = serde_json::from_str(raw)
        .map_err(|e| ContractError::Scheduler(format!("invalid `qstat -Q -F json`: {e}")))?;
    let Some(queue_val) = root.get("Queue") else {
        return Ok(Vec::new());
    };
    let queue_map = queue_val.as_object().ok_or_else(|| {
        ContractError::Scheduler("`qstat -Q -F json` field `Queue` must be an object".into())
    })?;

    let mut out = Vec::with_capacity(queue_map.len());
    for (name, attrs) in queue_map {
        let obj = attrs.as_object().ok_or_else(|| {
            ContractError::Scheduler(format!("queue `{name}` entry must be a JSON object"))
        })?;
        let max_wall = obj
            .get("resources_max.walltime")
            .and_then(Value::as_str)
            .and_then(parse_walltime_hms)
            .unwrap_or(86_400)
            .max(60);
        out.push(QueueSpec {
            name: name.clone(),
            enabled: json_bool_str(obj.get("enabled")),
            started: json_bool_str(obj.get("started")),
            max_walltime_secs: max_wall,
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

/// Parses `pbsnodes -a -F json` into deterministic `VnodeSpec` records.
pub fn parse_pbsnodes_json(raw: &str) -> Result<Vec<VnodeSpec>, ContractError> {
    let root: Value = serde_json::from_str(raw)
        .map_err(|e| ContractError::Scheduler(format!("invalid `pbsnodes -a -F json`: {e}")))?;
    let Some(nodes_val) = root.get("nodes") else {
        return Ok(Vec::new());
    };
    let nodes_map = nodes_val.as_object().ok_or_else(|| {
        ContractError::Scheduler("`pbsnodes -a -F json` field `nodes` must be an object".into())
    })?;

    let mut out = Vec::with_capacity(nodes_map.len());
    for (vnode_name, entry) in nodes_map {
        let obj = entry.as_object().ok_or_else(|| {
            ContractError::Scheduler(format!("vnode `{vnode_name}` entry must be a JSON object"))
        })?;
        let res_avail = obj.get("resources_available").and_then(Value::as_object);
        let cpus = res_avail
            .and_then(|r| r.get("ncpus"))
            .and_then(Value::as_u64)
            .or_else(|| obj.get("pcpus").and_then(Value::as_u64))
            .unwrap_or(0) as u32;
        if cpus == 0 {
            return Err(ContractError::Scheduler(format!(
                "vnode `{vnode_name}` missing non-zero CPU count"
            )));
        }
        let mem_bytes = res_avail
            .and_then(|r| r.get("mem"))
            .and_then(parse_pbs_memory_bytes)
            .unwrap_or(0);
        let memory_mb = mem_bytes / (1024 * 1024);
        if memory_mb < 256 {
            return Err(ContractError::Scheduler(format!(
                "vnode `{vnode_name}` memory ({memory_mb} MiB) unreadable or below minimum"
            )));
        }
        let gpus = res_avail
            .and_then(|r| r.get("ngpus"))
            .and_then(Value::as_u64)
            .unwrap_or(0) as u32;
        out.push(VnodeSpec {
            name: vnode_name.clone(),
            node_id: deterministic_uuid("vnode", vnode_name),
            cpus,
            memory_mb,
            gpus,
            gpu_labels: None,
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

fn deterministic_uuid(namespace: &str, value: &str) -> Uuid {
    fn fnv64(offset: u64, parts: &[&[u8]]) -> u64 {
        let mut h = offset;
        for part in parts {
            for &b in *part {
                h ^= u64::from(b);
                h = h.wrapping_mul(0x0000_0100_0000_01b3);
            }
            h ^= 0xff;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        h
    }
    let hi = fnv64(
        0xcbf2_9ce4_8422_2325,
        &[namespace.as_bytes(), value.as_bytes()],
    );
    let lo = fnv64(
        0xaf63_bd4c_8601_b7df,
        &[value.as_bytes(), namespace.as_bytes()],
    );
    let mut bytes = [0u8; 16];
    bytes[..8].copy_from_slice(&hi.to_be_bytes());
    bytes[8..].copy_from_slice(&lo.to_be_bytes());
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Uuid::from_bytes(bytes)
}

/// Maps OpenPBS `job_state` + `Exit_status` + `comment` to normalized 11-state `HpcJobState`.
#[must_use]
pub fn map_pbs_job_state(
    raw_state: &str,
    exit_status: Option<i64>,
    comment: Option<&str>,
) -> HpcJobState {
    match raw_state.trim() {
        "Q" | "H" | "W" | "S" => HpcJobState::Pending,
        "T" => HpcJobState::Configuring,
        "R" | "B" => HpcJobState::Running,
        "E" => HpcJobState::Completing,
        "F" | "X" => {
            let comment_lc = comment.unwrap_or("").to_ascii_lowercase();
            if comment_lc.contains("deleted") || comment_lc.contains("cancel") {
                HpcJobState::Cancelled
            } else if comment_lc.contains("node failure")
                || comment_lc.contains("node failed")
                || comment_lc.contains("mom lost")
            {
                HpcJobState::NodeFailed
            } else if comment_lc.contains("walltime")
                && (comment_lc.contains("exceeded") || comment_lc.contains("killed"))
            {
                HpcJobState::Timeout
            } else if exit_status == Some(0) {
                HpcJobState::Completed
            } else if exit_status.is_some() {
                HpcJobState::Failed
            } else {
                HpcJobState::Unknown
            }
        }
        _ => HpcJobState::Unknown,
    }
}

/// Structured parsed OpenPBS job record extracted from `qstat -f -F json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedPbsJob {
    pub pbs_job_id: String,
    pub owner_user: String,
    pub raw_state: String,
    pub normalized_state: HpcJobState,
    pub queue: Option<String>,
    pub idempotency_key: Option<String>,
    pub exec_vnodes: Vec<String>,
    pub allocated_ncpus: Option<u64>,
    pub allocated_mem_bytes: Option<u64>,
    pub allocated_ngpus: Option<u64>,
    pub measured_at: Option<Timestamp>,
}

impl ParsedPbsJob {
    #[must_use]
    pub fn to_contract_record(&self) -> SchedulerJobRecord {
        SchedulerJobRecord {
            pbs_job_id: Some(self.pbs_job_id.clone()),
            raw_pbs_state: Some(self.raw_state.clone()),
            normalized_state: self.normalized_state,
        }
    }
}

fn parse_exec_vnodes(raw: &str) -> Vec<String> {
    let mut nodes = BTreeSet::new();
    for chunk in raw.split('+') {
        let inner = chunk.trim().trim_start_matches('(').trim_end_matches(')');
        if let Some(name) = inner.split(':').next() {
            let trimmed = name.trim();
            if !trimmed.is_empty() {
                nodes.insert(trimmed.to_string());
            }
        }
    }
    nodes.into_iter().collect()
}

/// Parses `qstat -f -F json [-x]` output cleanly, rejecting corrupt schemas fail-closed.
pub fn parse_qstat_jobs_json(raw: &str) -> Result<Vec<ParsedPbsJob>, ContractError> {
    let root: Value = serde_json::from_str(raw)
        .map_err(|e| ContractError::Scheduler(format!("invalid `qstat -f -F json`: {e}")))?;
    let measured_at = root
        .get("timestamp")
        .and_then(Value::as_i64)
        .and_then(|ts| Timestamp::from_second(ts).ok());

    let Some(jobs_val) = root.get("Jobs") else {
        return Ok(Vec::new());
    };
    let jobs_map = jobs_val.as_object().ok_or_else(|| {
        ContractError::Scheduler("`qstat -f -F json` field `Jobs` must be an object".into())
    })?;

    let mut out = Vec::with_capacity(jobs_map.len());
    for (job_id, entry) in jobs_map {
        let obj = entry.as_object().ok_or_else(|| {
            ContractError::Scheduler(format!("job `{job_id}` entry must be a JSON object"))
        })?;
        let owner_raw = obj
            .get("Job_Owner")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                ContractError::Scheduler(format!("job `{job_id}` missing `Job_Owner`"))
            })?;
        let owner_user = owner_raw.split('@').next().unwrap_or(owner_raw).to_string();
        let raw_state = obj
            .get("job_state")
            .and_then(Value::as_str)
            .ok_or_else(|| ContractError::Scheduler(format!("job `{job_id}` missing `job_state`")))?
            .to_string();
        let exit_status = obj.get("Exit_status").and_then(Value::as_i64);
        let comment = obj.get("comment").and_then(Value::as_str);
        let normalized_state = map_pbs_job_state(&raw_state, exit_status, comment);

        let idempotency_key = obj
            .get("Variable_List")
            .and_then(Value::as_object)
            .and_then(|v| v.get("CUPRUM_IDEMPOTENCY_KEY"))
            .and_then(Value::as_str)
            .map(ToString::to_string);

        let exec_vnodes = obj
            .get("exec_vnode")
            .and_then(Value::as_str)
            .map(parse_exec_vnodes)
            .unwrap_or_default();

        let res_list = obj.get("Resource_List").and_then(Value::as_object);
        let allocated_ncpus = res_list
            .and_then(|r| r.get("ncpus"))
            .and_then(Value::as_u64);
        let allocated_mem_bytes = res_list
            .and_then(|r| r.get("mem"))
            .and_then(parse_pbs_memory_bytes);
        let allocated_ngpus = res_list
            .and_then(|r| r.get("ngpus"))
            .and_then(Value::as_u64);

        out.push(ParsedPbsJob {
            pbs_job_id: job_id.clone(),
            owner_user,
            raw_state,
            normalized_state,
            queue: obj
                .get("queue")
                .and_then(Value::as_str)
                .map(ToString::to_string),
            idempotency_key,
            exec_vnodes,
            allocated_ncpus,
            allocated_mem_bytes,
            allocated_ngpus,
            measured_at,
        });
    }
    out.sort_by(|a, b| a.pbs_job_id.cmp(&b.pbs_job_id));
    Ok(out)
}

/// Configuration for the authoritative OpenPBS adapter.
#[derive(Debug, Clone)]
pub struct OpenPbsAdapterConfig {
    pub command_timeout: Duration,
    pub enforce_user_match: bool,
}

impl Default for OpenPbsAdapterConfig {
    fn default() -> Self {
        Self {
            command_timeout: DEFAULT_COMMAND_TIMEOUT,
            enforce_user_match: true,
        }
    }
}

/// Concrete `SchedulerAdapter` driving OpenPBS CLI tools via safe arg vectors.
pub struct OpenPbsAdapter<R: PbsCommandRunner = ProcessPbsCommandRunner> {
    runner: R,
    config: OpenPbsAdapterConfig,
}

impl OpenPbsAdapter<ProcessPbsCommandRunner> {
    #[must_use]
    pub fn system_default() -> Self {
        Self::new(ProcessPbsCommandRunner, OpenPbsAdapterConfig::default())
    }
}

impl<R: PbsCommandRunner> OpenPbsAdapter<R> {
    #[must_use]
    pub fn new(runner: R, config: OpenPbsAdapterConfig) -> Self {
        Self { runner, config }
    }

    fn run_checked(&self, bin: &str, args: &[String]) -> Result<PbsCommandOutput, ContractError> {
        let out = self
            .runner
            .run(bin, args, None, self.config.command_timeout)?;
        if out.timed_out {
            return Err(ContractError::Scheduler(format!(
                "`{bin}` timed out after {:?}",
                self.config.command_timeout
            )));
        }
        if out.exit_code != Some(0) {
            return Err(ContractError::Scheduler(format!(
                "`{bin}` exited with {:?}: {}",
                out.exit_code,
                out.stderr.trim()
            )));
        }
        Ok(out)
    }

    /// Runs read-only `qmgr -c "print ..."` safely.
    pub fn inspect_qmgr_readonly(
        &self,
        target: &QmgrPrintTarget,
    ) -> Result<BTreeMap<String, String>, ContractError> {
        let args = build_qmgr_readonly_args(target)?;
        let out = self.run_checked("qmgr", &args)?;
        Ok(parse_qmgr_server_attributes(&out.stdout))
    }

    fn query_all_jobs_parsed(&self) -> Result<Vec<ParsedPbsJob>, ContractError> {
        let out = self.run_checked(
            "qstat",
            &[
                "-f".to_string(),
                "-F".to_string(),
                "json".to_string(),
                "-x".to_string(),
            ],
        )?;
        parse_qstat_jobs_json(&out.stdout)
    }

    /// Inspects a multi-node OpenPBS cluster (`pbsnodes`, queues, `qmgr print server`) read-only.
    pub fn check_multinode_cluster(
        &self,
        min_execution_nodes: usize,
    ) -> Result<ClusterHealthReport, ContractError> {
        let nodes_out = self.run_checked(
            "pbsnodes",
            &["-a".to_string(), "-F".to_string(), "json".to_string()],
        )?;
        let nodes = parse_pbsnodes_status_json(&nodes_out.stdout)?;
        let queues = self.list_partitions_or_queues()?;
        let server_attrs = self.inspect_qmgr_readonly(&QmgrPrintTarget::Server)?;

        let scheduling_enabled = server_attrs
            .get("scheduling")
            .is_some_and(|v| v.eq_ignore_ascii_case("true"));
        let accounting_history_enabled = server_attrs
            .get("job_history_enable")
            .is_some_and(|v| v.eq_ignore_ascii_case("true"));

        let healthy_nodes: Vec<&MultinodeNodeStatus> = nodes.iter().filter(|n| n.healthy).collect();
        let down_nodes: Vec<String> = nodes
            .iter()
            .filter(|n| !n.healthy)
            .map(|n| n.name.clone())
            .collect();
        let active_queue_present = queues.iter().any(|q| q.enabled && q.started);

        let mut diagnostics = Vec::new();
        if healthy_nodes.len() < min_execution_nodes {
            diagnostics.push(format!(
                "Only {} healthy execution MOM(s) available; minimum required is {}",
                healthy_nodes.len(),
                min_execution_nodes
            ));
        }
        if !down_nodes.is_empty() {
            diagnostics.push(format!(
                "Unhealthy/unreachable execution node(s): {}",
                down_nodes.join(", ")
            ));
        }
        if !scheduling_enabled {
            diagnostics.push("OpenPBS `scheduling` attribute is not True".to_string());
        }
        if !accounting_history_enabled {
            diagnostics.push(
                "OpenPBS `job_history_enable` is not True; post-completion reconciliation will miss finished jobs".to_string(),
            );
        }
        if !active_queue_present {
            diagnostics.push("No enabled and started OpenPBS queue found".to_string());
        }

        let status = if !scheduling_enabled || !active_queue_present || nodes.is_empty() {
            ClusterCheckStatus::Blocked
        } else if !down_nodes.is_empty()
            || healthy_nodes.len() < min_execution_nodes
            || !accounting_history_enabled
        {
            ClusterCheckStatus::Degraded
        } else {
            ClusterCheckStatus::Healthy
        };

        Ok(ClusterHealthReport {
            authoritative_scheduler: "openpbs".to_string(),
            cuprum_placement_override: false,
            status,
            min_execution_nodes,
            healthy_node_count: healthy_nodes.len(),
            total_node_count: nodes.len(),
            scheduling_enabled,
            accounting_history_enabled,
            nodes,
            diagnostics,
        })
    }

    /// Reconciles OpenPBS jobs (`qstat -x`) against current MOM health (`pbsnodes`) to detect node loss & stale states.
    pub fn reconcile_cluster_state(
        &self,
        known_keys: &[SubmissionIdempotencyKey],
    ) -> Result<ClusterReconciliationReport, ContractError> {
        let jobs = self.query_all_jobs_parsed()?;
        let nodes_out = self.run_checked(
            "pbsnodes",
            &["-a".to_string(), "-F".to_string(), "json".to_string()],
        )?;
        let nodes = parse_pbsnodes_status_json(&nodes_out.stdout)?;
        let unhealthy_map: BTreeMap<String, NodeRuntimeState> = nodes
            .iter()
            .filter(|n| !n.healthy)
            .map(|n| (n.name.clone(), n.state))
            .collect();

        let key_filter: Option<BTreeSet<&str>> = if known_keys.is_empty() {
            None
        } else {
            Some(
                known_keys
                    .iter()
                    .map(SubmissionIdempotencyKey::as_str)
                    .collect(),
            )
        };

        let mut findings = Vec::new();
        for job in jobs {
            if let Some(ref wanted) = key_filter {
                let matches = job
                    .idempotency_key
                    .as_deref()
                    .is_some_and(|k| wanted.contains(k));
                if !matches {
                    continue;
                }
            }
            let failed_vnodes: Vec<String> = job
                .exec_vnodes
                .iter()
                .filter(|v| unhealthy_map.contains_key(*v))
                .cloned()
                .collect();

            let (reconciled_state, stale_node_loss, reason) =
                if !job.normalized_state.is_terminal() && !failed_vnodes.is_empty() {
                    (
                        HpcJobState::NodeFailed,
                        true,
                        Some(format!(
                            "Assigned execution node(s) degraded/lost while job in state `{}`: {}",
                            job.normalized_state,
                            failed_vnodes.join(", ")
                        )),
                    )
                } else {
                    (job.normalized_state, false, None)
                };

            findings.push(ReconciledJobFinding {
                pbs_job_id: job.pbs_job_id,
                idempotency_key: job.idempotency_key,
                raw_pbs_state: job.raw_state,
                reported_state: job.normalized_state,
                reconciled_state,
                assigned_vnodes: job.exec_vnodes,
                stale_node_loss,
                reason,
            });
        }

        Ok(ClusterReconciliationReport {
            authoritative_scheduler: "openpbs".to_string(),
            nodes,
            jobs: findings,
        })
    }
}

/// Multi-node MOM runtime state derived from `pbsnodes -a -F json` (`H3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeRuntimeState {
    Free,
    JobBusy,
    Offline,
    Down,
    StaleUnknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MultinodeNodeStatus {
    pub name: String,
    pub mom_host: Option<String>,
    pub state: NodeRuntimeState,
    pub raw_state: String,
    pub healthy: bool,
    pub cpus_available: u32,
    pub cpus_assigned: u32,
    pub memory_mb_available: u64,
    pub memory_mb_assigned: u64,
    pub jobs: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClusterCheckStatus {
    Healthy,
    Degraded,
    Blocked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClusterHealthReport {
    pub authoritative_scheduler: String,
    pub cuprum_placement_override: bool,
    pub status: ClusterCheckStatus,
    pub min_execution_nodes: usize,
    pub healthy_node_count: usize,
    pub total_node_count: usize,
    pub scheduling_enabled: bool,
    pub accounting_history_enabled: bool,
    pub nodes: Vec<MultinodeNodeStatus>,
    pub diagnostics: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReconciledJobFinding {
    pub pbs_job_id: String,
    pub idempotency_key: Option<String>,
    pub raw_pbs_state: String,
    pub reported_state: HpcJobState,
    pub reconciled_state: HpcJobState,
    pub assigned_vnodes: Vec<String>,
    pub stale_node_loss: bool,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClusterReconciliationReport {
    pub authoritative_scheduler: String,
    pub nodes: Vec<MultinodeNodeStatus>,
    pub jobs: Vec<ReconciledJobFinding>,
}

/// Parses multi-node `pbsnodes -a -F json` output into rich MOM runtime statuses (`H3`).
pub fn parse_pbsnodes_status_json(raw: &str) -> Result<Vec<MultinodeNodeStatus>, ContractError> {
    let root: Value = serde_json::from_str(raw)
        .map_err(|e| ContractError::Scheduler(format!("invalid `pbsnodes -a -F json`: {e}")))?;
    let Some(nodes_val) = root.get("nodes") else {
        return Ok(Vec::new());
    };
    let nodes_map = nodes_val.as_object().ok_or_else(|| {
        ContractError::Scheduler("`pbsnodes -a -F json` field `nodes` must be an object".into())
    })?;

    let mut out = Vec::with_capacity(nodes_map.len());
    for (vnode_name, entry) in nodes_map {
        let obj = entry.as_object().ok_or_else(|| {
            ContractError::Scheduler(format!("vnode `{vnode_name}` entry must be a JSON object"))
        })?;
        let raw_state = obj
            .get("state")
            .and_then(Value::as_str)
            .unwrap_or("state-unknown")
            .to_string();
        let lower_state = raw_state.to_ascii_lowercase();
        let state = if lower_state.contains("down") {
            NodeRuntimeState::Down
        } else if lower_state.contains("offline") {
            NodeRuntimeState::Offline
        } else if lower_state.contains("unknown") {
            NodeRuntimeState::StaleUnknown
        } else if lower_state.contains("job-busy") || lower_state.contains("job-exclusive") {
            NodeRuntimeState::JobBusy
        } else if lower_state.contains("free") {
            NodeRuntimeState::Free
        } else {
            NodeRuntimeState::StaleUnknown
        };
        let healthy = matches!(state, NodeRuntimeState::Free | NodeRuntimeState::JobBusy);

        let res_avail = obj.get("resources_available").and_then(Value::as_object);
        let res_assigned = obj.get("resources_assigned").and_then(Value::as_object);

        let cpus_available = res_avail
            .and_then(|r| r.get("ncpus"))
            .and_then(Value::as_u64)
            .or_else(|| obj.get("pcpus").and_then(Value::as_u64))
            .unwrap_or(0) as u32;
        let cpus_assigned = res_assigned
            .and_then(|r| r.get("ncpus"))
            .and_then(Value::as_u64)
            .unwrap_or(0) as u32;

        let memory_mb_available = res_avail
            .and_then(|r| r.get("mem"))
            .and_then(parse_pbs_memory_bytes)
            .unwrap_or(0)
            / (1024 * 1024);
        let memory_mb_assigned = res_assigned
            .and_then(|r| r.get("mem"))
            .and_then(parse_pbs_memory_bytes)
            .unwrap_or(0)
            / (1024 * 1024);

        let jobs = obj
            .get("jobs")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(ToString::to_string)
                    .collect()
            })
            .unwrap_or_default();

        out.push(MultinodeNodeStatus {
            name: vnode_name.clone(),
            mom_host: obj
                .get("Mom")
                .and_then(Value::as_str)
                .map(ToString::to_string),
            state,
            raw_state,
            healthy,
            cpus_available,
            cpus_assigned,
            memory_mb_available,
            memory_mb_assigned,
            jobs,
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

/// Parses `qmgr -c "print node @default"` output cleanly into per-node attribute maps (`H3`).
pub fn parse_qmgr_nodes_attributes(raw: &str) -> BTreeMap<String, BTreeMap<String, String>> {
    let mut nodes: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("create node ") {
            let name = rest.trim();
            if !name.is_empty() {
                nodes.entry(name.to_string()).or_default();
            }
        } else if let Some(rest) = trimmed.strip_prefix("set node ") {
            if let Some((left, val)) = rest.split_once('=') {
                let mut parts = left.split_whitespace();
                if let (Some(node_name), Some(attr)) = (parts.next(), parts.next()) {
                    nodes
                        .entry(node_name.to_string())
                        .or_default()
                        .insert(attr.to_string(), val.trim().to_string());
                }
            }
        }
    }
    nodes
}

impl<R: PbsCommandRunner> SchedulerAdapter for OpenPbsAdapter<R> {
    fn discover_capabilities(&self) -> Result<SchedulerCapabilities, ContractError> {
        let out = self.run_checked("qstat", &["--version".to_string()])?;
        let version = parse_qstat_version(&out.stdout)?;
        let major: u32 = version
            .split('.')
            .next()
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| {
                ContractError::Scheduler(format!("cannot parse OpenPBS major version `{version}`"))
            })?;
        if major != PINNED_OPENPBS_MAJOR {
            return Err(ContractError::Scheduler(format!(
                "unsupported OpenPBS major version {major} (pinned {PINNED_OPENPBS_VERSION})"
            )));
        }
        Ok(SchedulerCapabilities {
            scheduler_type: "openpbs".to_string(),
            version,
            supports_per_user_submission: true,
            supports_gpu_resources: true,
        })
    }

    fn list_partitions_or_queues(&self) -> Result<Vec<QueueSpec>, ContractError> {
        let out = self.run_checked(
            "qstat",
            &["-Q".to_string(), "-F".to_string(), "json".to_string()],
        )?;
        parse_qstat_queues_json(&out.stdout)
    }

    fn list_nodes(&self) -> Result<Vec<VnodeSpec>, ContractError> {
        let out = self.run_checked(
            "pbsnodes",
            &["-a".to_string(), "-F".to_string(), "json".to_string()],
        )?;
        parse_pbsnodes_json(&out.stdout)
    }

    fn submit_job(&self, spec: &HpcJobSubmissionSpec) -> Result<SchedulerJobRecord, ContractError> {
        validate_submitting_user(&spec.submitting_user)?;
        if self.config.enforce_user_match {
            let active = self.runner.current_user()?;
            if active != spec.submitting_user {
                return Err(ContractError::Scheduler(format!(
                    "per-user identity mismatch: requested `{}`, active process user is `{active}` (no shared privileged submission identity)",
                    spec.submitting_user
                )));
            }
        }

        // First check idempotency key in OpenPBS to avoid duplicate submission after controller/client retry.
        if let Ok(existing) = self.reconcile(std::slice::from_ref(&spec.idempotency_key)) {
            if let Some(found) = existing.into_iter().next() {
                return Ok(found);
            }
        }

        let (args, script) = build_qsub_invocation(spec)?;
        let out = self.runner.run(
            "qsub",
            &args,
            Some(script.as_bytes()),
            self.config.command_timeout,
        )?;

        if !out.timed_out && out.exit_code == Some(0) {
            let job_id = out.stdout.trim().to_string();
            validate_pbs_job_id(&job_id)?;
            return Ok(SchedulerJobRecord {
                pbs_job_id: Some(job_id),
                raw_pbs_state: Some("Q".to_string()),
                normalized_state: HpcJobState::Pending,
            });
        }

        // Ambiguous-submit recovery: inspect OpenPBS for CUPRUM_IDEMPOTENCY_KEY before failing.
        if let Ok(recovered) = self.reconcile(std::slice::from_ref(&spec.idempotency_key)) {
            if let Some(found) = recovered.into_iter().next() {
                return Ok(found);
            }
        }

        if out.timed_out {
            Err(ContractError::Scheduler(
                "`qsub` timed out and job was not found by idempotency reconciliation".into(),
            ))
        } else {
            Err(ContractError::Scheduler(format!(
                "`qsub` failed ({:?}): {}",
                out.exit_code,
                out.stderr.trim()
            )))
        }
    }

    fn get_job(&self, job_id: &SchedulerJobId) -> Result<SchedulerJobRecord, ContractError> {
        validate_pbs_job_id(&job_id.0)?;
        let out = self.run_checked(
            "qstat",
            &[
                "-f".to_string(),
                "-F".to_string(),
                "json".to_string(),
                "-x".to_string(),
                job_id.0.clone(),
            ],
        )?;
        let parsed = parse_qstat_jobs_json(&out.stdout)?;
        parsed
            .into_iter()
            .find(|j| j.pbs_job_id == job_id.0)
            .map(|j| j.to_contract_record())
            .ok_or_else(|| {
                ContractError::Scheduler(format!("job `{}` not returned by qstat", job_id.0))
            })
    }

    fn list_jobs(
        &self,
        submitting_user: Option<&str>,
    ) -> Result<Vec<SchedulerJobRecord>, ContractError> {
        if let Some(u) = submitting_user {
            validate_submitting_user(u)?;
        }
        let jobs = self.query_all_jobs_parsed()?;
        Ok(jobs
            .into_iter()
            .filter(|j| submitting_user.is_none_or(|u| j.owner_user == u))
            .map(|j| j.to_contract_record())
            .collect())
    }

    fn cancel_job(
        &self,
        job_id: &SchedulerJobId,
        requesting_user: &str,
    ) -> Result<SchedulerJobRecord, ContractError> {
        validate_pbs_job_id(&job_id.0)?;
        validate_submitting_user(requesting_user)?;
        let out = self.run_checked(
            "qstat",
            &[
                "-f".to_string(),
                "-F".to_string(),
                "json".to_string(),
                job_id.0.clone(),
            ],
        )?;
        let parsed = parse_qstat_jobs_json(&out.stdout)?;
        let job = parsed
            .into_iter()
            .find(|j| j.pbs_job_id == job_id.0)
            .ok_or_else(|| ContractError::Scheduler(format!("job `{}` not found", job_id.0)))?;

        if job.owner_user != requesting_user {
            return Err(ContractError::Scheduler(format!(
                "user `{requesting_user}` is not authorized to cancel job `{}` owned by `{}`",
                job_id.0, job.owner_user
            )));
        }

        let _ = self.run_checked("qdel", &["--".to_string(), job_id.0.clone()])?;
        Ok(SchedulerJobRecord {
            pbs_job_id: Some(job_id.0.clone()),
            raw_pbs_state: Some("F".to_string()),
            normalized_state: HpcJobState::Cancelled,
        })
    }

    fn get_allocation(
        &self,
        job_id: &SchedulerJobId,
    ) -> Result<Option<AllocationSpec>, ContractError> {
        validate_pbs_job_id(&job_id.0)?;
        let out = self.run_checked(
            "qstat",
            &[
                "-f".to_string(),
                "-F".to_string(),
                "json".to_string(),
                "-x".to_string(),
                job_id.0.clone(),
            ],
        )?;
        let parsed = parse_qstat_jobs_json(&out.stdout)?;
        let Some(job) = parsed.into_iter().find(|j| j.pbs_job_id == job_id.0) else {
            return Ok(None);
        };
        if job.exec_vnodes.is_empty() {
            return Ok(None);
        }

        let qty = |val: Option<u64>, unit: &str| match val {
            Some(v) => MeasuredQuantity {
                value: Some(v),
                quality: ResourceQuality::SchedulerConfirmed,
                unit: unit.to_string(),
                measured_at: job.measured_at,
                source: Some("openpbs".to_string()),
            },
            None => MeasuredQuantity::unknown(unit),
        };

        Ok(Some(AllocationSpec {
            allocation_id: deterministic_uuid("allocation", &job.pbs_job_id),
            pbs_job_id: job.pbs_job_id,
            assigned_vnodes: job.exec_vnodes,
            allocated_resources: MeasuredResourceVector {
                cpu_cores: qty(job.allocated_ncpus, "cores"),
                memory_bytes: qty(job.allocated_mem_bytes, "bytes"),
                gpu_count: qty(job.allocated_ngpus, "devices"),
            },
        }))
    }

    fn reconcile(
        &self,
        known_keys: &[SubmissionIdempotencyKey],
    ) -> Result<Vec<SchedulerJobRecord>, ContractError> {
        if known_keys.is_empty() {
            return Ok(Vec::new());
        }
        let key_set: BTreeSet<&str> = known_keys
            .iter()
            .map(SubmissionIdempotencyKey::as_str)
            .collect();
        let jobs = self.query_all_jobs_parsed()?;
        Ok(jobs
            .into_iter()
            .filter(|j| {
                j.idempotency_key
                    .as_deref()
                    .is_some_and(|k| key_set.contains(k))
            })
            .map(|j| j.to_contract_record())
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hpc_contracts::ResourceVector;
    use std::collections::VecDeque;
    use std::sync::Mutex;

    const FIX_VERSION: &str =
        include_str!("../../../../../tests/fixtures/hpc/h2/qstat_version.txt");
    const FIX_QUEUES: &str = include_str!("../../../../../tests/fixtures/hpc/h2/qstat_queues.json");
    const FIX_NODES: &str =
        include_str!("../../../../../tests/fixtures/hpc/h2/pbsnodes_single_host.json");
    const FIX_LIFECYCLE: &str =
        include_str!("../../../../../tests/fixtures/hpc/h2/qstat_jobs_lifecycle.json");
    const FIX_FAILED: &str =
        include_str!("../../../../../tests/fixtures/hpc/h2/qstat_finished_failed.json");
    const FIX_QMGR: &str =
        include_str!("../../../../../tests/fixtures/hpc/h2/qmgr_print_server.txt");
    const FIX_MALFORMED: &str =
        include_str!("../../../../../tests/fixtures/hpc/h2/malformed_qstat.json");
    const FIX_AMBIGUOUS: &str =
        include_str!("../../../../../tests/fixtures/hpc/h2/ambiguous_timeout_reconcile.json");
    const FIX_H3_NODES_OK: &str =
        include_str!("../../../../../tests/fixtures/hpc/h3/pbsnodes_multinode_healthy.json");
    const FIX_H3_NODE_DOWN: &str =
        include_str!("../../../../../tests/fixtures/hpc/h3/pbsnodes_node_down.json");
    const FIX_H3_JOB_MULTI: &str =
        include_str!("../../../../../tests/fixtures/hpc/h3/qstat_multinode_job.json");
    const FIX_H3_QMGR_NODES: &str =
        include_str!("../../../../../tests/fixtures/hpc/h3/qmgr_multinode_nodes.txt");
    const FIX_H3_RESTART: &str =
        include_str!("../../../../../tests/fixtures/hpc/h3/reconcile_service_restart.json");

    type RecordedCall = (String, Vec<String>, Option<String>);

    struct ScriptedRunner {
        user: String,
        responses: Mutex<VecDeque<(String, PbsCommandOutput)>>,
        calls: Mutex<Vec<RecordedCall>>,
    }

    impl ScriptedRunner {
        fn new(user: &str, responses: Vec<(&str, PbsCommandOutput)>) -> Self {
            Self {
                user: user.to_string(),
                responses: Mutex::new(
                    responses
                        .into_iter()
                        .map(|(b, o)| (b.to_string(), o))
                        .collect(),
                ),
                calls: Mutex::new(Vec::new()),
            }
        }

        fn ok_out(stdout: &str) -> PbsCommandOutput {
            PbsCommandOutput {
                exit_code: Some(0),
                stdout: stdout.to_string(),
                stderr: String::new(),
                timed_out: false,
            }
        }
    }

    impl PbsCommandRunner for ScriptedRunner {
        fn run(
            &self,
            bin: &str,
            args: &[String],
            stdin_payload: Option<&[u8]>,
            _timeout: Duration,
        ) -> Result<PbsCommandOutput, ContractError> {
            self.calls.lock().unwrap().push((
                bin.to_string(),
                args.to_vec(),
                stdin_payload.map(|b| String::from_utf8_lossy(b).into_owned()),
            ));
            let (expected_bin, resp) = self
                .responses
                .lock()
                .unwrap()
                .pop_front()
                .expect("unexpected scripted CLI invocation");
            assert_eq!(bin, expected_bin);
            Ok(resp)
        }

        fn current_user(&self) -> Result<String, ContractError> {
            Ok(self.user.clone())
        }
    }

    fn sample_submission(user: &str, key: &str, queue: &str) -> HpcJobSubmissionSpec {
        HpcJobSubmissionSpec {
            workload_id: Uuid::parse_str("44444444-4444-4444-8444-444444444449").unwrap(),
            submitting_user: user.to_string(),
            idempotency_key: SubmissionIdempotencyKey::new(key).unwrap(),
            queue: queue.to_string(),
            walltime_secs: 1800,
            requested_resources: ResourceVector {
                cpu_cores: 4,
                memory_bytes: 4 * 1024 * 1024 * 1024,
                gpu_count: 0,
                scratch_bytes: None,
            },
            image_digest: "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
                .to_string(),
        }
    }

    #[test]
    fn capability_queues_nodes_and_qmgr_parse_pinned_fixtures() {
        let runner = ScriptedRunner::new(
            "engineer01",
            vec![
                ("qstat", ScriptedRunner::ok_out(FIX_VERSION)),
                ("qstat", ScriptedRunner::ok_out(FIX_QUEUES)),
                ("pbsnodes", ScriptedRunner::ok_out(FIX_NODES)),
                ("qmgr", ScriptedRunner::ok_out(FIX_QMGR)),
            ],
        );
        let adapter = OpenPbsAdapter::new(runner, OpenPbsAdapterConfig::default());

        let caps = adapter.discover_capabilities().unwrap();
        assert_eq!(caps.scheduler_type, "openpbs");
        assert_eq!(caps.version, "23.06.06");
        assert!(caps.supports_per_user_submission);

        let queues = adapter.list_partitions_or_queues().unwrap();
        assert_eq!(queues.len(), 2);
        assert_eq!(queues[1].name, "workq");
        assert!(queues[1].enabled && queues[1].started);

        let nodes = adapter.list_nodes().unwrap();
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].cpus, 16);
        assert_eq!(nodes[0].memory_mb, 32768);

        let attrs = adapter
            .inspect_qmgr_readonly(&QmgrPrintTarget::Server)
            .unwrap();
        assert_eq!(
            attrs.get("default_queue").map(String::as_str),
            Some("workq")
        );
    }

    #[test]
    fn lifecycle_states_allocation_and_failures_map_accurately() {
        let jobs = parse_qstat_jobs_json(FIX_LIFECYCLE).unwrap();
        assert_eq!(jobs.len(), 3);
        assert_eq!(jobs[0].normalized_state, HpcJobState::Pending);
        assert_eq!(jobs[1].normalized_state, HpcJobState::Running);
        assert_eq!(jobs[2].normalized_state, HpcJobState::Completed);

        let failed = parse_qstat_jobs_json(FIX_FAILED).unwrap();
        assert_eq!(failed[0].normalized_state, HpcJobState::Failed);
        assert_eq!(failed[1].normalized_state, HpcJobState::Timeout);
        assert_eq!(failed[2].normalized_state, HpcJobState::Cancelled);

        assert!(parse_qstat_jobs_json(FIX_MALFORMED).is_err());

        let runner = ScriptedRunner::new(
            "engineer01",
            vec![("qstat", ScriptedRunner::ok_out(FIX_LIFECYCLE))],
        );
        let adapter = OpenPbsAdapter::new(runner, OpenPbsAdapterConfig::default());
        let alloc = adapter
            .get_allocation(&SchedulerJobId("102.pbs-lab-01.internal".into()))
            .unwrap()
            .unwrap();
        assert_eq!(alloc.assigned_vnodes, vec!["pbs-lab-01".to_string()]);
        assert_eq!(
            alloc.allocated_resources.cpu_cores.quality,
            ResourceQuality::SchedulerConfirmed
        );
        assert_eq!(alloc.allocated_resources.cpu_cores.value, Some(4));
    }

    #[test]
    fn blocks_root_impersonation_and_flag_injection() {
        let runner = ScriptedRunner::new("engineer01", vec![]);
        let adapter = OpenPbsAdapter::new(runner, OpenPbsAdapterConfig::default());

        assert!(adapter
            .submit_job(&sample_submission("root", "sub-20261221-h2-0001", "workq"))
            .is_err());
        assert!(adapter
            .submit_job(&sample_submission(
                "otheruser",
                "sub-20261221-h2-0002",
                "workq"
            ))
            .is_err());
        assert!(validate_queue_name("workq;rm").is_err());
        assert!(validate_pbs_job_id("-help").is_err());
        assert!(build_qmgr_readonly_args(&QmgrPrintTarget::Queue("--bad".into())).is_err());
    }

    #[test]
    fn ambiguous_qsub_timeout_recovers_via_reconcile_without_duplicate_submit() {
        let runner = ScriptedRunner::new(
            "engineer01",
            vec![
                // Initial pre-submit reconcile finds nothing
                ("qstat", ScriptedRunner::ok_out(r#"{"Jobs":{}}"#)),
                // qsub times out ambiguously after PBS queued the job
                (
                    "qsub",
                    PbsCommandOutput {
                        exit_code: None,
                        stdout: String::new(),
                        stderr: String::new(),
                        timed_out: true,
                    },
                ),
                // Ambiguous-submit reconciliation locates the queued job by idempotency key!
                ("qstat", ScriptedRunner::ok_out(FIX_AMBIGUOUS)),
            ],
        );
        let adapter = OpenPbsAdapter::new(runner, OpenPbsAdapterConfig::default());
        let rec = adapter
            .submit_job(&sample_submission(
                "engineer01",
                "sub-20261221-h2-ambiguous-01",
                "workq",
            ))
            .unwrap();
        assert_eq!(rec.pbs_job_id.as_deref(), Some("201.pbs-lab-01.internal"));
        assert_eq!(rec.normalized_state, HpcJobState::Pending);
    }

    #[test]
    fn scheduler_restart_reconcile_and_owner_cancel_work() {
        let runner = ScriptedRunner::new(
            "engineer01",
            vec![
                ("qstat", ScriptedRunner::ok_out(FIX_LIFECYCLE)),
                // Cancel succeeds for owner
                ("qstat", ScriptedRunner::ok_out(FIX_LIFECYCLE)),
                ("qdel", ScriptedRunner::ok_out("")),
                // Cancel rejected for non-owner
                ("qstat", ScriptedRunner::ok_out(FIX_LIFECYCLE)),
            ],
        );
        let adapter = OpenPbsAdapter::new(runner, OpenPbsAdapterConfig::default());

        let rec = adapter
            .reconcile(&[SubmissionIdempotencyKey::new("sub-20261221-h2-running").unwrap()])
            .unwrap();
        assert_eq!(rec.len(), 1);
        assert_eq!(
            rec[0].pbs_job_id.as_deref(),
            Some("102.pbs-lab-01.internal")
        );
        assert_eq!(rec[0].normalized_state, HpcJobState::Running);

        let cancelled = adapter
            .cancel_job(
                &SchedulerJobId("101.pbs-lab-01.internal".into()),
                "engineer01",
            )
            .unwrap();
        assert_eq!(cancelled.normalized_state, HpcJobState::Cancelled);

        assert!(adapter
            .cancel_job(
                &SchedulerJobId("101.pbs-lab-01.internal".into()),
                "intruder"
            )
            .is_err());
    }

    #[test]
    fn multinode_cluster_check_and_exec_vnode_span_verified() {
        let runner = ScriptedRunner::new(
            "engineer01",
            vec![
                ("pbsnodes", ScriptedRunner::ok_out(FIX_H3_NODES_OK)),
                ("qstat", ScriptedRunner::ok_out(FIX_QUEUES)),
                ("qmgr", ScriptedRunner::ok_out(FIX_QMGR)),
                ("qstat", ScriptedRunner::ok_out(FIX_H3_JOB_MULTI)),
            ],
        );
        let adapter = OpenPbsAdapter::new(runner, OpenPbsAdapterConfig::default());

        let health = adapter.check_multinode_cluster(2).unwrap();
        assert_eq!(health.status, ClusterCheckStatus::Healthy);
        assert!(!health.cuprum_placement_override);
        assert_eq!(health.healthy_node_count, 2);
        assert!(health.accounting_history_enabled);

        let alloc = adapter
            .get_allocation(&SchedulerJobId("301.pbs-ctrl.internal".into()))
            .unwrap()
            .unwrap();
        assert_eq!(
            alloc.assigned_vnodes,
            vec!["pbs-exec-01".to_string(), "pbs-exec-02".to_string()]
        );
        assert_eq!(alloc.allocated_resources.cpu_cores.value, Some(16));

        let qmgr_nodes = parse_qmgr_nodes_attributes(FIX_H3_QMGR_NODES);
        assert_eq!(
            qmgr_nodes
                .get("pbs-exec-02")
                .and_then(|m| m.get("Mom"))
                .map(String::as_str),
            Some("pbs-exec-02.internal")
        );
    }

    #[test]
    fn multinode_node_loss_and_service_restart_reconcile_safely() {
        let runner = ScriptedRunner::new(
            "engineer01",
            vec![
                // Node-loss while job 301 is still listed Running -> must flag NodeFailed
                ("qstat", ScriptedRunner::ok_out(FIX_H3_JOB_MULTI)),
                ("pbsnodes", ScriptedRunner::ok_out(FIX_H3_NODE_DOWN)),
                // Service restart reconciliation -> job 301 finished with NodeFailed, job 302 running
                ("qstat", ScriptedRunner::ok_out(FIX_H3_RESTART)),
                ("pbsnodes", ScriptedRunner::ok_out(FIX_H3_NODES_OK)),
            ],
        );
        let adapter = OpenPbsAdapter::new(runner, OpenPbsAdapterConfig::default());

        let loss_report = adapter
            .reconcile_cluster_state(&[
                SubmissionIdempotencyKey::new("sub-20261221-h3-multi-01").unwrap()
            ])
            .unwrap();
        assert_eq!(loss_report.jobs.len(), 1);
        assert_eq!(loss_report.jobs[0].reported_state, HpcJobState::Running);
        assert_eq!(
            loss_report.jobs[0].reconciled_state,
            HpcJobState::NodeFailed
        );
        assert!(loss_report.jobs[0].stale_node_loss);

        let restart_report = adapter.reconcile_cluster_state(&[]).unwrap();
        assert_eq!(restart_report.jobs.len(), 2);
        assert_eq!(
            restart_report.jobs[0].reconciled_state,
            HpcJobState::NodeFailed
        );
        assert_eq!(
            restart_report.jobs[1].reconciled_state,
            HpcJobState::Running
        );
        assert!(!restart_report.jobs[1].stale_node_loss);
    }
}
