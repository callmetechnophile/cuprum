//! H6 Resource Accounting & Execution Provenance (`ADR-011`).
//!
//! Strictly separates:
//! - `requested`: user/workload request (`ResourceVector`)
//! - `scheduler_allocated`: OpenPBS-confirmed allocation (`MeasuredResourceVector`)
//! - `observed_used`: runtime cgroup/OS observed consumption (`MeasuredResourceVector`)
//! - `reserved`: host/allocator reservations (`MeasuredResourceVector`)
//! - `available`: allocatable capacity (`MeasuredResourceVector`)
//!
//! Preserves `ResourceQuality::Unknown` (`value: None`) and `ResourceQuality::Stale`
//! without coercing missing values to `0`, persists scheduler/runtime/artifact
//! provenance across retries and SQLite restarts, and enforces a bounded SQLite
//! sample ring while streaming long-horizon metrics to external Prometheus / NDJSON sinks.

use crate::store::verify_local_controller_db_path;
use crate::ControlPlaneError;
use hpc_contracts::{
    is_valid_sha256_ref, ContractError, HpcJobState, MeasuredQuantity, MeasuredResourceVector,
    PersistenceEntityEnvelope, PersistenceEntityType, ResourceQuality, ResourceVector,
    ResourceView, TelemetryQuality, TelemetrySample, TelemetrySource, PROTOCOL_VERSION,
};
use jiff::Timestamp;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;
use std::sync::{Arc, Mutex};
use uuid::Uuid;

/// Default maximum samples retained per `(scope_kind, scope_id, metric_name)` in SQLite.
/// Prevents unbounded SQLite time-series growth (`ADR-011`).
pub const DEFAULT_SAMPLE_RING_CAPACITY: usize = 64;

/// Default staleness threshold (seconds) after which measured samples degrade to `Stale`.
pub const DEFAULT_TELEMETRY_MAX_AGE_SECS: i64 = 90;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountingScope {
    Cluster,
    Node,
    Workload,
}

