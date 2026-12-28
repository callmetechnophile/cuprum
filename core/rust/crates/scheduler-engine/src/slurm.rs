//! Slurm scheduler adapter implementing `hpc_contracts::SchedulerAdapter`.
//!
//! Invokes `sinfo`, `squeue`, `sbatch`, `scancel`, and `scontrol` strictly via
//! direct argument vectors (never shell interpolation), preserves the submitting
//! user's unprivileged identity, tags `--comment=cuprum_idempotency_key=...` for
//! restart reconciliation, and never implements a competing scheduler.

use hpc_contracts::{
    AllocationSpec, ContractError, HpcJobState, HpcJobSubmissionSpec, MeasuredQuantity,
    MeasuredResourceVector, QueueSpec, ResourceQuality, SchedulerAdapter, SchedulerCapabilities,
    SchedulerJobId, SchedulerJobRecord, SubmissionIdempotencyKey, VnodeSpec,
};
use jiff::Timestamp;
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use uuid::Uuid;

const MAX_OUTPUT_BYTES: usize = 4 * 1024 * 1024;
const DEFAULT_COMMAND_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlurmCommandOutput {
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
}

pub trait SlurmCommandRunner: Send + Sync {
    fn run(
        &self,
        bin: &str,
        args: &[String],
        stdin_payload: Option<&[u8]>,
        timeout: Duration,
    ) -> Result<SlurmCommandOutput, ContractError>;

    fn current_user(&self) -> Result<String, ContractError>;
}

#[derive(Debug, Default, Clone)]
pub struct ProcessSlurmCommandRunner;

impl SlurmCommandRunner for ProcessSlurmCommandRunner {
    fn run(
        &self,
        bin: &str,
        args: &[String],
        stdin_payload: Option<&[u8]>,
        timeout: Duration,
    ) -> Result<SlurmCommandOutput, ContractError> {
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
        let mut timed_out = false;
        let exit_code = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status.code(),
                Ok(None) if Instant::now() >= deadline => {
                    timed_out = true;
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(20)),
                Err(e) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(ContractError::Scheduler(format!(
                        "failed waiting on `{bin}`: {e}"
                    )));
                }
            }
        };

        let stdout = String::from_utf8_lossy(&out_thread.join().unwrap_or_default()).into_owned();
        let stderr = String::from_utf8_lossy(&err_thread.join().unwrap_or_default()).into_owned();
        Ok(SlurmCommandOutput {
            exit_code,
            stdout,
            stderr,
            timed_out,
        })
    }

    fn current_user(&self) -> Result<String, ContractError> {
        let user = std::env::var("USER")
            .or_else(|_| std::env::var("LOGNAME"))
            .unwrap_or_default();
        if user.trim().is_empty() {
            return Err(ContractError::Scheduler(
                "unable to determine submitting Linux user for Slurm".into(),
            ));
        }
        Ok(user)
    }
}

/// Validates a Slurm identifier (`partition`, `job_id`, `user`) against option/shell injection.
fn validate_slurm_token(kind: &str, raw: &str) -> Result<String, ContractError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('-')
        || !trimmed.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b':' | b'[' | b']')
        })
    {
        return Err(ContractError::Scheduler(format!(
            "invalid Slurm {kind} `{raw}`"
        )));
    }
    Ok(trimmed.to_string())
}

/// Generates a deterministic UUID from a namespace label and identifier with zero extra deps.
fn deterministic_uuid(namespace: &str, name: &str) -> Uuid {
    fn fnv1a_64(seed: u64, a: &[u8], b: &[u8]) -> u64 {
        let mut h = seed;
        for byte in a.iter().chain(std::iter::once(&b':')).chain(b.iter()) {
            h ^= u64::from(*byte);
            h = h.wrapping_mul(0x1000_0000_01b3);
        }
        h
    }
    let hi = fnv1a_64(0xcbf2_9ce4_8422_2325, namespace.as_bytes(), name.as_bytes());
    let lo = fnv1a_64(0xaf63_dc4c_8601_ec8c, name.as_bytes(), namespace.as_bytes());
    let mut bytes = [0u8; 16];
    bytes[..8].copy_from_slice(&hi.to_be_bytes());
    bytes[8..].copy_from_slice(&lo.to_be_bytes());
    bytes[6] = (bytes[6] & 0x0f) | 0x50;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Uuid::from_bytes(bytes)
}

