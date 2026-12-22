//! M7 — Resource-Aware Project Environments & Authoritative OpenPBS Integration.
//!
//! Design invariants (`docs/implementation/mutation/m7-resource-aware-execution.md`):
//! - Strictly separates `requested`, `scheduler_allocated`, `observed_used`, `reserved`, and
//!   `available` (`hpc_contracts::ResourceView`), preserving `ResourceQuality::Unknown` rather than
//!   fabricating zero/assumed values.
//! - Rejects stale telemetry explicitly based on `max_telemetry_age_secs`.
//! - OpenPBS remains authoritative for queueing, placement, and immutable allocation sizing;
//!   live in-place allocation resizing is explicitly rejected unless replaced by a new allocation.
//! - Rootless Podman executes strictly as the submitting user inside a valid allocation (never
//!   privileged, never rootful fallback).
//! - Enforces M0 project membership, M1 policy/quotas, M6 immutable user ownership/isolation, and
//!   records M2 graph provenance + secret-redacted audit events.

use crate::graph_context::{
    FactKind, GraphContextBackend, GraphEntityKind, SqliteGraphContextStore, UpsertGraphEdgeInput,
    UpsertGraphNodeInput,
};
use crate::mutation_policy::{
    evaluate_and_record_mutation, inspect_mutation_status, ActionRiskLevel, EvaluateMutationInput,
    MutationMode,
};
use crate::projects::get_project_for_actor;
use hpc_contracts::{
    AllocationSpec, BindMountSpec, ContractError, HpcJobSubmissionSpec, MeasuredQuantity,
    MeasuredResourceVector, NetworkMode, ResourceQuality, ResourceVector, ResourceView,
    RootlessPodmanJobPolicy, SchedulerAdapter, SubmissionIdempotencyKey,
};
use jiff::Timestamp;
use rusqlite::{params, Connection, OptionalExtension};
use security_manager::redact_secrets;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

pub const DEFAULT_MAX_TELEMETRY_AGE_SECS: i64 = 300;