impl AccountingScope {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cluster => "cluster",
            Self::Node => "node",
            Self::Workload => "workload",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, ControlPlaneError> {
        match raw {
            "cluster" => Ok(Self::Cluster),
            "node" => Ok(Self::Node),
            "workload" => Ok(Self::Workload),
            other => Err(ControlPlaneError::Contract(ContractError::InvalidManifest(
                format!("unknown accounting scope `{other}`"),
            ))),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ResourceViewInputs<'a> {
    pub requested: &'a ResourceVector,
    pub scheduler_allocated: &'a MeasuredResourceVector,
    pub observed_used: &'a MeasuredResourceVector,
    pub reserved: &'a MeasuredResourceVector,
    pub available: &'a MeasuredResourceVector,
    pub now: Timestamp,
    pub max_age_secs: i64,
}

fn degrade_quantity_if_stale(
    q: &MeasuredQuantity,
    now: Timestamp,
    max_age_secs: i64,
) -> Result<MeasuredQuantity, ContractError> {
    q.validate()?;
    if q.quality == ResourceQuality::Unknown || q.value.is_none() {
        return Ok(MeasuredQuantity::unknown(&q.unit));
    }
    let mut out = q.clone();
    if let Some(ts) = q.measured_at {
        let age_secs = now.duration_since(ts).as_secs();
        if age_secs > max_age_secs {
            out.quality = ResourceQuality::Stale;
        }
    }
    Ok(out)
}

fn degrade_vector_if_stale(
    vec: &MeasuredResourceVector,
    now: Timestamp,
    max_age_secs: i64,
) -> Result<MeasuredResourceVector, ContractError> {
    let out = MeasuredResourceVector {
        cpu_cores: degrade_quantity_if_stale(&vec.cpu_cores, now, max_age_secs)?,
        memory_bytes: degrade_quantity_if_stale(&vec.memory_bytes, now, max_age_secs)?,
        gpu_count: degrade_quantity_if_stale(&vec.gpu_count, now, max_age_secs)?,
    };
    out.validate()?;
    Ok(out)
}

/// Builds a validated `ResourceView` keeping Requested, SchedulerAllocated, ObservedUsed,
/// Reserved, and Available strictly separate and preserving Unknown/Stale semantics.
pub fn build_resource_view(inputs: ResourceViewInputs<'_>) -> Result<ResourceView, ContractError> {
    if inputs.max_age_secs < 0 {
        return Err(ContractError::InvalidResourceVector(
            "max_age_secs cannot be negative".into(),
        ));
    }
    inputs.requested.validate()?;
    let view = ResourceView {
        requested: inputs.requested.clone(),
        scheduler_allocated: degrade_vector_if_stale(
            inputs.scheduler_allocated,
            inputs.now,
            inputs.max_age_secs,
        )?,
        observed_used: degrade_vector_if_stale(
            inputs.observed_used,
            inputs.now,
            inputs.max_age_secs,
        )?,
        reserved: degrade_vector_if_stale(inputs.reserved, inputs.now, inputs.max_age_secs)?,
        available: degrade_vector_if_stale(inputs.available, inputs.now, inputs.max_age_secs)?,
    };
    view.validate()?;
    Ok(view)
}

/// Applies explicit Unknown preservation (`value: None`) and staleness degradation
/// on a telemetry sample before persistence or export.
pub fn normalize_telemetry_sample(
    sample: &TelemetrySample,
    now: Timestamp,
    max_age_secs: i64,
) -> Result<TelemetrySample, ContractError> {
    if sample.metric_name.trim().is_empty() || sample.unit.trim().is_empty() {
        return Err(ContractError::InvalidResourceVector(
            "telemetry metric_name and unit cannot be empty".into(),
        ));
    }
    if sample.quality == TelemetryQuality::Unknown && sample.value.is_some() {
        return Err(ContractError::InvalidResourceVector(
            "unknown telemetry quality must not carry a fabricated value".into(),
        ));
    }
    if sample.quality != TelemetryQuality::Unknown && sample.value.is_none() {
        return Err(ContractError::InvalidResourceVector(
            "non-unknown telemetry sample requires a numeric value".into(),
        ));
    }
    let mut out = sample.clone();
    if out.quality != TelemetryQuality::Unknown
        && now.duration_since(out.measured_at).as_secs() > max_age_secs
    {
        out.quality = TelemetryQuality::Stale;
    }
    Ok(out)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoredResourceSample {
    pub id: Uuid,
    pub cluster_id: Uuid,
    pub scope: AccountingScope,
    pub scope_id: Uuid,
    pub sample: TelemetrySample,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactDigestRecord {
    pub id: Uuid,
    pub relative_path: String,
    pub sha256: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone)]
pub struct RegisterWorkloadInput<'a> {
    pub workload_id: Uuid,
    pub cluster_id: Uuid,
    pub submitting_user: &'a str,
    pub idempotency_key: &'a str,
    pub tool_id: &'a str,
    pub tool_version: &'a str,
    pub image_digest: &'a str,
    pub source_revision: &'a str,
    pub requested: &'a ResourceVector,
    pub created_at: Timestamp,
}

#[derive(Debug, Clone)]
pub struct RecordAttemptProvenanceInput<'a> {
    pub workload_id: Uuid,
    pub cluster_id: Uuid,
    pub attempt_number: u32,
    pub submitting_user: &'a str,
    pub pbs_job_id: Option<&'a str>,
    pub raw_pbs_state: Option<&'a str>,
    pub normalized_state: HpcJobState,
    pub assigned_vnodes: &'a [String],
    pub allocated_resources: Option<&'a MeasuredResourceVector>,
    pub node_id: Option<Uuid>,
    pub image_ref: &'a str,
    pub image_digest: &'a str,
    pub tool_id: &'a str,
    pub tool_version: &'a str,
    pub source_revision: &'a str,
    pub artifacts: &'a [ArtifactDigestRecord],
    pub exit_code: Option<i32>,
    pub cleanup_executed: bool,
    pub started_at: Timestamp,
    pub completed_at: Option<Timestamp>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersistedProvenanceRecord {
    pub id: Uuid,
    pub cluster_id: Uuid,
    pub workload_id: Uuid,
    pub attempt_id: Uuid,
    pub attempt_number: u32,
    pub submitting_user: String,
    pub pbs_job_id: Option<String>,
    pub assigned_vnodes: Vec<String>,
    pub image_ref: String,
    pub image_digest: String,
    pub tool_id: String,
    pub tool_version: String,
    pub source_revision: String,
    pub artifacts: Vec<ArtifactDigestRecord>,
    pub exit_code: Option<i32>,
    pub created_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkloadAccountingSummary {
    pub workload_id: Uuid,
    pub cluster_id: Uuid,
    pub submitting_user: String,
    pub tool_id: String,
    pub tool_version: String,
    pub image_digest: String,
    pub source_revision: String,
    pub requested: ResourceVector,
    pub latest_pbs_job_id: Option<String>,
    pub latest_normalized_state: Option<HpcJobState>,
    pub latest_allocated: Option<MeasuredResourceVector>,
    pub attempts: Vec<PersistedProvenanceRecord>,
}

#[derive(Debug, Clone)]
pub struct AccountingLedger {
    conn: Arc<Mutex<Connection>>,
    sample_ring_capacity: usize,
}

fn validate_non_empty_sha256(digest: &str, label: &str) -> Result<(), ControlPlaneError> {
    if !is_valid_sha256_ref(digest) {
        return Err(ControlPlaneError::Contract(ContractError::InvalidDigest(
            format!("{label}: `{digest}`"),
        )));
    }
    Ok(())
}

fn validate_relative_artifact_path(path: &str) -> Result<(), ControlPlaneError> {
    if path.trim().is_empty()
        || path.starts_with('/')
        || path.contains('\0')
        || path.split('/').any(|seg| seg == "..")
    {
        return Err(ControlPlaneError::Contract(ContractError::InvalidMount(
            format!("invalid relative artifact path `{path}`"),
        )));
    }
    Ok(())
}

fn deterministic_uuid(namespace: &str, key: &str) -> Uuid {
    let mut hasher = Sha256::new();
    hasher.update(namespace.as_bytes());
    hasher.update(b":");
    hasher.update(key.as_bytes());
    let digest = hasher.finalize();
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Uuid::from_bytes(bytes)
}

fn parse_ts(raw: &str) -> Result<Timestamp, ControlPlaneError> {
    raw.parse::<Timestamp>().map_err(|e| {
        ControlPlaneError::Contract(ContractError::InvalidManifest(format!(
            "invalid persisted timestamp `{raw}`: {e}"
        )))
    })
}

fn parse_uuid_str(raw: &str) -> Result<Uuid, ControlPlaneError> {
    Uuid::parse_str(raw).map_err(|e| {
        ControlPlaneError::Contract(ContractError::InvalidManifest(format!(
            "invalid persisted UUID `{raw}`: {e}"
        )))
    })
}

fn job_state_from_str(raw: &str) -> Result<HpcJobState, ControlPlaneError> {
    serde_json::from_value(serde_json::Value::String(raw.to_string())).map_err(|e| {
        ControlPlaneError::Contract(ContractError::InvalidManifest(format!(
            "invalid persisted job state `{raw}`: {e}"
        )))
    })
}

fn telemetry_source_as_str(src: TelemetrySource) -> &'static str {
    match src {
        TelemetrySource::Agent => "agent",
        TelemetrySource::Scheduler => "scheduler",
        TelemetrySource::Runtime => "runtime",
        TelemetrySource::Os => "os",
    }
}

fn telemetry_source_from_str(raw: &str) -> Result<TelemetrySource, ControlPlaneError> {
    match raw {
        "agent" => Ok(TelemetrySource::Agent),
        "scheduler" => Ok(TelemetrySource::Scheduler),
        "runtime" => Ok(TelemetrySource::Runtime),
        "os" => Ok(TelemetrySource::Os),
        other => Err(ControlPlaneError::Contract(ContractError::InvalidManifest(
            format!("unknown telemetry source `{other}`"),
        ))),
    }
}

fn telemetry_quality_as_str(q: TelemetryQuality) -> &'static str {
    match q {
        TelemetryQuality::Measured => "measured",
        TelemetryQuality::Estimated => "estimated",
        TelemetryQuality::Stale => "stale",
        TelemetryQuality::Unknown => "unknown",
    }
}

fn telemetry_quality_from_str(raw: &str) -> Result<TelemetryQuality, ControlPlaneError> {
    match raw {
        "measured" => Ok(TelemetryQuality::Measured),
        "estimated" => Ok(TelemetryQuality::Estimated),
        "stale" => Ok(TelemetryQuality::Stale),
        "unknown" => Ok(TelemetryQuality::Unknown),
        other => Err(ControlPlaneError::Contract(ContractError::InvalidManifest(
            format!("unknown telemetry quality `{other}`"),
        ))),
    }
}

impl AccountingLedger {
    /// Opens or initializes the H6 accounting & provenance schema in the controller SQLite DB.
    pub fn open(db_path: &Path) -> Result<Self, ControlPlaneError> {
        Self::open_with_capacity(db_path, DEFAULT_SAMPLE_RING_CAPACITY)
    }