/// Maps Slurm job state strings (`PENDING`, `RUNNING`, `COMPLETED`, etc.) to `HpcJobState`.
#[must_use]
pub fn map_slurm_state(raw: &str) -> HpcJobState {
    let upper = raw
        .split_whitespace()
        .next()
        .unwrap_or("")
        .trim_end_matches('+')
        .to_ascii_uppercase();
    match upper.as_str() {
        "PENDING" | "PD" | "REQUEUED" | "REQUEUE_HOLD" => HpcJobState::Pending,
        "CONFIGURING" | "CF" => HpcJobState::Configuring,
        "RUNNING" | "R" | "SUSPENDED" | "S" => HpcJobState::Running,
        "COMPLETING" | "CG" => HpcJobState::Completing,
        "COMPLETED" | "CD" => HpcJobState::Completed,
        "CANCELLED" | "CA" | "PREEMPTED" | "PR" | "REVOKED" | "RV" => HpcJobState::Cancelled,
        "TIMEOUT" | "TO" | "DEADLINE" | "DL" => HpcJobState::Timeout,
        "NODE_FAIL" | "NF" | "BOOT_FAIL" | "BF" => HpcJobState::NodeFailed,
        "FAILED" | "F" | "OUT_OF_MEMORY" | "OOM" => HpcJobState::Failed,
        _ => HpcJobState::Unknown,
    }
}

/// Formats seconds as Slurm `--time=HH:MM:SS`.
#[must_use]
pub fn format_slurm_walltime(secs: u64) -> String {
    let s = secs.max(1);
    let h = s / 3600;
    let m = (s % 3600) / 60;
    let rem = s % 60;
    format!("{h:02}:{m:02}:{rem:02}")
}

/// Parses `sinfo -h -o "%P|%a|%l"` output into `QueueSpec` records.
pub fn parse_sinfo_partitions(raw: &str) -> Result<Vec<QueueSpec>, ContractError> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let cols: Vec<&str> = trimmed.split('|').collect();
        if cols.len() < 3 {
            continue;
        }
        let name = cols[0].trim_end_matches('*').trim().to_string();
        if name.is_empty() {
            continue;
        }
        let up = cols[1].trim().eq_ignore_ascii_case("up");
        let max_walltime_secs = parse_slurm_duration_secs(cols[2].trim()).unwrap_or(86_400);
        out.push(QueueSpec {
            name,
            enabled: up,
            started: up,
            max_walltime_secs,
        });
    }
    Ok(out)
}

fn parse_slurm_duration_secs(raw: &str) -> Option<u64> {
    if raw.eq_ignore_ascii_case("infinite") {
        return Some(7 * 86_400);
    }
    let (days, hms) = match raw.split_once('-') {
        Some((d, rest)) => (d.parse::<u64>().ok()?, rest),
        None => (0, raw),
    };
    let parts: Vec<u64> = hms
        .split(':')
        .map(str::parse::<u64>)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    let secs = match parts.as_slice() {
        [m] => m * 60,
        [m, s] => m * 60 + s,
        [h, m, s] => h * 3600 + m * 60 + s,
        _ => return None,
    };
    Some(days * 86_400 + secs)
}

/// Parses `sinfo -h -N -o "%N|%c|%m|%G"` into `VnodeSpec` records.
pub fn parse_sinfo_nodes(raw: &str) -> Result<Vec<VnodeSpec>, ContractError> {
    let mut nodes = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let cols: Vec<&str> = trimmed.split('|').collect();
        if cols.len() < 4 {
            continue;
        }
        let name = cols[0].trim();
        if name.is_empty() {
            continue;
        }
        let cpus = cols[1].trim().parse::<u32>().unwrap_or(1).max(1);
        let memory_mb = cols[2].trim().parse::<u64>().unwrap_or(0);
        let gres = cols[3].trim();
        let (gpus, gpu_labels) = parse_slurm_gres_gpus(gres);
        let node_id = deterministic_uuid("cuprum:slurm:node", name);
        nodes.push(VnodeSpec {
            name: name.to_string(),
            node_id,
            cpus,
            memory_mb,
            gpus,
            gpu_labels,
        });
    }
    Ok(nodes)
}