#[derive(Debug, Error)]
pub enum ResourceEnvError {
    #[error("SQLite error in resource environment engine: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("JSON error in resource environment engine: {0}")]
    Json(#[from] serde_json::Error),
    #[error("contract validation error: {0}")]
    Contract(#[from] ContractError),
    #[error("resource environment access denied: {0}")]
    AccessDenied(String),
    #[error("invalid resource requirement or environment input: {0}")]
    InvalidInput(String),
    #[error("requested capability is not qualified on current host/scheduler: {0}")]
    CapabilityUnqualified(String),
    #[error("insufficient resource capacity: {0}")]
    InsufficientCapacity(String),
    #[error("stale resource telemetry: age {age_secs}s exceeds limit {max_age_secs}s")]
    StaleTelemetry { age_secs: i64, max_age_secs: i64 },
    #[error("rootful container execution is forbidden; rootless Podman only: {0}")]
    RootfulForbidden(String),
    #[error("live allocation resizing is unsupported for immutable allocation `{allocation_id}`: {reason}")]
    ResizeUnsupported {
        allocation_id: String,
        reason: String,
    },
    #[error("resource quota exceeded: {0}")]
    QuotaExceeded(String),
    #[error("scheduler authority rejected request: {0}")]
    SchedulerRejected(String),
    #[error("environment `{0}` not found")]
    NotFound(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnvironmentRuntimeKind {
    RootlessPodman,
    OpenPbsAllocation,
    LocalProcess,
}

impl EnvironmentRuntimeKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RootlessPodman => "rootless_podman",
            Self::OpenPbsAllocation => "openpbs_allocation",
            Self::LocalProcess => "local_process",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, ResourceEnvError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "rootless_podman" | "podman" => Ok(Self::RootlessPodman),
            "openpbs_allocation" | "openpbs" | "pbs" => Ok(Self::OpenPbsAllocation),
            "local_process" | "local" => Ok(Self::LocalProcess),
            other => Err(ResourceEnvError::InvalidInput(format!(
                "unsupported runtime_kind `{other}`"
            ))),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolResourceRequirements {
    pub tool_id: String,
    pub cpu_cores: u64,
    pub memory_bytes: u64,
    #[serde(default)]
    pub gpu_count: u64,
    #[serde(default)]
    pub vram_bytes: u64,
    #[serde(default)]
    pub storage_bytes: u64,
    #[serde(default = "default_runtime_kind")]
    pub runtime_kind: EnvironmentRuntimeKind,
    #[serde(default)]
    pub mpi_ranks: u32,
    #[serde(default)]
    pub interconnect_required: bool,
    #[serde(default)]
    pub image_digest: Option<String>,
    #[serde(default)]
    pub rootful_requested: bool,
    #[serde(default)]
    pub mounts: Vec<BindMountSpec>,
}

const fn default_runtime_kind() -> EnvironmentRuntimeKind {
    EnvironmentRuntimeKind::RootlessPodman
}

impl ToolResourceRequirements {
    pub fn validate(&self) -> Result<(), ResourceEnvError> {
        if self.tool_id.trim().is_empty()
            || self
                .tool_id
                .chars()
                .any(|c| !matches!(c, 'a'..='z' | 'A'..='Z' | '0'..='9' | '-' | '_' | '.'))
        {
            return Err(ResourceEnvError::InvalidInput(
                "invalid tool_id for resource environment".into(),
            ));
        }
        if self.rootful_requested {
            return Err(ResourceEnvError::RootfulForbidden(
                "tool requirements explicitly requested forbidden rootful execution".into(),
            ));
        }
        if self.cpu_cores == 0 || self.memory_bytes == 0 {
            return Err(ResourceEnvError::InvalidInput(
                "cpu_cores and memory_bytes must each be >= 1".into(),
            ));
        }
        if self.vram_bytes > 0 && self.gpu_count == 0 {
            return Err(ResourceEnvError::InvalidInput(
                "vram_bytes > 0 requires gpu_count >= 1".into(),
            ));
        }
        if self.interconnect_required && self.mpi_ranks < 2 {
            return Err(ResourceEnvError::InvalidInput(
                "interconnect_required requires mpi_ranks >= 2".into(),
            ));
        }
        let policy = self.to_rootless_podman_policy()?;
        if let Some(ref p) = policy {
            p.validate()?;
        }
        Ok(())
    }

    #[must_use]
    pub fn to_resource_vector(&self) -> ResourceVector {
        ResourceVector {
            cpu_cores: self.cpu_cores,
            memory_bytes: self.memory_bytes,
            gpu_count: self.gpu_count,
            scratch_bytes: (self.storage_bytes > 0).then_some(self.storage_bytes),
        }
    }

    pub fn to_rootless_podman_policy(
        &self,
    ) -> Result<Option<RootlessPodmanJobPolicy>, ResourceEnvError> {
        if matches!(self.runtime_kind, EnvironmentRuntimeKind::LocalProcess) {
            return Ok(None);
        }
        let policy = RootlessPodmanJobPolicy {
            rootless: true,
            privileged: false,
            cap_drop_all: true,
            no_new_privileges: true,
            network_mode: NetworkMode::None,
            mounts: self.mounts.clone(),
        };
        policy.validate()?;
        Ok(Some(policy))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostCapacitySnapshot {
    pub cpu_cores_total: MeasuredQuantity,
    pub cpu_cores_reserved: MeasuredQuantity,
    pub cpu_cores_available: MeasuredQuantity,
    pub memory_bytes_total: MeasuredQuantity,
    pub memory_bytes_reserved: MeasuredQuantity,
    pub memory_bytes_available: MeasuredQuantity,
    pub gpu_count_available: MeasuredQuantity,
    pub gpu_vram_bytes_available: Option<u64>,
    pub storage_bytes_available: Option<u64>,
    pub gpu_qualified: bool,
    pub mpi_qualified: bool,
    pub interconnect_qualified: bool,
    pub rootless_podman_ready: bool,
    pub measured_at: Option<String>,
    pub max_telemetry_age_secs: i64,
}

impl Default for HostCapacitySnapshot {
    fn default() -> Self {
        Self {
            cpu_cores_total: MeasuredQuantity::unknown("cores"),
            cpu_cores_reserved: MeasuredQuantity::unknown("cores"),
            cpu_cores_available: MeasuredQuantity::unknown("cores"),
            memory_bytes_total: MeasuredQuantity::unknown("bytes"),
            memory_bytes_reserved: MeasuredQuantity::unknown("bytes"),
            memory_bytes_available: MeasuredQuantity::unknown("bytes"),
            gpu_count_available: MeasuredQuantity::unknown("gpus"),
            gpu_vram_bytes_available: None,
            storage_bytes_available: None,
            gpu_qualified: false,
            mpi_qualified: false,
            interconnect_qualified: false,
            rootless_podman_ready: true,
            measured_at: None,
            max_telemetry_age_secs: DEFAULT_MAX_TELEMETRY_AGE_SECS,
        }
    }
}

impl HostCapacitySnapshot {
    pub fn measured_cpu_host(
        cpu_total: u64,
        cpu_reserved: u64,
        mem_total: u64,
        mem_reserved: u64,
        storage_avail: u64,
        measured_at: impl Into<String>,
    ) -> Self {
        let ts_raw = measured_at.into();
        let parsed_ts: Timestamp = ts_raw.parse().unwrap_or_else(|_| Timestamp::now());
        let mq = |v: u64, unit: &str| MeasuredQuantity {
            value: Some(v),
            quality: ResourceQuality::Measured,
            unit: unit.into(),
            measured_at: Some(parsed_ts),
            source: Some("host_inventory".into()),
        };
        Self {
            cpu_cores_total: mq(cpu_total, "cores"),
            cpu_cores_reserved: mq(cpu_reserved, "cores"),
            cpu_cores_available: mq(cpu_total.saturating_sub(cpu_reserved), "cores"),
            memory_bytes_total: mq(mem_total, "bytes"),
            memory_bytes_reserved: mq(mem_reserved, "bytes"),
            memory_bytes_available: mq(mem_total.saturating_sub(mem_reserved), "bytes"),
            gpu_count_available: mq(0, "gpus"),
            gpu_vram_bytes_available: Some(0),
            storage_bytes_available: Some(storage_avail),
            gpu_qualified: false,
            mpi_qualified: false,
            interconnect_qualified: false,
            rootless_podman_ready: true,
            measured_at: Some(ts_raw),
            max_telemetry_age_secs: DEFAULT_MAX_TELEMETRY_AGE_SECS,
        }
    }

    pub fn validate_freshness(&self) -> Result<(), ResourceEnvError> {
        let Some(ref raw_ts) = self.measured_at else {
            return Ok(());
        };
        let parsed: Timestamp = raw_ts.parse().map_err(|e| {
            ResourceEnvError::InvalidInput(format!("invalid measured_at timestamp `{raw_ts}`: {e}"))
        })?;
        let age = Timestamp::now().duration_since(parsed).as_secs();
        let limit = self.max_telemetry_age_secs.max(1);
        if age > limit {
            return Err(ResourceEnvError::StaleTelemetry {
                age_secs: age,
                max_age_secs: limit,
            });
        }
        Ok(())
    }

    #[must_use]
    pub fn to_reserved_vector(&self) -> MeasuredResourceVector {
        MeasuredResourceVector {
            cpu_cores: self.cpu_cores_reserved.clone(),
            memory_bytes: self.memory_bytes_reserved.clone(),
            gpu_count: MeasuredQuantity::unknown("gpus"),
        }
    }

    #[must_use]
    pub fn to_available_vector(&self) -> MeasuredResourceVector {
        MeasuredResourceVector {
            cpu_cores: self.cpu_cores_available.clone(),
            memory_bytes: self.memory_bytes_available.clone(),
            gpu_count: self.gpu_count_available.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectResourceQuota {
    pub max_cpu_cores: u64,
    pub max_memory_bytes: u64,
    pub max_gpu_count: u64,
    pub max_concurrent_environments: u32,
}

impl Default for ProjectResourceQuota {
    fn default() -> Self {
        Self {
            max_cpu_cores: 32,
            max_memory_bytes: 64 * 1024 * 1024 * 1024,
            max_gpu_count: 2,
            max_concurrent_environments: 4,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnvironmentPreflightReport {
    pub admitted: bool,
    pub queue_required: bool,
    pub qualification_mode: String,
    pub resource_view: ResourceView,
    pub podman_policy: Option<RootlessPodmanJobPolicy>,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectEnvironmentRecord {
    pub env_id: String,
    pub project_id: String,
    pub owner_os_actor: String,
    pub cuprum_user_id: Option<String>,
    pub tool_id: String,
    pub runtime_kind: EnvironmentRuntimeKind,
    pub state: String,
    pub container_name: Option<String>,
    pub allocation_id: Option<String>,
    pub pbs_job_id: Option<String>,
    pub resource_view: ResourceView,
    pub podman_policy: Option<RootlessPodmanJobPolicy>,
    pub expires_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResourceAuditEventRecord {
    pub event_id: i64,
    pub correlation_id: String,
    pub env_id: Option<String>,
    pub project_id: String,
    pub actor: String,
    pub event_kind: String,
    pub outcome: String,
    pub detail: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResizeGuidanceReport {
    pub live_resize_supported: bool,
    pub immutable_allocation_id: String,
    pub explanation: String,
    pub recommended_actions: Vec<String>,
}

pub fn unknown_measured_vector() -> MeasuredResourceVector {
    MeasuredResourceVector {
        cpu_cores: MeasuredQuantity::unknown("cores"),
        memory_bytes: MeasuredQuantity::unknown("bytes"),
        gpu_count: MeasuredQuantity::unknown("gpus"),
    }
}

pub fn measured_vector_from_allocation(alloc: &AllocationSpec) -> MeasuredResourceVector {
    alloc.allocated_resources.clone()
}

struct ResourceAuditEntry<'a> {
    corr: &'a str,
    env_id: Option<&'a str>,
    project_id: &'a str,
    actor: &'a str,
    event_kind: &'a str,
    outcome: &'a str,
    detail: &'a str,
}

fn write_resource_audit(
    conn: &Connection,
    entry: &ResourceAuditEntry<'_>,
) -> Result<(), ResourceEnvError> {
    let now = Timestamp::now().to_string();
    conn.execute(
        "INSERT INTO resource_audit_events (correlation_id, env_id, project_id, actor, event_kind, outcome, detail, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            entry.corr,
            entry.env_id,
            entry.project_id,
            entry.actor,
            entry.event_kind,
            entry.outcome,
            redact_secrets(entry.detail),
            now,
        ],
    )?;
    Ok(())
}

pub fn preflight_environment_resources(
    requirements: &ToolResourceRequirements,
    host: &HostCapacitySnapshot,
    quota: &ProjectResourceQuota,
    active_env_count: u32,
    scheduler_allocation: Option<&AllocationSpec>,
) -> Result<EnvironmentPreflightReport, ResourceEnvError> {
    requirements.validate()?;
    host.validate_freshness()?;

    if matches!(
        requirements.runtime_kind,
        EnvironmentRuntimeKind::RootlessPodman | EnvironmentRuntimeKind::OpenPbsAllocation
    ) && !host.rootless_podman_ready
    {
        return Err(ResourceEnvError::RootfulForbidden(
            "rootless Podman is unavailable on host; rootful execution fallback is forbidden"
                .into(),
        ));
    }

    if requirements.gpu_count > 0 && !host.gpu_qualified {
        return Err(ResourceEnvError::CapabilityUnqualified(
            "GPU/VRAM request requires capability-qualified GPU device inventory (CPU-only is initial qualification target)".into(),
        ));
    }
    if requirements.mpi_ranks > 1 && !host.mpi_qualified {
        return Err(ResourceEnvError::CapabilityUnqualified(
            "multi-rank MPI requires capability-qualified MPI runtime".into(),
        ));
    }
    if requirements.interconnect_required && !host.interconnect_qualified {
        return Err(ResourceEnvError::CapabilityUnqualified(
            "high-speed interconnect requirement is not capability-qualified".into(),
        ));
    }

    // M1 quota checks
    if active_env_count >= quota.max_concurrent_environments {
        return Err(ResourceEnvError::QuotaExceeded(format!(
            "active environments {active_env_count} >= quota {}",
            quota.max_concurrent_environments
        )));
    }
    if requirements.cpu_cores > quota.max_cpu_cores {
        return Err(ResourceEnvError::QuotaExceeded(format!(
            "requested cpu_cores {} > project quota {}",
            requirements.cpu_cores, quota.max_cpu_cores
        )));
    }
    if requirements.memory_bytes > quota.max_memory_bytes {
        return Err(ResourceEnvError::QuotaExceeded(format!(
            "requested memory_bytes {} > project quota {}",
            requirements.memory_bytes, quota.max_memory_bytes
        )));
    }
    if requirements.gpu_count > quota.max_gpu_count {
        return Err(ResourceEnvError::QuotaExceeded(format!(
            "requested gpu_count {} > project quota {}",
            requirements.gpu_count, quota.max_gpu_count
        )));
    }

    let mut notes = Vec::new();
    let mut queue_required = false;

    if let Some(avail_cpu) = host.cpu_cores_available.value {
        if requirements.cpu_cores > avail_cpu {
            if matches!(
                requirements.runtime_kind,
                EnvironmentRuntimeKind::OpenPbsAllocation
            ) {
                queue_required = true;
                notes.push(format!(
                    "immediate available CPU {avail_cpu} < requested {}; OpenPBS queueing required",
                    requirements.cpu_cores
                ));
            } else {
                return Err(ResourceEnvError::InsufficientCapacity(format!(
                    "requested {} CPU cores exceed measured available capacity {avail_cpu}",
                    requirements.cpu_cores
                )));
            }
        }
    } else if !matches!(
        requirements.runtime_kind,
        EnvironmentRuntimeKind::OpenPbsAllocation
    ) {
        notes.push(
            "host CPU telemetry is `unknown`; OpenPBS admission or live measurement recommended"
                .into(),
        );
    }

    if let Some(avail_mem) = host.memory_bytes_available.value {
        if requirements.memory_bytes > avail_mem {
            if matches!(
                requirements.runtime_kind,
                EnvironmentRuntimeKind::OpenPbsAllocation
            ) {
                queue_required = true;
                notes.push(
                    "immediate available RAM below request; OpenPBS queueing required".into(),
                );
            } else {
                return Err(ResourceEnvError::InsufficientCapacity(format!(
                    "requested {} memory bytes exceed available capacity {avail_mem}",
                    requirements.memory_bytes
                )));
            }
        }
    }

    if requirements.storage_bytes > 0 {
        if let Some(avail_storage) = host.storage_bytes_available {
            if requirements.storage_bytes > avail_storage {
                return Err(ResourceEnvError::InsufficientCapacity(format!(
                    "requested {} storage bytes exceed available capacity {avail_storage}",
                    requirements.storage_bytes
                )));
            }
        }
    }

    if let Some(avail_vram) = host.gpu_vram_bytes_available {
        if requirements.vram_bytes > avail_vram {
            return Err(ResourceEnvError::InsufficientCapacity(format!(
                "requested {} GPU VRAM bytes exceed qualified capacity {avail_vram}",
                requirements.vram_bytes
            )));
        }
    }

    let scheduler_allocated = scheduler_allocation
        .map(measured_vector_from_allocation)
        .unwrap_or_else(unknown_measured_vector);

    let resource_view = ResourceView {
        requested: requirements.to_resource_vector(),
        scheduler_allocated,
        observed_used: unknown_measured_vector(),
        reserved: host.to_reserved_vector(),
        available: host.to_available_vector(),
    };
    resource_view.validate()?;

    let qualification_mode = if requirements.gpu_count == 0 && !requirements.interconnect_required {
        "cpu_only".to_string()
    } else {
        "capability_qualified_accelerator".to_string()
    };

    Ok(EnvironmentPreflightReport {
        admitted: !queue_required,
        queue_required,
        qualification_mode,
        resource_view,
        podman_policy: requirements.to_rootless_podman_policy()?,
        notes,
    })
}

pub struct OpenProjectEnvInput<'a> {
    pub caller_os_actor: &'a str,
    pub cuprum_user_id: Option<&'a str>,
    pub project_name_or_id: &'a str,
    pub requirements: &'a ToolResourceRequirements,
    pub host_capacity: &'a HostCapacitySnapshot,
    pub quota: &'a ProjectResourceQuota,
    pub queue_name: &'a str,
    pub walltime_secs: u64,
    pub approval_id: Option<&'a str>,
    pub idempotency_key: Option<&'a str>,
    pub expires_at: Option<&'a str>,
}

pub fn open_project_environment(
    conn: &Connection,
    scheduler: Option<&dyn SchedulerAdapter>,
    input: &OpenProjectEnvInput<'_>,
) -> Result<ProjectEnvironmentRecord, ResourceEnvError> {
    let proj = get_project_for_actor(conn, input.caller_os_actor, input.project_name_or_id)
        .map_err(|e| ResourceEnvError::AccessDenied(e.to_string()))?
        .ok_or_else(|| {
            ResourceEnvError::AccessDenied(format!(
                "project `{}` not accessible by `{}`",
                input.project_name_or_id, input.caller_os_actor
            ))
        })?;

    let corr = format!("res_{}", Uuid::new_v4().simple());

    // Verify optional M6 cuprum_user_id binding matches caller_os_actor
    if let Some(uid) = input.cuprum_user_id {
        let owner: Option<String> = conn
            .query_row(
                "SELECT os_actor_id FROM cuprum_identities WHERE (cuprum_user_id = ?1 OR username = ?1) AND status = 'active' AND revoked_at IS NULL",
                params![uid],
                |r| r.get(0),
            )
            .optional()?;
        match owner {
            Some(ref actor) if actor == input.caller_os_actor => {}
            _ => {
                return Err(ResourceEnvError::AccessDenied(format!(
                    "caller `{}` is not bound to active Cuprum user `{uid}`",
                    input.caller_os_actor
                )));
            }
        }
    }

    // M1 policy enforcement via existing authoritative policy inspector
    let policy_status =
        inspect_mutation_status(conn, input.caller_os_actor, Some(&proj.project_id))
            .map_err(|e| ResourceEnvError::AccessDenied(e.to_string()))?;
    if matches!(policy_status.effective_mode, MutationMode::Mutation) {
        let decision = evaluate_and_record_mutation(
            conn,
            &EvaluateMutationInput {
                actor: input.caller_os_actor,
                auth_verified: true,
                project_name_or_id: Some(&proj.project_id),
                action: "environment_open",
                capability: "environment_open",
                risk_level: ActionRiskLevel::StandardWrite,
                target: &input.requirements.tool_id,
                approval_id: input.approval_id,
                idempotency_key: input.idempotency_key,
                detail_for_audit: "M7 project environment admission",
            },
        )
        .map_err(|e| ResourceEnvError::AccessDenied(e.to_string()))?;
        if !decision.allowed {
            return Err(ResourceEnvError::AccessDenied(
                "M1 policy denied `environment_open`".into(),
            ));
        }
    } else if matches!(policy_status.effective_mode, MutationMode::Restricted) {
        return Err(ResourceEnvError::AccessDenied(
            "project is in `restricted` lock; opening new resource environments is blocked".into(),
        ));
    }

    let active_envs: u32 = conn
        .query_row(
            "SELECT COUNT(*) FROM project_resource_environments WHERE project_id = ?1 AND state IN ('active', 'queued')",
            params![proj.project_id],
            |r| r.get::<_, i64>(0),
        )?
        .try_into()
        .unwrap_or(0);

    // Run preflight BEFORE touching scheduler
    let mut preflight = preflight_environment_resources(
        input.requirements,
        input.host_capacity,
        input.quota,
        active_envs,
        None,
    )?;

    let env_id = format!("env_{}", Uuid::new_v4().simple());
    let mut allocation_id: Option<String> = None;
    let mut pbs_job_id: Option<String> = None;
    let mut state = "active".to_string();

    if matches!(
        input.requirements.runtime_kind,
        EnvironmentRuntimeKind::OpenPbsAllocation
    ) {
        let Some(sched) = scheduler else {
            let _ = write_resource_audit(
                conn,
                &ResourceAuditEntry {
                    corr: &corr,
                    env_id: Some(&env_id),
                    project_id: &proj.project_id,
                    actor: input.caller_os_actor,
                    event_kind: "scheduler_missing",
                    outcome: "deny",
                    detail: "OpenPBS allocation requested without authoritative scheduler",
                },
            );
            return Err(ResourceEnvError::SchedulerRejected(
                "OpenPBS scheduler authority is unavailable".into(),
            ));
        };
        let digest = input
            .requirements
            .image_digest
            .clone()
            .unwrap_or_else(|| format!("sha256:{}", "0".repeat(64)));
        let idem_raw = input
            .idempotency_key
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("env-{env_id}"));
        let spec = HpcJobSubmissionSpec {
            workload_id: Uuid::new_v4(),
            submitting_user: input.caller_os_actor.to_string(),
            idempotency_key: SubmissionIdempotencyKey::new(&idem_raw)?,
            queue: input.queue_name.to_string(),
            walltime_secs: input.walltime_secs.max(60),
            requested_resources: input.requirements.to_resource_vector(),
            image_digest: digest,
        };
        let job_rec = sched.submit_job(&spec).map_err(|e| {
            let _ = write_resource_audit(
                conn,
                &ResourceAuditEntry {
                    corr: &corr,
                    env_id: Some(&env_id),
                    project_id: &proj.project_id,
                    actor: input.caller_os_actor,
                    event_kind: "scheduler_submit_rejected",
                    outcome: "deny",
                    detail: &e.to_string(),
                },
            );
            ResourceEnvError::SchedulerRejected(e.to_string())
        })?;

        pbs_job_id = job_rec.pbs_job_id.clone();
        let alloc_opt = match job_rec.pbs_job_id.as_deref() {
            Some(raw_id) => sched
                .get_allocation(&hpc_contracts::SchedulerJobId(raw_id.to_string()))
                .map_err(|e| ResourceEnvError::SchedulerRejected(e.to_string()))?,
            None => None,
        };
        if let Some(alloc) = alloc_opt {
            preflight = preflight_environment_resources(
                input.requirements,
                input.host_capacity,
                input.quota,
                active_envs,
                Some(&alloc),
            )?;
            allocation_id = Some(alloc.allocation_id.to_string());
            let now = Timestamp::now().to_string();
            conn.execute(
                "INSERT INTO project_resource_environments (
                    env_id, project_id, owner_os_actor, cuprum_user_id, tool_id, runtime_kind,
                    state, container_name, allocation_id, pbs_job_id, requested_json, allocated_json,
                    observed_json, reserved_json, available_json, podman_policy_json, expires_at, created_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?18)",
                params![
                    env_id,
                    proj.project_id,
                    input.caller_os_actor,
                    input.cuprum_user_id,
                    input.requirements.tool_id,
                    input.requirements.runtime_kind.as_str(),
                    "active",
                    format!("cuprum-{}-{}", proj.project_id, input.requirements.tool_id),
                    allocation_id,
                    pbs_job_id,
                    serde_json::to_string(&preflight.resource_view.requested)?,
                    serde_json::to_string(&preflight.resource_view.scheduler_allocated)?,
                    serde_json::to_string(&preflight.resource_view.observed_used)?,
                    serde_json::to_string(&preflight.resource_view.reserved)?,
                    serde_json::to_string(&preflight.resource_view.available)?,
                    preflight.podman_policy.as_ref().map(serde_json::to_string).transpose()?,
                    input.expires_at,
                    now,
                ],
            )?;
            conn.execute(
                "INSERT INTO resource_allocations (
                    allocation_id, env_id, project_id, owner_os_actor, scheduler_type, pbs_job_id,
                    queue_name, assigned_vnodes_json, allocated_resources_json, resizable, state, created_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, 'openpbs', ?5, ?6, ?7, ?8, 0, 'allocated', ?9, ?9)",
                params![
                    alloc.allocation_id.to_string(),
                    env_id,
                    proj.project_id,
                    input.caller_os_actor,
                    alloc.pbs_job_id,
                    input.queue_name,
                    serde_json::to_string(&alloc.assigned_vnodes)?,
                    serde_json::to_string(&alloc.allocated_resources)?,
                    now,
                ],
            )?;
        } else {
            state = "queued".to_string();
        }
    }

    let already_inserted: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM project_resource_environments WHERE env_id = ?1)",
        params![env_id],
        |r| r.get(0),
    )?;

    if !already_inserted {
        let now = Timestamp::now().to_string();
        let container_name = preflight
            .podman_policy
            .as_ref()
            .map(|_| format!("cuprum-{}-{}", proj.project_id, input.requirements.tool_id));
        conn.execute(
            "INSERT INTO project_resource_environments (
                env_id, project_id, owner_os_actor, cuprum_user_id, tool_id, runtime_kind,
                state, container_name, allocation_id, pbs_job_id, requested_json, allocated_json,
                observed_json, reserved_json, available_json, podman_policy_json, expires_at, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?18)",
            params![
                env_id,
                proj.project_id,
                input.caller_os_actor,
                input.cuprum_user_id,
                input.requirements.tool_id,
                input.requirements.runtime_kind.as_str(),
                state,
                container_name,
                allocation_id,
                pbs_job_id,
                serde_json::to_string(&preflight.resource_view.requested)?,
                serde_json::to_string(&preflight.resource_view.scheduler_allocated)?,
                serde_json::to_string(&preflight.resource_view.observed_used)?,
                serde_json::to_string(&preflight.resource_view.reserved)?,
                serde_json::to_string(&preflight.resource_view.available)?,
                preflight
                    .podman_policy
                    .as_ref()
                    .map(serde_json::to_string)
                    .transpose()?,
                input.expires_at,
                now,
            ],
        )?;
    }

    write_resource_audit(
        conn,
        &ResourceAuditEntry {
            corr: &corr,
            env_id: Some(&env_id),
            project_id: &proj.project_id,
            actor: input.caller_os_actor,
            event_kind: "environment_opened",
            outcome: "allow",
            detail: &format!(
                "tool={} runtime={} state={state}",
                input.requirements.tool_id,
                input.requirements.runtime_kind.as_str()
            ),
        },
    )?;

    // Record requested -> allocated provenance in M2 Graph Context
    let gstore = SqliteGraphContextStore::new(conn);
    if let Ok((req_node, _)) = gstore.upsert_node(
        input.caller_os_actor,
        &proj.project_id,
        &UpsertGraphNodeInput {
            entity_kind: GraphEntityKind::Allocation,
            external_key: &format!("env:{env_id}"),
            label: &format!("Env {} ({})", input.requirements.tool_id, state),
            fact_kind: if allocation_id.is_some() {
                FactKind::Observed
            } else {
                FactKind::Declared
            },
            provenance_source: "resource_env",
            provenance_record_id: &corr,
            confidence: 1.0,
            properties: serde_json::json!({
                "requested_cpu": input.requirements.cpu_cores,
                "requested_memory_bytes": input.requirements.memory_bytes,
                "runtime_kind": input.requirements.runtime_kind.as_str(),
                "allocation_id": allocation_id,
                "pbs_job_id": pbs_job_id,
                "state": state,
            }),
            expires_at: input.expires_at,
        },
    ) {
        if let Some(ref uid) = input.cuprum_user_id {
            if let Ok((user_node, _)) = gstore.upsert_node(
                input.caller_os_actor,
                &proj.project_id,
                &UpsertGraphNodeInput {
                    entity_kind: GraphEntityKind::Artifact,
                    external_key: &format!("actor:{uid}"),
                    label: &format!("Actor {uid}"),
                    fact_kind: FactKind::Observed,
                    provenance_source: "resource_env",
                    provenance_record_id: &corr,
                    confidence: 1.0,
                    properties: serde_json::json!({ "cuprum_user_id": uid }),
                    expires_at: None,
                },
            ) {
                let _ = gstore.upsert_edge(
                    input.caller_os_actor,
                    &proj.project_id,
                    &UpsertGraphEdgeInput {
                        from_node_id: &user_node.node_id,
                        to_node_id: &req_node.node_id,
                        rel_type: "owns_environment",
                        edge_version: 1,
                        fact_kind: FactKind::Observed,
                        provenance_source: "resource_env",
                        provenance_record_id: &corr,
                        confidence: 1.0,
                        properties: serde_json::json!({}),
                        expires_at: input.expires_at,
                    },
                );
            }
        }
    }

    get_project_environment(conn, input.caller_os_actor, &env_id)
}

pub fn get_project_environment(
    conn: &Connection,
    caller_os_actor: &str,
    env_id: &str,
) -> Result<ProjectEnvironmentRecord, ResourceEnvError> {
    let row = conn
        .query_row(
            "SELECT env_id, project_id, owner_os_actor, cuprum_user_id, tool_id, runtime_kind,
                    state, container_name, allocation_id, pbs_job_id, requested_json, allocated_json,
                    observed_json, reserved_json, available_json, podman_policy_json, expires_at, created_at, updated_at
             FROM project_resource_environments WHERE env_id = ?1",
            params![env_id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, Option<String>>(7)?,
                    r.get::<_, Option<String>>(8)?,
                    r.get::<_, Option<String>>(9)?,
                    r.get::<_, String>(10)?,
                    r.get::<_, String>(11)?,
                    r.get::<_, String>(12)?,
                    r.get::<_, String>(13)?,
                    r.get::<_, String>(14)?,
                    r.get::<_, Option<String>>(15)?,
                    r.get::<_, Option<String>>(16)?,
                    r.get::<_, String>(17)?,
                    r.get::<_, String>(18)?,
                ))
            },
        )
        .optional()?
        .ok_or_else(|| ResourceEnvError::NotFound(env_id.to_string()))?;

    if row.2 != caller_os_actor {
        return Err(ResourceEnvError::AccessDenied(format!(
            "environment `{env_id}` belongs to `{}` and cannot be accessed by `{caller_os_actor}`",
            row.2
        )));
    }

    let resource_view = ResourceView {
        requested: serde_json::from_str(&row.10)?,
        scheduler_allocated: serde_json::from_str(&row.11)?,
        observed_used: serde_json::from_str(&row.12)?,
        reserved: serde_json::from_str(&row.13)?,
        available: serde_json::from_str(&row.14)?,
    };
    let podman_policy = row.15.as_deref().map(serde_json::from_str).transpose()?;

    Ok(ProjectEnvironmentRecord {
        env_id: row.0,
        project_id: row.1,
        owner_os_actor: row.2,
        cuprum_user_id: row.3,
        tool_id: row.4,
        runtime_kind: EnvironmentRuntimeKind::parse(&row.5)?,
        state: row.6,
        container_name: row.7,
        allocation_id: row.8,
        pbs_job_id: row.9,
        resource_view,
        podman_policy,
        expires_at: row.16,
        created_at: row.17,
        updated_at: row.18,
    })
}

/// Explicitly refuses live in-place resizing of immutable allocations and records an audit event.
pub fn request_allocation_resize(
    conn: &Connection,
    caller_os_actor: &str,
    env_id: &str,
    new_cpu_cores: u64,
    new_memory_bytes: u64,
) -> Result<ResizeGuidanceReport, ResourceEnvError> {
    let env = get_project_environment(conn, caller_os_actor, env_id)?;
    let corr = format!("resz_{}", Uuid::new_v4().simple());
    let alloc_id = env
        .allocation_id
        .clone()
        .unwrap_or_else(|| format!("env:{env_id}"));
    let explanation = format!(
        "OpenPBS/Cuprum allocations are immutable; cannot dynamically resize `{alloc_id}` to {new_cpu_cores} cores / {new_memory_bytes} bytes in-place. Queue a new allocation or bind a separately approved allocation."
    );
    write_resource_audit(
        conn,
        &ResourceAuditEntry {
            corr: &corr,
            env_id: Some(env_id),
            project_id: &env.project_id,
            actor: caller_os_actor,
            event_kind: "resize_rejected_immutable",
            outcome: "deny",
            detail: &explanation,
        },
    )?;
    Err(ResourceEnvError::ResizeUnsupported {
        allocation_id: alloc_id,
        reason: explanation,
    })
}

pub fn record_environment_telemetry(
    conn: &Connection,
    caller_os_actor: &str,
    env_id: &str,
    observed_used: &MeasuredResourceVector,
    available: &MeasuredResourceVector,
    source: &str,
    max_age_secs: i64,
) -> Result<ProjectEnvironmentRecord, ResourceEnvError> {
    observed_used.validate()?;
    available.validate()?;
    let env = get_project_environment(conn, caller_os_actor, env_id)?;
    let parsed = observed_used
        .cpu_cores
        .measured_at
        .unwrap_or_else(Timestamp::now);
    let measured_at = parsed.to_string();
    let age = Timestamp::now().duration_since(parsed).as_secs();
    if age > max_age_secs.max(1) {
        return Err(ResourceEnvError::StaleTelemetry {
            age_secs: age,
            max_age_secs: max_age_secs.max(1),
        });
    }

    let obs_json = serde_json::to_string(observed_used)?;
    let avail_json = serde_json::to_string(available)?;
    let now = Timestamp::now().to_string();

    conn.execute(
        "UPDATE project_resource_environments SET observed_json = ?2, available_json = ?3, updated_at = ?4 WHERE env_id = ?1",
        params![env_id, obs_json, avail_json, now],
    )?;
    conn.execute(
        "INSERT INTO resource_telemetry_snapshots (env_id, project_id, observed_resources_json, available_resources_json, measured_at, source)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![env_id, env.project_id, obs_json, avail_json, measured_at, source],
    )?;

    let corr = format!("tel_{}", Uuid::new_v4().simple());
    write_resource_audit(
        conn,
        &ResourceAuditEntry {
            corr: &corr,
            env_id: Some(env_id),
            project_id: &env.project_id,
            actor: caller_os_actor,
            event_kind: "telemetry_observed",
            outcome: "allow",
            detail: &format!("source={source}"),
        },
    )?;

    let gstore = SqliteGraphContextStore::new(conn);
    let _ = gstore.upsert_node(
        caller_os_actor,
        &env.project_id,
        &UpsertGraphNodeInput {
            entity_kind: GraphEntityKind::Event,
            external_key: &format!("telemetry:{env_id}"),
            label: &format!("Observed resources for {}", env.tool_id),
            fact_kind: FactKind::Observed,
            provenance_source: source,
            provenance_record_id: &corr,
            confidence: 1.0,
            properties: serde_json::json!({
                "observed_cpu": observed_used.cpu_cores.value,
                "observed_memory_bytes": observed_used.memory_bytes.value,
                "available_cpu": available.cpu_cores.value,
            }),
            expires_at: env.expires_at.as_deref(),
        },
    );

    get_project_environment(conn, caller_os_actor, env_id)
}

pub fn cleanup_project_environment(
    conn: &Connection,
    caller_os_actor: &str,
    env_id: &str,
) -> Result<ProjectEnvironmentRecord, ResourceEnvError> {
    let env = get_project_environment(conn, caller_os_actor, env_id)?;
    let now = Timestamp::now().to_string();
    conn.execute(
        "UPDATE project_resource_environments SET state = 'cleaned_up', updated_at = ?2 WHERE env_id = ?1",
        params![env_id, now],
    )?;
    if let Some(ref aid) = env.allocation_id {
        conn.execute(
            "UPDATE resource_allocations SET state = 'released', updated_at = ?2 WHERE allocation_id = ?1",
            params![aid, now],
        )?;
    }
    let corr = format!("cln_{}", Uuid::new_v4().simple());
    write_resource_audit(
        conn,
        &ResourceAuditEntry {
            corr: &corr,
            env_id: Some(env_id),
            project_id: &env.project_id,
            actor: caller_os_actor,
            event_kind: "environment_cleaned_up",
            outcome: "allow",
            detail: &format!(
                "container={:?} allocation={:?}",
                env.container_name, env.allocation_id
            ),
        },
    )?;
    get_project_environment(conn, caller_os_actor, env_id)
}

pub fn reconcile_orphaned_environments(
    conn: &Connection,
    caller_os_actor: &str,
) -> Result<u64, ResourceEnvError> {
    let now = Timestamp::now().to_string();
    let updated = conn.execute(
        "UPDATE project_resource_environments SET state = 'orphaned_reconciled', updated_at = ?2
         WHERE owner_os_actor = ?1 AND state IN ('active', 'queued') AND expires_at IS NOT NULL AND expires_at <= ?2",
        params![caller_os_actor, now],
    )?;
    Ok(u64::try_from(updated).unwrap_or(0))
}

pub fn list_resource_audit_events(
    conn: &Connection,
    project_id: Option<&str>,
    limit: usize,
) -> Result<Vec<ResourceAuditEventRecord>, ResourceEnvError> {
    let cap = i64::try_from(limit.clamp(1, 200)).unwrap_or(200);
    let mut stmt = conn.prepare(
        "SELECT event_id, correlation_id, env_id, project_id, actor, event_kind, outcome, detail, created_at
         FROM resource_audit_events
         WHERE (?1 IS NULL OR project_id = ?1)
         ORDER BY event_id DESC LIMIT ?2",
    )?;
    let rows = stmt
        .query_map(params![project_id, cap], |r| {
            Ok(ResourceAuditEventRecord {
                event_id: r.get(0)?,
                correlation_id: r.get(1)?,
                env_id: r.get(2)?,
                project_id: r.get(3)?,
                actor: r.get(4)?,
                event_kind: r.get(5)?,
                outcome: r.get(6)?,
                detail: r.get(7)?,
                created_at: r.get(8)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}