    /// Opens the accounting ledger with an explicit bounded sample ring capacity per metric stream.
    pub fn open_with_capacity(
        db_path: &Path,
        sample_ring_capacity: usize,
    ) -> Result<Self, ControlPlaneError> {
        if sample_ring_capacity == 0 {
            return Err(ControlPlaneError::Contract(
                ContractError::InvalidResourceVector("sample_ring_capacity must be >= 1".into()),
            ));
        }
        verify_local_controller_db_path(db_path)?;
        if let Some(parent) = db_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(db_path)?;
        Self::from_connection(conn, sample_ring_capacity)
    }

    /// Opens an in-memory ledger for deterministic unit/integration testing.
    pub fn open_in_memory(sample_ring_capacity: usize) -> Result<Self, ControlPlaneError> {
        if sample_ring_capacity == 0 {
            return Err(ControlPlaneError::Contract(
                ContractError::InvalidResourceVector("sample_ring_capacity must be >= 1".into()),
            ));
        }
        let conn = Connection::open_in_memory()?;
        Self::from_connection(conn, sample_ring_capacity)
    }

    fn from_connection(
        conn: Connection,
        sample_ring_capacity: usize,
    ) -> Result<Self, ControlPlaneError> {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "busy_timeout", 5000)?;
        Self::migrate(&conn)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            sample_ring_capacity,
        })
    }

    #[must_use]
    pub const fn sample_ring_capacity(&self) -> usize {
        self.sample_ring_capacity
    }

    fn migrate(conn: &Connection) -> Result<(), ControlPlaneError> {
        conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS hpc_workloads (
                workload_id TEXT PRIMARY KEY,
                cluster_id TEXT NOT NULL,
                submitting_user TEXT NOT NULL,
                idempotency_key TEXT NOT NULL UNIQUE,
                tool_id TEXT NOT NULL,
                tool_version TEXT NOT NULL,
                image_digest TEXT NOT NULL,
                source_revision TEXT NOT NULL,
                requested_json TEXT NOT NULL,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS hpc_scheduler_jobs (
                scheduler_job_record_id TEXT PRIMARY KEY,
                workload_id TEXT NOT NULL REFERENCES hpc_workloads(workload_id) ON DELETE CASCADE,
                pbs_job_id TEXT,
                raw_pbs_state TEXT,
                normalized_state TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS hpc_allocations (
                allocation_id TEXT PRIMARY KEY,
                workload_id TEXT NOT NULL REFERENCES hpc_workloads(workload_id) ON DELETE CASCADE,
                pbs_job_id TEXT NOT NULL,
                assigned_vnodes_json TEXT NOT NULL,
                allocated_resources_json TEXT NOT NULL,
                confirmed_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS hpc_execution_attempts (
                attempt_id TEXT PRIMARY KEY,
                workload_id TEXT NOT NULL REFERENCES hpc_workloads(workload_id) ON DELETE CASCADE,
                attempt_number INTEGER NOT NULL,
                pbs_job_id TEXT,
                assigned_vnodes_json TEXT NOT NULL,
                node_id TEXT,
                exit_code INTEGER,
                cleanup_executed INTEGER NOT NULL,
                started_at TEXT NOT NULL,
                completed_at TEXT,
                UNIQUE(workload_id, attempt_number)
            );

            CREATE TABLE IF NOT EXISTS hpc_artifacts (
                artifact_id TEXT PRIMARY KEY,
                workload_id TEXT NOT NULL REFERENCES hpc_workloads(workload_id) ON DELETE CASCADE,
                attempt_id TEXT NOT NULL REFERENCES hpc_execution_attempts(attempt_id) ON DELETE CASCADE,
                relative_path TEXT NOT NULL,
                sha256 TEXT NOT NULL,
                size_bytes INTEGER NOT NULL,
                recorded_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS hpc_provenance_records (
                provenance_id TEXT PRIMARY KEY,
                cluster_id TEXT NOT NULL,
                workload_id TEXT NOT NULL REFERENCES hpc_workloads(workload_id) ON DELETE CASCADE,
                attempt_id TEXT NOT NULL REFERENCES hpc_execution_attempts(attempt_id) ON DELETE CASCADE,
                attempt_number INTEGER NOT NULL,
                submitting_user TEXT NOT NULL,
                pbs_job_id TEXT,
                assigned_vnodes_json TEXT NOT NULL,
                image_ref TEXT NOT NULL,
                image_digest TEXT NOT NULL,
                tool_id TEXT NOT NULL,
                tool_version TEXT NOT NULL,
                source_revision TEXT NOT NULL,
                artifact_sha256_json TEXT NOT NULL,
                exit_code INTEGER,
                created_at TEXT NOT NULL,
                UNIQUE(workload_id, attempt_number)
            );

            CREATE TABLE IF NOT EXISTS hpc_resource_samples (
                sample_id TEXT PRIMARY KEY,
                cluster_id TEXT NOT NULL,
                scope_kind TEXT NOT NULL,
                scope_id TEXT NOT NULL,
                metric_name TEXT NOT NULL,
                value REAL,
                unit TEXT NOT NULL,
                source TEXT NOT NULL,
                quality TEXT NOT NULL,
                measured_at TEXT NOT NULL,
                inserted_seq INTEGER NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_hpc_samples_ring
                ON hpc_resource_samples(scope_kind, scope_id, metric_name, inserted_seq DESC);
            CREATE INDEX IF NOT EXISTS idx_hpc_provenance_workload
                ON hpc_provenance_records(workload_id, attempt_number ASC);
            "#,
        )?;
        Ok(())
    }

    /// Registers an HPC workload with its immutable initial request vector (`Requested`).
    pub fn register_workload(
        &self,
        input: &RegisterWorkloadInput<'_>,
    ) -> Result<(), ControlPlaneError> {
        if input.submitting_user.trim().is_empty()
            || input.idempotency_key.trim().is_empty()
            || input.tool_id.trim().is_empty()
            || input.tool_version.trim().is_empty()
            || input.source_revision.trim().is_empty()
        {
            return Err(ControlPlaneError::Contract(ContractError::InvalidManifest(
                "workload user, idempotency_key, tool_id, tool_version, and source_revision must be non-empty".into(),
            )));
        }
        validate_non_empty_sha256(input.image_digest, "workload.image_digest")?;
        input.requested.validate()?;
        let req_json = serde_json::to_string(input.requested)?;

        let conn = self.conn.lock().expect("accounting lock poisoned");
        conn.execute(
            r#"
            INSERT INTO hpc_workloads (
                workload_id, cluster_id, submitting_user, idempotency_key,
                tool_id, tool_version, image_digest, source_revision, requested_json, created_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
            ON CONFLICT(workload_id) DO NOTHING
            "#,
            params![
                input.workload_id.to_string(),
                input.cluster_id.to_string(),
                input.submitting_user,
                input.idempotency_key,
                input.tool_id,
                input.tool_version,
                input.image_digest,
                input.source_revision,
                req_json,
                input.created_at.to_string(),
            ],
        )?;
        Ok(())
    }

    /// Atomically persists an execution attempt, OpenPBS allocation, artifact hashes, and provenance record.
    pub fn record_attempt_provenance(
        &self,
        input: &RecordAttemptProvenanceInput<'_>,
    ) -> Result<PersistedProvenanceRecord, ControlPlaneError> {
        if input.attempt_number == 0 {
            return Err(ControlPlaneError::Contract(ContractError::InvalidManifest(
                "attempt_number must be >= 1".into(),
            )));
        }
        if input.image_ref.trim().is_empty()
            || input.tool_id.trim().is_empty()
            || input.tool_version.trim().is_empty()
            || input.source_revision.trim().is_empty()
        {
            return Err(ControlPlaneError::Contract(ContractError::InvalidManifest(
                "attempt provenance image_ref, tool_id, tool_version, and source_revision must be non-empty".into(),
            )));
        }
        validate_non_empty_sha256(input.image_digest, "attempt.image_digest")?;
        for art in input.artifacts {
            validate_relative_artifact_path(&art.relative_path)?;
            validate_non_empty_sha256(&art.sha256, &art.relative_path)?;
        }
        if let Some(alloc) = input.allocated_resources {
            alloc.validate()?;
        }

        let attempt_id = deterministic_uuid(
            "hpc_attempt",
            &format!("{}:{}", input.workload_id, input.attempt_number),
        );
        let provenance_id = deterministic_uuid(
            "hpc_provenance",
            &format!("{}:{}", input.workload_id, input.attempt_number),
        );
        let vnodes_json = serde_json::to_string(input.assigned_vnodes)?;
        let artifacts_json = serde_json::to_string(input.artifacts)?;
        let recorded_ts = input.completed_at.unwrap_or(input.started_at);

        let mut conn = self.conn.lock().expect("accounting lock poisoned");
        let tx = conn.transaction()?;

        tx.execute(
            r#"
            INSERT INTO hpc_execution_attempts (
                attempt_id, workload_id, attempt_number, pbs_job_id,
                assigned_vnodes_json, node_id, exit_code, cleanup_executed, started_at, completed_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
            ON CONFLICT(workload_id, attempt_number) DO UPDATE SET
                pbs_job_id = excluded.pbs_job_id,
                assigned_vnodes_json = excluded.assigned_vnodes_json,
                node_id = excluded.node_id,
                exit_code = excluded.exit_code,
                cleanup_executed = excluded.cleanup_executed,
                completed_at = excluded.completed_at
            "#,
            params![
                attempt_id.to_string(),
                input.workload_id.to_string(),
                i64::from(input.attempt_number),
                input.pbs_job_id,
                vnodes_json,
                input.node_id.map(|id| id.to_string()),
                input.exit_code,
                if input.cleanup_executed { 1i64 } else { 0i64 },
                input.started_at.to_string(),
                input.completed_at.map(|ts| ts.to_string()),
            ],
        )?;

        let sched_record_id = deterministic_uuid(
            "hpc_sched_job",
            &format!("{}:{}", input.workload_id, input.attempt_number),
        );
        tx.execute(
            r#"
            INSERT INTO hpc_scheduler_jobs (
                scheduler_job_record_id, workload_id, pbs_job_id, raw_pbs_state, normalized_state, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            ON CONFLICT(scheduler_job_record_id) DO UPDATE SET
                pbs_job_id = excluded.pbs_job_id,
                raw_pbs_state = excluded.raw_pbs_state,
                normalized_state = excluded.normalized_state,
                updated_at = excluded.updated_at
            "#,
            params![
                sched_record_id.to_string(),
                input.workload_id.to_string(),
                input.pbs_job_id,
                input.raw_pbs_state,
                input.normalized_state.to_string(),
                recorded_ts.to_string(),
            ],
        )?;

        if let (Some(pbs_job_id), Some(alloc_vec)) = (input.pbs_job_id, input.allocated_resources) {
            let alloc_id = deterministic_uuid(
                "hpc_allocation",
                &format!("{}:{}", input.workload_id, input.attempt_number),
            );
            let alloc_json = serde_json::to_string(alloc_vec)?;
            tx.execute(
                r#"
                INSERT INTO hpc_allocations (
                    allocation_id, workload_id, pbs_job_id, assigned_vnodes_json, allocated_resources_json, confirmed_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                ON CONFLICT(allocation_id) DO UPDATE SET
                    pbs_job_id = excluded.pbs_job_id,
                    assigned_vnodes_json = excluded.assigned_vnodes_json,
                    allocated_resources_json = excluded.allocated_resources_json,
                    confirmed_at = excluded.confirmed_at
                "#,
                params![
                    alloc_id.to_string(),
                    input.workload_id.to_string(),
                    pbs_job_id,
                    vnodes_json,
                    alloc_json,
                    recorded_ts.to_string(),
                ],
            )?;
        }

        for art in input.artifacts {
            tx.execute(
                r#"
                INSERT INTO hpc_artifacts (
                    artifact_id, workload_id, attempt_id, relative_path, sha256, size_bytes, recorded_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                ON CONFLICT(artifact_id) DO UPDATE SET
                    sha256 = excluded.sha256,
                    size_bytes = excluded.size_bytes,
                    recorded_at = excluded.recorded_at
                "#,
                params![
                    art.id.to_string(),
                    input.workload_id.to_string(),
                    attempt_id.to_string(),
                    art.relative_path,
                    art.sha256,
                    i64::try_from(art.size_bytes).unwrap_or(i64::MAX),
                    recorded_ts.to_string(),
                ],
            )?;
        }

        tx.execute(
            r#"
            INSERT INTO hpc_provenance_records (
                provenance_id, cluster_id, workload_id, attempt_id, attempt_number,
                submitting_user, pbs_job_id, assigned_vnodes_json, image_ref, image_digest,
                tool_id, tool_version, source_revision, artifact_sha256_json, exit_code, created_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
            ON CONFLICT(workload_id, attempt_number) DO UPDATE SET
                pbs_job_id = excluded.pbs_job_id,
                assigned_vnodes_json = excluded.assigned_vnodes_json,
                artifact_sha256_json = excluded.artifact_sha256_json,
                exit_code = excluded.exit_code
            "#,
            params![
                provenance_id.to_string(),
                input.cluster_id.to_string(),
                input.workload_id.to_string(),
                attempt_id.to_string(),
                i64::from(input.attempt_number),
                input.submitting_user,
                input.pbs_job_id,
                vnodes_json,
                input.image_ref,
                input.image_digest,
                input.tool_id,
                input.tool_version,
                input.source_revision,
                artifacts_json,
                input.exit_code,
                recorded_ts.to_string(),
            ],
        )?;

        tx.commit()?;

        Ok(PersistedProvenanceRecord {
            id: provenance_id,
            cluster_id: input.cluster_id,
            workload_id: input.workload_id,
            attempt_id,
            attempt_number: input.attempt_number,
            submitting_user: input.submitting_user.to_string(),
            pbs_job_id: input.pbs_job_id.map(ToString::to_string),
            assigned_vnodes: input.assigned_vnodes.to_vec(),
            image_ref: input.image_ref.to_string(),
            image_digest: input.image_digest.to_string(),
            tool_id: input.tool_id.to_string(),
            tool_version: input.tool_version.to_string(),
            source_revision: input.source_revision.to_string(),
            artifacts: input.artifacts.to_vec(),
            exit_code: input.exit_code,
            created_at: recorded_ts,
        })
    }

    /// Loads all persisted provenance records for a workload across retries in chronological order.
    pub fn list_workload_provenance(
        &self,
        workload_id: Uuid,
    ) -> Result<Vec<PersistedProvenanceRecord>, ControlPlaneError> {
        let conn = self.conn.lock().expect("accounting lock poisoned");
        let mut stmt = conn.prepare(
            r#"
            SELECT provenance_id, cluster_id, workload_id, attempt_id, attempt_number,
                   submitting_user, pbs_job_id, assigned_vnodes_json, image_ref, image_digest,
                   tool_id, tool_version, source_revision, artifact_sha256_json, exit_code, created_at
            FROM hpc_provenance_records
            WHERE workload_id = ?1
            ORDER BY attempt_number ASC
            "#,
        )?;
        let rows = stmt.query_map(params![workload_id.to_string()], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, String>(7)?,
                row.get::<_, String>(8)?,
                row.get::<_, String>(9)?,
                row.get::<_, String>(10)?,
                row.get::<_, String>(11)?,
                row.get::<_, String>(12)?,
                row.get::<_, String>(13)?,
                row.get::<_, Option<i32>>(14)?,
                row.get::<_, String>(15)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (
                pid,
                cid,
                wid,
                aid,
                attempt_num,
                submitting_user,
                pbs_job_id,
                vnodes_json,
                image_ref,
                image_digest,
                tool_id,
                tool_version,
                source_revision,
                artifacts_json,
                exit_code,
                created_raw,
            ) = row?;
            out.push(PersistedProvenanceRecord {
                id: parse_uuid_str(&pid)?,
                cluster_id: parse_uuid_str(&cid)?,
                workload_id: parse_uuid_str(&wid)?,
                attempt_id: parse_uuid_str(&aid)?,
                attempt_number: u32::try_from(attempt_num).unwrap_or(0),
                submitting_user,
                pbs_job_id,
                assigned_vnodes: serde_json::from_str(&vnodes_json)?,
                image_ref,
                image_digest,
                tool_id,
                tool_version,
                source_revision,
                artifacts: serde_json::from_str(&artifacts_json)?,
                exit_code,
                created_at: parse_ts(&created_raw)?,
            });
        }
        Ok(out)
    }

    /// Loads full workload accounting summary separating requested vs. scheduler-allocated vs. provenance attempts.
    pub fn get_workload_summary(
        &self,
        workload_id: Uuid,
    ) -> Result<Option<WorkloadAccountingSummary>, ControlPlaneError> {
        let base = {
            let conn = self.conn.lock().expect("accounting lock poisoned");
            conn.query_row(
                r#"
                SELECT cluster_id, submitting_user, tool_id, tool_version, image_digest, source_revision, requested_json
                FROM hpc_workloads WHERE workload_id = ?1
                "#,
                params![workload_id.to_string()],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, String>(5)?,
                        row.get::<_, String>(6)?,
                    ))
                },
            )
            .optional()?
        };

        let Some((cid, user, tool_id, tool_version, image_digest, source_revision, req_json)) =
            base
        else {
            return Ok(None);
        };

        let (latest_pbs_job_id, latest_normalized_state, latest_allocated) = {
            let conn = self.conn.lock().expect("accounting lock poisoned");
            let sched_row = conn
                .query_row(
                    r#"
                    SELECT pbs_job_id, normalized_state
                    FROM hpc_scheduler_jobs
                    WHERE workload_id = ?1
                    ORDER BY updated_at DESC
                    LIMIT 1
                    "#,
                    params![workload_id.to_string()],
                    |row| Ok((row.get::<_, Option<String>>(0)?, row.get::<_, String>(1)?)),
                )
                .optional()?;
            let alloc_row = conn
                .query_row(
                    r#"
                    SELECT allocated_resources_json
                    FROM hpc_allocations
                    WHERE workload_id = ?1
                    ORDER BY confirmed_at DESC
                    LIMIT 1
                    "#,
                    params![workload_id.to_string()],
                    |row| row.get::<_, String>(0),
                )
                .optional()?;
            let state = match sched_row {
                Some((pbs_id, st_raw)) => (pbs_id, Some(job_state_from_str(&st_raw)?)),
                None => (None, None),
            };
            let alloc = match alloc_row {
                Some(raw) => Some(serde_json::from_str::<MeasuredResourceVector>(&raw)?),
                None => None,
            };
            (state.0, state.1, alloc)
        };

        let attempts = self.list_workload_provenance(workload_id)?;
        Ok(Some(WorkloadAccountingSummary {
            workload_id,
            cluster_id: parse_uuid_str(&cid)?,
            submitting_user: user,
            tool_id,
            tool_version,
            image_digest,
            source_revision,
            requested: serde_json::from_str(&req_json)?,
            latest_pbs_job_id,
            latest_normalized_state,
            latest_allocated,
            attempts,
        }))
    }

    /// Persists a telemetry sample into the bounded SQLite ring buffer (evicting older rows beyond
    /// `sample_ring_capacity` for the same `(scope, scope_id, metric_name)`).
    pub fn record_bounded_sample(
        &self,
        cluster_id: Uuid,
        scope: AccountingScope,
        scope_id: Uuid,
        sample: &TelemetrySample,
        now: Timestamp,
        max_age_secs: i64,
    ) -> Result<StoredResourceSample, ControlPlaneError> {
        let normalized = normalize_telemetry_sample(sample, now, max_age_secs)?;
        let sample_id = Uuid::new_v4();
        let cap = i64::try_from(self.sample_ring_capacity).unwrap_or(i64::MAX);

        let mut conn = self.conn.lock().expect("accounting lock poisoned");
        let tx = conn.transaction()?;

        let next_seq: i64 = tx.query_row(
            r#"
            SELECT COALESCE(MAX(inserted_seq), 0) + 1
            FROM hpc_resource_samples
            WHERE scope_kind = ?1 AND scope_id = ?2 AND metric_name = ?3
            "#,
            params![
                scope.as_str(),
                scope_id.to_string(),
                &normalized.metric_name
            ],
            |row| row.get(0),
        )?;

        tx.execute(
            r#"
            INSERT INTO hpc_resource_samples (
                sample_id, cluster_id, scope_kind, scope_id, metric_name,
                value, unit, source, quality, measured_at, inserted_seq
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
            "#,
            params![
                sample_id.to_string(),
                cluster_id.to_string(),
                scope.as_str(),
                scope_id.to_string(),
                &normalized.metric_name,
                normalized.value,
                &normalized.unit,
                telemetry_source_as_str(normalized.source),
                telemetry_quality_as_str(normalized.quality),
                normalized.measured_at.to_string(),
                next_seq,
            ],
        )?;

        tx.execute(
            r#"
            DELETE FROM hpc_resource_samples
            WHERE scope_kind = ?1 AND scope_id = ?2 AND metric_name = ?3
              AND inserted_seq NOT IN (
                  SELECT inserted_seq FROM hpc_resource_samples
                  WHERE scope_kind = ?1 AND scope_id = ?2 AND metric_name = ?3
                  ORDER BY inserted_seq DESC
                  LIMIT ?4
              )
            "#,
            params![
                scope.as_str(),
                scope_id.to_string(),
                &normalized.metric_name,
                cap
            ],
        )?;

        tx.commit()?;

        Ok(StoredResourceSample {
            id: sample_id,
            cluster_id,
            scope,
            scope_id,
            sample: normalized,
        })
    }

    /// Queries bounded SQLite samples, optionally filtered by `scope_id`.
    pub fn list_samples(
        &self,
        scope_id: Option<Uuid>,
    ) -> Result<Vec<StoredResourceSample>, ControlPlaneError> {
        let conn = self.conn.lock().expect("accounting lock poisoned");
        let (sql, bind_scope): (&str, Option<String>) = match scope_id {
            Some(id) => (
                r#"
                SELECT sample_id, cluster_id, scope_kind, scope_id, metric_name,
                       value, unit, source, quality, measured_at
                FROM hpc_resource_samples
                WHERE scope_id = ?1
                ORDER BY measured_at ASC, inserted_seq ASC
                "#,
                Some(id.to_string()),
            ),
            None => (
                r#"
                SELECT sample_id, cluster_id, scope_kind, scope_id, metric_name,
                       value, unit, source, quality, measured_at
                FROM hpc_resource_samples
                ORDER BY measured_at ASC, inserted_seq ASC
                "#,
                None,
            ),
        };
        let mut stmt = conn.prepare(sql)?;
        let mapper = |row: &rusqlite::Row<'_>| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, Option<f64>>(5)?,
                row.get::<_, String>(6)?,
                row.get::<_, String>(7)?,
                row.get::<_, String>(8)?,
                row.get::<_, String>(9)?,
            ))
        };

        let raw_rows: Vec<_> = match bind_scope {
            Some(id) => stmt
                .query_map(params![id], mapper)?
                .collect::<Result<Vec<_>, _>>()?,
            None => stmt.query_map([], mapper)?.collect::<Result<Vec<_>, _>>()?,
        };

        let mut out = Vec::with_capacity(raw_rows.len());
        for (id_s, cid_s, scope_s, sid_s, metric, val, unit, src_s, qual_s, ts_s) in raw_rows {
            out.push(StoredResourceSample {
                id: parse_uuid_str(&id_s)?,
                cluster_id: parse_uuid_str(&cid_s)?,
                scope: AccountingScope::parse(&scope_s)?,
                scope_id: parse_uuid_str(&sid_s)?,
                sample: TelemetrySample {
                    metric_name: metric,
                    value: val,
                    unit,
                    source: telemetry_source_from_str(&src_s)?,
                    quality: telemetry_quality_from_str(&qual_s)?,
                    measured_at: parse_ts(&ts_s)?,
                },
            });
        }
        Ok(out)
    }

    /// Returns total sample count stored inside SQLite (for verifying bounded cap invariants).
    pub fn count_samples(&self) -> Result<usize, ControlPlaneError> {
        let conn = self.conn.lock().expect("accounting lock poisoned");
        let n: i64 = conn.query_row("SELECT COUNT(*) FROM hpc_resource_samples", [], |row| {
            row.get(0)
        })?;
        Ok(usize::try_from(n).unwrap_or(0))
    }

    /// Wraps a persisted provenance record into the canonical H0 `PersistenceEntityEnvelope`.
    pub fn to_provenance_envelope(
        record: &PersistedProvenanceRecord,
    ) -> Result<PersistenceEntityEnvelope, ControlPlaneError> {
        let artifact_hashes: Vec<String> =
            record.artifacts.iter().map(|a| a.sha256.clone()).collect();
        let envelope = PersistenceEntityEnvelope {
            schema_version: PROTOCOL_VERSION.to_string(),
            cluster_id: record.cluster_id,
            entity_type: PersistenceEntityType::ProvenanceRecord,
            record: serde_json::json!({
                "id": record.id,
                "workload_id": record.workload_id,
                "attempt_id": record.attempt_id,
                "attempt_number": record.attempt_number,
                "submitting_user": record.submitting_user,
                "pbs_job_id": record.pbs_job_id,
                "assigned_vnodes": record.assigned_vnodes,
                "image_ref": record.image_ref,
                "image_digest": record.image_digest,
                "tool_id": record.tool_id,
                "tool_version": record.tool_version,
                "source_revision": record.source_revision,
                "artifact_sha256": artifact_hashes,
                "exit_code": record.exit_code,
                "created_at": record.created_at,
            }),
        };
        envelope.validate()?;
        Ok(envelope)
    }
}

/// Renders latest resource samples to Prometheus / OpenMetrics text exposition format
/// outside SQLite (`ADR-011`). Unknown values (`None`) are exported with `cuprum_hpc_sample_unknown = 1`
/// and NO synthetic zero metric value.
#[must_use]
pub fn render_prometheus_metrics(samples: &[StoredResourceSample]) -> String {
    let mut latest: BTreeMap<(String, String, String), &StoredResourceSample> = BTreeMap::new();
    for item in samples {
        let key = (
            item.scope.as_str().to_string(),
            item.scope_id.to_string(),
            item.sample.metric_name.clone(),
        );
        latest.insert(key, item);
    }

    let mut out = String::new();
    out.push_str("# HELP cuprum_hpc_sample Latest measured HPC resource metric per scope\n");
    out.push_str("# TYPE cuprum_hpc_sample gauge\n");
    out.push_str(
        "# HELP cuprum_hpc_sample_unknown 1 when metric quality is unknown (value omitted)\n",
    );
    out.push_str("# TYPE cuprum_hpc_sample_unknown gauge\n");

    for ((scope_s, scope_id, metric), item) in latest {
        let src = telemetry_source_as_str(item.sample.source);
        let qual = telemetry_quality_as_str(item.sample.quality);
        if let Some(val) = item.sample.value {
            out.push_str(&format!(
                "cuprum_hpc_sample{{cluster_id=\"{}\",scope=\"{scope_s}\",scope_id=\"{scope_id}\",metric=\"{metric}\",unit=\"{}\",source=\"{src}\",quality=\"{qual}\"}} {val}\n",
                item.cluster_id, item.sample.unit
            ));
            out.push_str(&format!(
                "cuprum_hpc_sample_unknown{{cluster_id=\"{}\",scope=\"{scope_s}\",scope_id=\"{scope_id}\",metric=\"{metric}\"}} 0\n",
                item.cluster_id
            ));
        } else {
            out.push_str(&format!(
                "cuprum_hpc_sample_unknown{{cluster_id=\"{}\",scope=\"{scope_s}\",scope_id=\"{scope_id}\",metric=\"{metric}\"}} 1\n",
                item.cluster_id
            ));
        }
    }
    out
}

/// Appends telemetry samples to an external NDJSON file outside SQLite (`ADR-011`).
pub fn append_ndjson_telemetry_sink(
    sink_path: &Path,
    cluster_id: Uuid,
    scope: AccountingScope,
    scope_id: Uuid,
    samples: &[TelemetrySample],
) -> Result<usize, ControlPlaneError> {
    if let Some(parent) = sink_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(sink_path)?;
    for sample in samples {
        let line = serde_json::json!({
            "schema_version": PROTOCOL_VERSION,
            "cluster_id": cluster_id,
            "scope": scope.as_str(),
            "scope_id": scope_id,
            "metric_name": sample.metric_name,
            "value": sample.value,
            "unit": sample.unit,
            "source": sample.source,
            "quality": sample.quality,
            "measured_at": sample.measured_at,
        });
        writeln!(file, "{}", serde_json::to_string(&line)?)?;
    }
    file.flush()?;
    Ok(samples.len())
}