fn parse_slurm_gres_gpus(gres: &str) -> (u32, Option<Vec<String>>) {
    if gres.is_empty() || gres.eq_ignore_ascii_case("(null)") || gres.eq_ignore_ascii_case("none") {
        return (0, None);
    }
    let mut total = 0u32;
    let mut labels = Vec::new();
    for item in gres.split(',') {
        let parts: Vec<&str> = item.split(':').collect();
        if parts.first().copied() == Some("gpu") {
            let count = parts
                .last()
                .and_then(|s| s.split('(').next())
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(1);
            total = total.saturating_add(count);
            labels.push(item.to_string());
        }
    }
    let label_opt = (!labels.is_empty()).then_some(labels);
    (total, label_opt)
}

/// Parses `squeue -h -o "%i|%T|%k|%N|%C|%m"` lines into `(job_rec, comment, nodes, cpus, mem_mb)`.
pub fn parse_squeue_lines(raw: &str) -> Vec<(SchedulerJobRecord, String, Vec<String>, u64, u64)> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let cols: Vec<&str> = trimmed.split('|').collect();
        if cols.len() < 2 {
            continue;
        }
        let job_id = cols[0].trim();
        let state_raw = cols[1].trim();
        if job_id.is_empty() {
            continue;
        }
        let comment = cols.get(2).copied().unwrap_or("").trim().to_string();
        let nodes: Vec<String> = cols
            .get(3)
            .copied()
            .unwrap_or("")
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("(null)"))
            .map(ToString::to_string)
            .collect();
        let cpus = cols
            .get(4)
            .and_then(|s| s.trim().parse::<u64>().ok())
            .unwrap_or(0);
        let mem_mb = cols
            .get(5)
            .and_then(|s| parse_slurm_mem_mb(s.trim()))
            .unwrap_or(0);
        out.push((
            SchedulerJobRecord {
                pbs_job_id: Some(job_id.to_string()),
                raw_pbs_state: Some(state_raw.to_string()),
                normalized_state: map_slurm_state(state_raw),
            },
            comment,
            nodes,
            cpus,
            mem_mb,
        ));
    }
    out
}

fn parse_slurm_mem_mb(raw: &str) -> Option<u64> {
    if raw.is_empty() {
        return None;
    }
    let (num, mult) = if let Some(s) = raw.strip_suffix('G') {
        (s, 1024u64)
    } else if let Some(s) = raw.strip_suffix('T') {
        (s, 1024u64 * 1024u64)
    } else if let Some(s) = raw.strip_suffix('M') {
        (s, 1u64)
    } else {
        (raw, 1u64)
    };
    num.parse::<u64>().ok().map(|v| v.saturating_mul(mult))
}

/// Production Slurm scheduler adapter.
pub struct SlurmAdapter<R: SlurmCommandRunner> {
    runner: R,
    timeout: Duration,
}

impl SlurmAdapter<ProcessSlurmCommandRunner> {
    #[must_use]
    pub fn system_default() -> Self {
        Self {
            runner: ProcessSlurmCommandRunner,
            timeout: DEFAULT_COMMAND_TIMEOUT,
        }
    }
}

impl<R: SlurmCommandRunner> SlurmAdapter<R> {
    #[must_use]
    pub fn new(runner: R, timeout: Duration) -> Self {
        Self { runner, timeout }
    }

    fn exec_checked(
        &self,
        bin: &str,
        args: &[String],
        stdin_payload: Option<&[u8]>,
    ) -> Result<SlurmCommandOutput, ContractError> {
        let out = self.runner.run(bin, args, stdin_payload, self.timeout)?;
        if out.timed_out {
            return Err(ContractError::Scheduler(format!(
                "`{bin}` timed out after {}s",
                self.timeout.as_secs()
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
}

impl<R: SlurmCommandRunner> SchedulerAdapter for SlurmAdapter<R> {
    fn discover_capabilities(&self) -> Result<SchedulerCapabilities, ContractError> {
        let out = self.exec_checked("sinfo", &["--version".to_string()], None)?;
        let ver = out.stdout.trim().to_string();
        let version = ver
            .strip_prefix("slurm ")
            .unwrap_or(&ver)
            .trim()
            .to_string();
        Ok(SchedulerCapabilities {
            scheduler_type: "slurm".to_string(),
            version,
            supports_per_user_submission: true,
            supports_gpu_resources: true,
        })
    }

    fn list_partitions_or_queues(&self) -> Result<Vec<QueueSpec>, ContractError> {
        let out = self.exec_checked(
            "sinfo",
            &["-h".to_string(), "-o".to_string(), "%P|%a|%l".to_string()],
            None,
        )?;
        parse_sinfo_partitions(&out.stdout)
    }

    fn list_nodes(&self) -> Result<Vec<VnodeSpec>, ContractError> {
        let out = self.exec_checked(
            "sinfo",
            &[
                "-h".to_string(),
                "-N".to_string(),
                "-o".to_string(),
                "%N|%c|%m|%G".to_string(),
            ],
            None,
        )?;
        parse_sinfo_nodes(&out.stdout)
    }

    fn submit_job(&self, spec: &HpcJobSubmissionSpec) -> Result<SchedulerJobRecord, ContractError> {
        let active_user = self.runner.current_user()?;
        if active_user == "root" || spec.submitting_user == "root" {
            return Err(ContractError::Scheduler(
                "refusing Slurm job submission as root".into(),
            ));
        }
        if active_user != spec.submitting_user {
            return Err(ContractError::Scheduler(format!(
                "active user `{active_user}` does not match submitting_user `{}`",
                spec.submitting_user
            )));
        }
        let partition = validate_slurm_token("partition", &spec.queue)?;
        let mem_mb = spec
            .requested_resources
            .memory_bytes
            .div_ceil(1024 * 1024)
            .max(1);
        let mut args = vec![
            "--parsable".to_string(),
            format!("--partition={partition}"),
            format!(
                "--cpus-per-task={}",
                spec.requested_resources.cpu_cores.max(1)
            ),
            format!("--mem={mem_mb}M"),
            format!("--time={}", format_slurm_walltime(spec.walltime_secs)),
            format!(
                "--comment=cuprum_idempotency_key={}",
                spec.idempotency_key.as_str()
            ),
        ];
        if spec.requested_resources.gpu_count > 0 {
            args.push(format!("--gres=gpu:{}", spec.requested_resources.gpu_count));
        }
        let script = format!(
            "#!/bin/sh\n# Cuprum workload {}\n# CUPRUM_IMAGE_DIGEST={}\nenv | grep -E '^(SLURM_|CUPRUM_)' || true\n",
            spec.workload_id, spec.image_digest
        );
        let out = self.exec_checked("sbatch", &args, Some(script.as_bytes()))?;
        let raw_id = out
            .stdout
            .lines()
            .next()
            .unwrap_or("")
            .trim()
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_string();
        if raw_id.is_empty() {
            return Err(ContractError::Scheduler(
                "sbatch --parsable returned empty job ID".into(),
            ));
        }
        Ok(SchedulerJobRecord {
            pbs_job_id: Some(raw_id),
            raw_pbs_state: Some("PENDING".to_string()),
            normalized_state: HpcJobState::Pending,
        })
    }

    fn get_job(&self, job_id: &SchedulerJobId) -> Result<SchedulerJobRecord, ContractError> {
        let jid = validate_slurm_token("job_id", &job_id.0)?;
        let out = self.exec_checked(
            "squeue",
            &[
                "-h".to_string(),
                "-j".to_string(),
                jid.clone(),
                "-o".to_string(),
                "%i|%T|%k|%N|%C|%m".to_string(),
            ],
            None,
        )?;
        let rows = parse_squeue_lines(&out.stdout);
        rows.into_iter().next().map(|(r, ..)| r).ok_or_else(|| {
            ContractError::Scheduler(format!("Slurm job `{jid}` not found in squeue"))
        })
    }

    fn list_jobs(
        &self,
        submitting_user: Option<&str>,
    ) -> Result<Vec<SchedulerJobRecord>, ContractError> {
        let mut args = vec![
            "-h".to_string(),
            "-o".to_string(),
            "%i|%T|%k|%N|%C|%m".to_string(),
        ];
        if let Some(u) = submitting_user {
            args.push("-u".to_string());
            args.push(validate_slurm_token("user", u)?);
        }
        let out = self.exec_checked("squeue", &args, None)?;
        Ok(parse_squeue_lines(&out.stdout)
            .into_iter()
            .map(|(r, ..)| r)
            .collect())
    }

    fn cancel_job(
        &self,
        job_id: &SchedulerJobId,
        requesting_user: &str,
    ) -> Result<SchedulerJobRecord, ContractError> {
        let active_user = self.runner.current_user()?;
        if active_user != requesting_user || requesting_user == "root" {
            return Err(ContractError::Scheduler(
                "Slurm cancel rejected: requesting user must match active unprivileged user".into(),
            ));
        }
        let jid = validate_slurm_token("job_id", &job_id.0)?;
        let _ = self.exec_checked("scancel", std::slice::from_ref(&jid), None)?;
        Ok(SchedulerJobRecord {
            pbs_job_id: Some(jid),
            raw_pbs_state: Some("CANCELLED".to_string()),
            normalized_state: HpcJobState::Cancelled,
        })
    }

    fn get_allocation(
        &self,
        job_id: &SchedulerJobId,
    ) -> Result<Option<AllocationSpec>, ContractError> {
        let jid = validate_slurm_token("job_id", &job_id.0)?;
        let out = self.exec_checked(
            "squeue",
            &[
                "-h".to_string(),
                "-j".to_string(),
                jid.clone(),
                "-o".to_string(),
                "%i|%T|%k|%N|%C|%m".to_string(),
            ],
            None,
        )?;
        let rows = parse_squeue_lines(&out.stdout);
        let Some((_rec, _comment, nodes, cpus, mem_mb)) = rows.into_iter().next() else {
            return Ok(None);
        };
        if nodes.is_empty() {
            return Ok(None);
        }
        let now = Timestamp::now();
        Ok(Some(AllocationSpec {
            allocation_id: deterministic_uuid("cuprum:slurm:allocation", &jid),
            pbs_job_id: jid,
            assigned_vnodes: nodes,
            allocated_resources: MeasuredResourceVector {
                cpu_cores: MeasuredQuantity {
                    value: Some(cpus),
                    quality: ResourceQuality::SchedulerConfirmed,
                    unit: "cores".to_string(),
                    measured_at: Some(now),
                    source: Some("slurm".to_string()),
                },
                memory_bytes: MeasuredQuantity {
                    value: Some(mem_mb.saturating_mul(1024 * 1024)),
                    quality: ResourceQuality::SchedulerConfirmed,
                    unit: "bytes".to_string(),
                    measured_at: Some(now),
                    source: Some("slurm".to_string()),
                },
                gpu_count: MeasuredQuantity::unknown("gpus"),
            },
        }))
    }

    fn reconcile(
        &self,
        known_keys: &[SubmissionIdempotencyKey],
    ) -> Result<Vec<SchedulerJobRecord>, ContractError> {
        let out = self.exec_checked(
            "squeue",
            &[
                "-h".to_string(),
                "-o".to_string(),
                "%i|%T|%k|%N|%C|%m".to_string(),
            ],
            None,
        )?;
        let rows = parse_squeue_lines(&out.stdout);
        let mut matched = Vec::new();
        for (rec, comment, ..) in rows {
            if known_keys.iter().any(|k| comment.contains(k.as_str())) {
                matched.push(rec);
            }
        }
        Ok(matched)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hpc_contracts::ResourceVector;
    use std::sync::{Arc, Mutex};

    type RecordedCalls = Arc<Mutex<Vec<(String, Vec<String>)>>>;

    #[derive(Clone, Default)]
    struct MockSlurmRunner {
        user: String,
        calls: RecordedCalls,
        responses: Arc<Mutex<Vec<SlurmCommandOutput>>>,
    }

    impl SlurmCommandRunner for MockSlurmRunner {
        fn run(
            &self,
            bin: &str,
            args: &[String],
            _stdin: Option<&[u8]>,
            _timeout: Duration,
        ) -> Result<SlurmCommandOutput, ContractError> {
            self.calls
                .lock()
                .unwrap()
                .push((bin.to_string(), args.to_vec()));
            Ok(self.responses.lock().unwrap().remove(0))
        }

        fn current_user(&self) -> Result<String, ContractError> {
            Ok(self.user.clone())
        }
    }

    #[test]
    fn parses_slurm_partitions_nodes_and_states() {
        let parts = parse_sinfo_partitions("gpu*|up|2-00:00:00\nbatch|down|04:30:00\n").unwrap();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].name, "gpu");
        assert!(parts[0].enabled);
        assert_eq!(parts[0].max_walltime_secs, 172_800);
        assert!(!parts[1].enabled);
        assert_eq!(parts[1].max_walltime_secs, 16_200);

        let nodes =
            parse_sinfo_nodes("node01|64|257000|gpu:a100:4\nnode02|32|64000|(null)\n").unwrap();
        assert_eq!(nodes[0].gpus, 4);
        assert_eq!(nodes[1].gpus, 0);

        assert_eq!(map_slurm_state("PENDING"), HpcJobState::Pending);
        assert_eq!(map_slurm_state("RUNNING"), HpcJobState::Running);
        assert_eq!(map_slurm_state("COMPLETED"), HpcJobState::Completed);
        assert_eq!(map_slurm_state("CANCELLED+"), HpcJobState::Cancelled);
        assert_eq!(map_slurm_state("TIMEOUT"), HpcJobState::Timeout);
        assert_eq!(map_slurm_state("NODE_FAIL"), HpcJobState::NodeFailed);
        assert_eq!(map_slurm_state("FAILED"), HpcJobState::Failed);
    }

    #[test]
    fn submit_reconcile_and_cancel_use_idempotency_key_and_reject_root() {
        let runner = MockSlurmRunner {
            user: "engineer".into(),
            calls: Arc::new(Mutex::new(Vec::new())),
            responses: Arc::new(Mutex::new(vec![
                SlurmCommandOutput {
                    exit_code: Some(0),
                    stdout: "42109;cluster1\n".into(),
                    stderr: String::new(),
                    timed_out: false,
                },
                SlurmCommandOutput {
                    exit_code: Some(0),
                    stdout: "42109|RUNNING|cuprum_idempotency_key=idem-key-01|node01|4|8G\n".into(),
                    stderr: String::new(),
                    timed_out: false,
                },
                SlurmCommandOutput {
                    exit_code: Some(0),
                    stdout: String::new(),
                    stderr: String::new(),
                    timed_out: false,
                },
            ])),
        };
        let adapter = SlurmAdapter::new(runner.clone(), Duration::from_secs(5));
        let key = SubmissionIdempotencyKey::new("idem-key-01").unwrap();
        let submitted =
            adapter
                .submit_job(&HpcJobSubmissionSpec {
                    workload_id: Uuid::new_v4(),
                    submitting_user: "engineer".into(),
                    idempotency_key: key.clone(),
                    queue: "gpu".into(),
                    walltime_secs: 3600,
                    requested_resources: ResourceVector {
                        cpu_cores: 4,
                        memory_bytes: 8 * 1024 * 1024 * 1024,
                        scratch_bytes: Some(0),
                        gpu_count: 1,
                    },
                    image_digest:
                        "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
                            .into(),
                })
                .unwrap();
        assert_eq!(submitted.pbs_job_id.as_deref(), Some("42109"));

        let reconciled = adapter.reconcile(&[key]).unwrap();
        assert_eq!(reconciled.len(), 1);
        assert_eq!(reconciled[0].normalized_state, HpcJobState::Running);

        let cancelled = adapter
            .cancel_job(&SchedulerJobId("42109".into()), "engineer")
            .unwrap();
        assert_eq!(cancelled.normalized_state, HpcJobState::Cancelled);

        // Root submission must fail closed
        let root_adapter = SlurmAdapter::new(
            MockSlurmRunner {
                user: "root".into(),
                ..Default::default()
            },
            Duration::from_secs(5),
        );
        assert!(root_adapter
            .cancel_job(&SchedulerJobId("42109".into()), "root")
            .is_err());
    }
}
