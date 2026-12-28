//! Persistent 12-state SQLite job scheduler and staged hybrid workflow validator.

pub mod openpbs;
pub mod slurm;

use execution_policy::ExecutionEnvironment;
use jiff::Timestamp;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error)]
pub enum SchedulerError {
    #[error("job `{0}` not found")]
    JobNotFound(Uuid),
    #[error("dependency job `{0}` not found")]
    DependencyNotFound(Uuid),
    #[error("dependency cycle detected involving job `{0}`")]
    CyclicDependency(Uuid),
    #[error("retry rejected for job `{0}`: {1}")]
    RetryRejected(Uuid, String),
    #[error("invalid state transition for job `{0}` from `{1:?}` to `{2:?}`")]
    InvalidTransition(Uuid, JobState, JobState),
    #[error("workflow graph cannot be safely partitioned: {0}")]
    UnpartitionableWorkflow(String),
    #[error("SQLite job persistence error: {0}")]
    Sqlite(#[from] rusqlite::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Created,
    Analyzed,
    AwaitingConfirmation,
    Validating,
    Preparing,
    Queued,
    Running,
    #[serde(alias = "collecting")]
    Finalizing,
    Completed,
    Failed,
    Cancelled,
    Rejected,
}

impl JobState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Analyzed => "analyzed",
            Self::AwaitingConfirmation => "awaiting_confirmation",
            Self::Validating => "validating",
            Self::Preparing => "preparing",
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Finalizing => "finalizing",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Rejected => "rejected",
        }
    }

    pub fn from_db(s: &str) -> Self {
        match s {
            "created" => Self::Created,
            "analyzed" => Self::Analyzed,
            "awaiting_confirmation" => Self::AwaitingConfirmation,
            "validating" => Self::Validating,
            "preparing" => Self::Preparing,
            "queued" => Self::Queued,
            "running" => Self::Running,
            "finalizing" | "collecting" => Self::Finalizing,
            "completed" => Self::Completed,
            "failed" => Self::Failed,
            "cancelled" => Self::Cancelled,
            "rejected" => Self::Rejected,
            _ => Self::Failed,
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Completed | Self::Failed | Self::Cancelled | Self::Rejected
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkflowStage {
    pub stage_id: String,
    pub tool_id: String,
    pub environment: ExecutionEnvironment,
    pub input_files: Vec<String>,
    pub output_files: Vec<String>,
    pub dependencies: Vec<String>,
    pub estimated_transfer_mb: f64,
    pub checkpoint_enabled: bool,
    pub depends_on_stages: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HybridWorkflowGraph {
    pub workflow_id: String,
    pub stages: Vec<WorkflowStage>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct JobResourceRequest {
    #[serde(default)]
    pub cpu_cores: Option<f64>,
    #[serde(default)]
    pub memory_mb: Option<u64>,
    #[serde(default)]
    pub gpu_required: bool,
    #[serde(default)]
    pub required_devices: Vec<String>,
    #[serde(default)]
    pub allow_hardware_access: bool,
    #[serde(default)]
    pub timeout_secs: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResourceCapacity {
    pub max_cpu_cores: f64,
    pub max_memory_mb: u64,
    pub gpu_slots: usize,
    pub max_concurrent_jobs: usize,
}

impl Default for ResourceCapacity {
    fn default() -> Self {
        Self {
            max_cpu_cores: 4.0,
            max_memory_mb: 8192,
            gpu_slots: 0,
            max_concurrent_jobs: 2,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobSubmission {
    pub tool_id: String,
    #[serde(default)]
    pub os_user_id: String,
    pub environment: ExecutionEnvironment,
    #[serde(default)]
    pub priority: i32,
    #[serde(default)]
    pub depends_on: Vec<Uuid>,
    #[serde(default)]
    pub project_path: Option<String>,
    #[serde(default)]
    pub command: Vec<String>,
    #[serde(default)]
    pub resource_request: JobResourceRequest,
    #[serde(default)]
    pub max_retries: u32,
    #[serde(default)]
    pub idempotent: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct QueueStatusSummary {
    pub total_jobs: usize,
    pub queued_count: usize,
    pub active_count: usize,
    pub completed_count: usize,
    pub failed_count: usize,
    pub cancelled_count: usize,
    pub blocked_by_dependency_count: usize,
    pub used_cpu_cores: f64,
    pub used_memory_mb: u64,
    pub used_gpu_slots: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduledJob {
    pub job_id: Uuid,
    pub tool_id: String,
    #[serde(default)]
    pub os_user_id: String,
    pub environment: ExecutionEnvironment,
    pub state: JobState,
    pub progress_percent: u8,
    pub status_message: String,
    pub pid: Option<u32>,
    pub exit_code: Option<i32>,
    pub idempotent: bool,
    #[serde(default)]
    pub priority: i32,
    #[serde(default)]
    pub depends_on: Vec<Uuid>,
    #[serde(default)]
    pub project_path: Option<String>,
    #[serde(default)]
    pub command: Vec<String>,
    #[serde(default)]
    pub resource_request: JobResourceRequest,
    #[serde(default)]
    pub retry_count: u32,
    #[serde(default)]
    pub max_retries: u32,
    #[serde(default)]
    pub execution_id: Option<String>,
    #[serde(default)]
    pub failure_reason: Option<String>,
    #[serde(default)]
    pub artifact_paths: Vec<String>,
    #[serde(default)]
    pub started_at: Option<Timestamp>,
    #[serde(default)]
    pub completed_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

pub struct SchedulerEngine {
    jobs: HashMap<Uuid, ScheduledJob>,
    conn: Connection,
}

impl Default for SchedulerEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl SchedulerEngine {
    pub fn new() -> Self {
        Self::open(None).expect("in-memory SQLite job store must initialize")
    }

    pub fn open(db_path: Option<&Path>) -> Result<Self, SchedulerError> {
        let conn = match db_path {
            Some(path) => {
                if let Some(parent) = path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let had_data = path.metadata().map(|m| m.len() > 0).unwrap_or(false);
                let c = Connection::open(path)?;
                if had_data {
                    let status: String = c.query_row("PRAGMA quick_check(1)", [], |r| r.get(0))?;
                    if !status.eq_ignore_ascii_case("ok") {
                        return Err(SchedulerError::Sqlite(rusqlite::Error::InvalidQuery));
                    }
                }
                c
            }
            None => Connection::open_in_memory()?,
        };
        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;
             PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;",
        )?;
        conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS jobs (
                job_id TEXT PRIMARY KEY,
                tool_id TEXT NOT NULL,
                os_user_id TEXT NOT NULL DEFAULT '',
                environment TEXT NOT NULL,
                state TEXT NOT NULL,
                progress_percent INTEGER NOT NULL,
                status_message TEXT NOT NULL,
                pid INTEGER,
                exit_code INTEGER,
                idempotent INTEGER NOT NULL DEFAULT 0,
                priority INTEGER NOT NULL DEFAULT 0,
                depends_on_json TEXT NOT NULL DEFAULT '[]',
                project_path TEXT,
                command_json TEXT NOT NULL DEFAULT '[]',
                resource_request_json TEXT NOT NULL DEFAULT '{}',
                retry_count INTEGER NOT NULL DEFAULT 0,
                max_retries INTEGER NOT NULL DEFAULT 0,
                execution_id TEXT,
                failure_reason TEXT,
                artifact_paths_json TEXT NOT NULL DEFAULT '[]',
                started_at TEXT,
                completed_at TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            ",
        )?;
        let existing_cols: HashSet<String> = {
            let mut stmt = conn.prepare("PRAGMA table_info(jobs)")?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
            rows.filter_map(Result::ok)
                .map(|s| s.to_ascii_lowercase())
                .collect()
        };
        for (col, decl) in [
            ("os_user_id", "TEXT NOT NULL DEFAULT ''"),
            ("priority", "INTEGER NOT NULL DEFAULT 0"),
            ("depends_on_json", "TEXT NOT NULL DEFAULT '[]'"),
            ("project_path", "TEXT"),
            ("command_json", "TEXT NOT NULL DEFAULT '[]'"),
            ("resource_request_json", "TEXT NOT NULL DEFAULT '{}'"),
            ("retry_count", "INTEGER NOT NULL DEFAULT 0"),
            ("max_retries", "INTEGER NOT NULL DEFAULT 0"),
            ("execution_id", "TEXT"),
            ("failure_reason", "TEXT"),
            ("artifact_paths_json", "TEXT NOT NULL DEFAULT '[]'"),
            ("started_at", "TEXT"),
            ("completed_at", "TEXT"),
        ] {
            if !existing_cols.contains(col) {
                conn.execute_batch(&format!("ALTER TABLE jobs ADD COLUMN {col} {decl};"))?;
            }
        }

        let mut engine = Self {
            jobs: HashMap::new(),
            conn,
        };
        engine.load_from_sqlite()?;
        Ok(engine)
    }

    fn load_from_sqlite(&mut self) -> Result<(), SchedulerError> {
        let mut stmt = self.conn.prepare(
            "SELECT job_id, tool_id, os_user_id, environment, state, progress_percent,
                    status_message, pid, exit_code, idempotent, priority, depends_on_json,
                    project_path, command_json, resource_request_json, retry_count, max_retries,
                    execution_id, failure_reason, artifact_paths_json, started_at, completed_at,
                    created_at, updated_at
             FROM jobs",
        )?;
        let rows = stmt.query_map([], |row| {
            let job_id_str: String = row.get(0)?;
            let tool_id: String = row.get(1)?;
            let os_user_id: String = row.get(2)?;
            let env_str: String = row.get(3)?;
            let state_str: String = row.get(4)?;
            let progress: i64 = row.get(5)?;
            let status_message: String = row.get(6)?;
            let pid: Option<i64> = row.get(7)?;
            let exit_code: Option<i64> = row.get(8)?;
            let idempotent: i64 = row.get(9)?;
            let priority: i64 = row.get(10)?;
            let deps_raw: String = row.get(11)?;
            let project_path: Option<String> = row.get(12)?;
            let cmd_raw: String = row.get(13)?;
            let req_raw: String = row.get(14)?;
            let retry_count: i64 = row.get(15)?;
            let max_retries: i64 = row.get(16)?;
            let execution_id: Option<String> = row.get(17)?;
            let failure_reason: Option<String> = row.get(18)?;
            let artifacts_raw: String = row.get(19)?;
            let started_raw: Option<String> = row.get(20)?;
            let completed_raw: Option<String> = row.get(21)?;
            let created_str: String = row.get(22)?;
            let updated_str: String = row.get(23)?;

            let job_id = Uuid::parse_str(&job_id_str).unwrap_or_else(|_| Uuid::nil());
            let environment = match env_str.as_str() {
                "colab_cpu" => ExecutionEnvironment::ColabCpu,
                "colab_gpu" => ExecutionEnvironment::ColabGpu,
                "colab_tpu" => ExecutionEnvironment::ColabTpu,
                "hybrid" => ExecutionEnvironment::Hybrid,
                _ => ExecutionEnvironment::Local,
            };
            let created_at = created_str
                .parse::<Timestamp>()
                .unwrap_or_else(|_| Timestamp::now());
            let updated_at = updated_str
                .parse::<Timestamp>()
                .unwrap_or_else(|_| Timestamp::now());

            Ok(ScheduledJob {
                job_id,
                tool_id,
                os_user_id,
                environment,
                state: JobState::from_db(&state_str),
                progress_percent: (progress as u8).min(100),
                status_message,
                pid: pid.map(|p| p as u32),
                exit_code: exit_code.map(|e| e as i32),
                idempotent: idempotent != 0,
                priority: priority.clamp(i32::MIN as i64, i32::MAX as i64) as i32,
                depends_on: serde_json::from_str(&deps_raw).unwrap_or_default(),
                project_path,
                command: serde_json::from_str(&cmd_raw).unwrap_or_default(),
                resource_request: serde_json::from_str(&req_raw).unwrap_or_default(),
                retry_count: retry_count.max(0) as u32,
                max_retries: max_retries.max(0) as u32,
                execution_id,
                failure_reason,
                artifact_paths: serde_json::from_str(&artifacts_raw).unwrap_or_default(),
                started_at: started_raw.and_then(|s| s.parse::<Timestamp>().ok()),
                completed_at: completed_raw.and_then(|s| s.parse::<Timestamp>().ok()),
                created_at,
                updated_at,
            })
        })?;

        for row in rows {
            let job = row?;
            self.jobs.insert(job.job_id, job);
        }
        Ok(())
    }

    fn persist_job(&self, job: &ScheduledJob) -> Result<(), SchedulerError> {
        let env_str = match job.environment {
            ExecutionEnvironment::Local => "local",
            ExecutionEnvironment::ColabCpu => "colab_cpu",
            ExecutionEnvironment::ColabGpu => "colab_gpu",
            ExecutionEnvironment::ColabTpu => "colab_tpu",
            ExecutionEnvironment::Hybrid => "hybrid",
        };
        self.conn.execute(
            "INSERT OR REPLACE INTO jobs (
                job_id, tool_id, os_user_id, environment, state, progress_percent, status_message,
                pid, exit_code, idempotent, priority, depends_on_json, project_path, command_json,
                resource_request_json, retry_count, max_retries, execution_id, failure_reason,
                artifact_paths_json, started_at, completed_at, created_at, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24)",
            params![
                job.job_id.to_string(),
                job.tool_id,
                job.os_user_id,
                env_str,
                job.state.as_str(),
                job.progress_percent as i64,
                job.status_message,
                job.pid.map(|p| p as i64),
                job.exit_code.map(|e| e as i64),
                if job.idempotent { 1_i64 } else { 0_i64 },
                job.priority as i64,
                serde_json::to_string(&job.depends_on).unwrap_or_else(|_| "[]".to_string()),
                job.project_path,
                serde_json::to_string(&job.command).unwrap_or_else(|_| "[]".to_string()),
                serde_json::to_string(&job.resource_request).unwrap_or_else(|_| "{}".to_string()),
                job.retry_count as i64,
                job.max_retries as i64,
                job.execution_id,
                job.failure_reason,
                serde_json::to_string(&job.artifact_paths).unwrap_or_else(|_| "[]".to_string()),
                job.started_at.map(|t| t.to_string()),
                job.completed_at.map(|t| t.to_string()),
                job.created_at.to_string(),
                job.updated_at.to_string(),
            ],
        )?;
        Ok(())
    }

    /// Marks interrupted active jobs as Failed (never auto-restarts non-idempotent simulations).
    pub fn recover_interrupted_jobs(&mut self) -> Result<Vec<Uuid>, SchedulerError> {
        let mut recovered = Vec::new();
        let now = Timestamp::now();
        let ids: Vec<Uuid> = self
            .jobs
            .iter()
            .filter(|(_, j)| {
                matches!(
                    j.state,
                    JobState::Validating
                        | JobState::Preparing
                        | JobState::Running
                        | JobState::Finalizing
                )
            })
            .map(|(id, _)| *id)
            .collect();

        for id in ids {
            if let Some(job) = self.jobs.get_mut(&id) {
                job.state = JobState::Failed;
                job.status_message = if job.idempotent {
                    "Interrupted by daemon restart; eligible for explicit user re-run.".to_string()
                } else {
                    "Interrupted by daemon restart; non-idempotent simulation was not auto-restarted.".to_string()
                };
                job.updated_at = now;
                let snapshot = job.clone();
                let _ = self.persist_job(&snapshot);
                recovered.push(id);
            }
        }
        Ok(recovered)
    }

    pub fn record_analyzed_job(
        &mut self,
        job_id: Uuid,
        tool_id: impl Into<String>,
        idempotent: bool,
    ) -> ScheduledJob {
        self.record_analyzed_job_for_user(job_id, tool_id, "", idempotent)
    }

    pub fn record_analyzed_job_for_user(
        &mut self,
        job_id: Uuid,
        tool_id: impl Into<String>,
        os_user_id: impl Into<String>,
        idempotent: bool,
    ) -> ScheduledJob {
        let now = Timestamp::now();
        let job = ScheduledJob {
            job_id,
            tool_id: tool_id.into(),
            os_user_id: os_user_id.into(),
            environment: ExecutionEnvironment::Local,
            state: JobState::AwaitingConfirmation,
            progress_percent: 0,
            status_message: "Analyzed; awaiting explicit user environment confirmation".to_string(),
            pid: None,
            exit_code: None,
            idempotent,
            priority: 0,
            depends_on: Vec::new(),
            project_path: None,
            command: Vec::new(),
            resource_request: JobResourceRequest::default(),
            retry_count: 0,
            max_retries: 0,
            execution_id: None,
            failure_reason: None,
            artifact_paths: Vec::new(),
            started_at: None,
            completed_at: None,
            created_at: now,
            updated_at: now,
        };
        self.jobs.insert(job_id, job.clone());
        let _ = self.persist_job(&job);
        job
    }

    pub fn reject_job(
        &mut self,
        job_id: Uuid,
        reason: impl Into<String>,
    ) -> Result<ScheduledJob, SchedulerError> {
        let snapshot = {
            let job = self
                .jobs
                .get_mut(&job_id)
                .ok_or(SchedulerError::JobNotFound(job_id))?;
            job.state = JobState::Rejected;
            job.status_message = reason.into();
            job.updated_at = Timestamp::now();
            job.clone()
        };
        self.persist_job(&snapshot)?;
        Ok(snapshot)
    }

    pub fn enqueue_confirmed_job(
        &mut self,
        job_id: Uuid,
        tool_id: impl Into<String>,
        environment: ExecutionEnvironment,
    ) -> ScheduledJob {
        let now = Timestamp::now();
        let existing = self.jobs.get(&job_id).cloned();
        let created_at = existing.as_ref().map(|j| j.created_at).unwrap_or(now);
        let idempotent = existing.as_ref().map(|j| j.idempotent).unwrap_or(false);
        let os_user_id = existing
            .as_ref()
            .map(|j| j.os_user_id.clone())
            .unwrap_or_default();
        let job = ScheduledJob {
            job_id,
            tool_id: tool_id.into(),
            os_user_id,
            environment,
            state: JobState::Queued,
            progress_percent: 10,
            status_message: "Confirmed and queued for execution".to_string(),
            pid: None,
            exit_code: None,
            idempotent,
            priority: existing.as_ref().map(|j| j.priority).unwrap_or(0),
            depends_on: existing
                .as_ref()
                .map(|j| j.depends_on.clone())
                .unwrap_or_default(),
            project_path: existing.as_ref().and_then(|j| j.project_path.clone()),
            command: existing
                .as_ref()
                .map(|j| j.command.clone())
                .unwrap_or_default(),
            resource_request: existing
                .as_ref()
                .map(|j| j.resource_request.clone())
                .unwrap_or_default(),
            retry_count: existing.as_ref().map(|j| j.retry_count).unwrap_or(0),
            max_retries: existing.as_ref().map(|j| j.max_retries).unwrap_or(0),
            execution_id: existing.as_ref().and_then(|j| j.execution_id.clone()),
            failure_reason: None,
            artifact_paths: existing
                .as_ref()
                .map(|j| j.artifact_paths.clone())
                .unwrap_or_default(),
            started_at: existing.as_ref().and_then(|j| j.started_at),
            completed_at: None,
            created_at,
            updated_at: now,
        };
        self.jobs.insert(job_id, job.clone());
        let _ = self.persist_job(&job);
        job
    }

    pub fn submit_job(&mut self, sub: JobSubmission) -> Result<ScheduledJob, SchedulerError> {
        self.submit_job_with_id(Uuid::new_v4(), sub)
    }

    pub fn submit_job_with_id(
        &mut self,
        job_id: Uuid,
        sub: JobSubmission,
    ) -> Result<ScheduledJob, SchedulerError> {
        for dep in &sub.depends_on {
            if *dep == job_id {
                return Err(SchedulerError::CyclicDependency(job_id));
            }
            if !self.jobs.contains_key(dep) {
                return Err(SchedulerError::DependencyNotFound(*dep));
            }
        }
        if !sub.depends_on.is_empty() {
            let mut visited = HashSet::new();
            let mut stack = sub.depends_on.clone();
            while let Some(curr) = stack.pop() {
                if curr == job_id {
                    return Err(SchedulerError::CyclicDependency(job_id));
                }
                if visited.insert(curr) {
                    if let Some(j) = self.jobs.get(&curr) {
                        stack.extend(j.depends_on.iter().copied());
                    }
                }
            }
        }
        let now = Timestamp::now();
        let job = ScheduledJob {
            job_id,
            tool_id: sub.tool_id,
            os_user_id: sub.os_user_id,
            environment: sub.environment,
            state: JobState::Queued,
            progress_percent: 5,
            status_message: if sub.depends_on.is_empty() {
                "Submitted to persistent queue".to_string()
            } else {
                format!(
                    "Queued; waiting for {} dependency job(s)",
                    sub.depends_on.len()
                )
            },
            pid: None,
            exit_code: None,
            idempotent: sub.idempotent,
            priority: sub.priority,
            depends_on: sub.depends_on,
            project_path: sub.project_path,
            command: sub.command,
            resource_request: sub.resource_request,
            retry_count: 0,
            max_retries: sub.max_retries,
            execution_id: None,
            failure_reason: None,
            artifact_paths: Vec::new(),
            started_at: None,
            completed_at: None,
            created_at: now,
            updated_at: now,
        };
        self.jobs.insert(job_id, job.clone());
        self.persist_job(&job)?;
        Ok(job)
    }

    pub fn add_job_dependencies(
        &mut self,
        job_id: Uuid,
        deps: &[Uuid],
    ) -> Result<ScheduledJob, SchedulerError> {
        for dep in deps {
            if *dep == job_id {
                return Err(SchedulerError::CyclicDependency(job_id));
            }
            if !self.jobs.contains_key(dep) {
                return Err(SchedulerError::DependencyNotFound(*dep));
            }
        }
        let mut stack: Vec<Uuid> = deps.to_vec();
        let mut visited = HashSet::new();
        while let Some(curr) = stack.pop() {
            if curr == job_id {
                return Err(SchedulerError::CyclicDependency(job_id));
            }
            if visited.insert(curr) {
                if let Some(j) = self.jobs.get(&curr) {
                    stack.extend(j.depends_on.iter().copied());
                }
            }
        }
        let snapshot = {
            let job = self
                .jobs
                .get_mut(&job_id)
                .ok_or(SchedulerError::JobNotFound(job_id))?;
            for d in deps {
                if !job.depends_on.contains(d) {
                    job.depends_on.push(*d);
                }
            }
            job.updated_at = Timestamp::now();
            job.clone()
        };
        self.persist_job(&snapshot)?;
        Ok(snapshot)
    }

    pub fn dequeue_next_ready_job(
        &mut self,
        cap: &ResourceCapacity,
    ) -> Result<Option<ScheduledJob>, SchedulerError> {
        let now = Timestamp::now();
        let mut blocked_failures: Vec<(Uuid, Uuid)> = Vec::new();
        for (id, j) in &self.jobs {
            if j.state != JobState::Queued {
                continue;
            }
            for dep_id in &j.depends_on {
                if let Some(dep) = self.jobs.get(dep_id) {
                    if matches!(
                        dep.state,
                        JobState::Failed | JobState::Cancelled | JobState::Rejected
                    ) {
                        blocked_failures.push((*id, *dep_id));
                        break;
                    }
                }
            }
        }
        for (id, dep_id) in blocked_failures {
            if let Some(job) = self.jobs.get_mut(&id) {
                job.state = JobState::Failed;
                job.exit_code = Some(-1);
                job.failure_reason = Some(format!(
                    "Upstream dependency job `{dep_id}` did not complete successfully"
                ));
                job.status_message = job.failure_reason.clone().unwrap_or_default();
                job.completed_at = Some(now);
                job.updated_at = now;
                let snap = job.clone();
                let _ = self.persist_job(&snap);
            }
        }

        let mut active_count = 0usize;
        let mut used_cpu = 0.0f64;
        let mut used_mem = 0u64;
        let mut used_gpu = 0usize;
        let mut active_devices: HashSet<String> = HashSet::new();
        for j in self.jobs.values() {
            if matches!(
                j.state,
                JobState::Validating
                    | JobState::Preparing
                    | JobState::Running
                    | JobState::Finalizing
            ) {
                active_count += 1;
                used_cpu += j.resource_request.cpu_cores.unwrap_or(1.0).max(0.0);
                used_mem = used_mem.saturating_add(j.resource_request.memory_mb.unwrap_or(512));
                if j.resource_request.gpu_required {
                    used_gpu += 1;
                }
                for dev in &j.resource_request.required_devices {
                    active_devices.insert(dev.clone());
                }
            }
        }

        if active_count >= cap.max_concurrent_jobs.max(1) {
            return Ok(None);
        }

        let mut candidates: Vec<&ScheduledJob> = self
            .jobs
            .values()
            .filter(|j| {
                if j.state != JobState::Queued {
                    return false;
                }
                let deps_done = j.depends_on.iter().all(|dep_id| {
                    self.jobs
                        .get(dep_id)
                        .is_some_and(|d| d.state == JobState::Completed)
                });
                if !deps_done {
                    return false;
                }
                let req_cpu = j.resource_request.cpu_cores.unwrap_or(1.0).max(0.0);
                let req_mem = j.resource_request.memory_mb.unwrap_or(512);
                let req_gpu = usize::from(j.resource_request.gpu_required);
                if used_cpu + req_cpu > cap.max_cpu_cores + f64::EPSILON && active_count > 0 {
                    return false;
                }
                if used_mem.saturating_add(req_mem) > cap.max_memory_mb && active_count > 0 {
                    return false;
                }
                if j.resource_request.gpu_required
                    && (used_gpu + req_gpu > cap.gpu_slots || cap.gpu_slots == 0)
                {
                    return false;
                }
                if j.resource_request
                    .required_devices
                    .iter()
                    .any(|d| active_devices.contains(d))
                {
                    return false;
                }
                true
            })
            .collect();

        candidates.sort_by(|a, b| {
            b.priority
                .cmp(&a.priority)
                .then_with(|| a.created_at.cmp(&b.created_at))
                .then_with(|| a.job_id.cmp(&b.job_id))
        });

        let Some(chosen_id) = candidates.first().map(|j| j.job_id) else {
            return Ok(None);
        };

        let snapshot = {
            let job = self.jobs.get_mut(&chosen_id).unwrap();
            job.state = JobState::Preparing;
            job.progress_percent = 12;
            job.execution_id = Some(Uuid::new_v4().to_string());
            job.started_at = Some(now);
            job.status_message = "Dequeued for execution".to_string();
            job.updated_at = now;
            job.clone()
        };
        self.persist_job(&snapshot)?;
        Ok(Some(snapshot))
    }

    pub fn retry_job(
        &mut self,
        job_id: Uuid,
        confirmed_non_idempotent: bool,
        auto_retry: bool,
    ) -> Result<ScheduledJob, SchedulerError> {
        let now = Timestamp::now();
        let snapshot = {
            let job = self
                .jobs
                .get_mut(&job_id)
                .ok_or(SchedulerError::JobNotFound(job_id))?;
            if !matches!(job.state, JobState::Failed | JobState::Cancelled) {
                return Err(SchedulerError::RetryRejected(
                    job_id,
                    format!(
                        "Job is in state `{}` and cannot be retried",
                        job.state.as_str()
                    ),
                ));
            }
            if auto_retry && !job.idempotent {
                return Err(SchedulerError::RetryRejected(
                    job_id,
                    "Automatic retry forbidden for non-idempotent job".to_string(),
                ));
            }
            if !job.idempotent && !confirmed_non_idempotent {
                return Err(SchedulerError::RetryRejected(
                    job_id,
                    "Non-idempotent job requires explicit user confirmation to retry".to_string(),
                ));
            }
            if auto_retry && job.retry_count >= job.max_retries {
                return Err(SchedulerError::RetryRejected(
                    job_id,
                    format!(
                        "Retry budget exhausted ({}/{})",
                        job.retry_count, job.max_retries
                    ),
                ));
            }
            job.retry_count = job.retry_count.saturating_add(1);
            job.state = JobState::Queued;
            job.progress_percent = 5;
            job.pid = None;
            job.exit_code = None;
            job.failure_reason = None;
            job.completed_at = None;
            job.status_message = format!("Re-queued (attempt #{})", job.retry_count + 1);
            job.updated_at = now;
            job.clone()
        };
        self.persist_job(&snapshot)?;
        Ok(snapshot)
    }

    pub fn fail_job(
        &mut self,
        job_id: Uuid,
        reason: impl Into<String>,
    ) -> Result<&ScheduledJob, SchedulerError> {
        let reason_str = reason.into();
        let now = Timestamp::now();
        {
            let job = self
                .jobs
                .get_mut(&job_id)
                .ok_or(SchedulerError::JobNotFound(job_id))?;
            if job.state.is_terminal() {
                return Err(SchedulerError::InvalidTransition(
                    job_id,
                    job.state,
                    JobState::Failed,
                ));
            }
            job.state = JobState::Failed;
            job.exit_code = Some(-1);
            job.progress_percent = 100;
            job.failure_reason = Some(reason_str.clone());
            job.status_message = reason_str;
            job.completed_at = Some(now);
            job.updated_at = now;
        }
        let snap = self.jobs.get(&job_id).cloned().unwrap();
        self.persist_job(&snap)?;
        Ok(self.jobs.get(&job_id).unwrap())
    }

    pub fn queue_status(&self) -> QueueStatusSummary {
        let mut summary = QueueStatusSummary {
            total_jobs: self.jobs.len(),
            ..Default::default()
        };
        for j in self.jobs.values() {
            match j.state {
                JobState::Queued => {
                    summary.queued_count += 1;
                    let blocked = !j.depends_on.iter().all(|d| {
                        self.jobs
                            .get(d)
                            .is_some_and(|dep| dep.state == JobState::Completed)
                    });
                    if blocked {
                        summary.blocked_by_dependency_count += 1;
                    }
                }
                JobState::Validating
                | JobState::Preparing
                | JobState::Running
                | JobState::Finalizing => {
                    summary.active_count += 1;
                    summary.used_cpu_cores += j.resource_request.cpu_cores.unwrap_or(1.0).max(0.0);
                    summary.used_memory_mb = summary
                        .used_memory_mb
                        .saturating_add(j.resource_request.memory_mb.unwrap_or(512));
                    if j.resource_request.gpu_required {
                        summary.used_gpu_slots += 1;
                    }
                }
                JobState::Completed => summary.completed_count += 1,
                JobState::Failed | JobState::Rejected => summary.failed_count += 1,
                JobState::Cancelled => summary.cancelled_count += 1,
                JobState::Created | JobState::Analyzed | JobState::AwaitingConfirmation => {}
            }
        }
        summary
    }

    pub fn attach_artifacts_and_failure(
        &mut self,
        job_id: Uuid,
        artifacts: Vec<String>,
        failure_reason: Option<String>,
    ) -> Result<ScheduledJob, SchedulerError> {
        let snapshot = {
            let job = self
                .jobs
                .get_mut(&job_id)
                .ok_or(SchedulerError::JobNotFound(job_id))?;
            if !artifacts.is_empty() {
                job.artifact_paths = artifacts;
            }
            if failure_reason.is_some() {
                job.failure_reason = failure_reason;
            }
            job.updated_at = Timestamp::now();
            job.clone()
        };
        self.persist_job(&snapshot)?;
        Ok(snapshot)
    }

    pub fn transition(
        &mut self,
        job_id: Uuid,
        next_state: JobState,
        percent: u8,
        message: impl Into<String>,
    ) -> Result<ScheduledJob, SchedulerError> {
        let snapshot = {
            let job = self
                .jobs
                .get_mut(&job_id)
                .ok_or(SchedulerError::JobNotFound(job_id))?;
            if job.state.is_terminal() {
                return Err(SchedulerError::InvalidTransition(
                    job_id, job.state, next_state,
                ));
            }
            job.state = next_state;
            job.progress_percent = percent.min(100);
            job.status_message = message.into();
            job.updated_at = Timestamp::now();
            job.clone()
        };
        self.persist_job(&snapshot)?;
        Ok(snapshot)
    }

    pub fn start_job(&mut self, job_id: Uuid) -> Result<&ScheduledJob, SchedulerError> {
        {
            let job = self
                .jobs
                .get_mut(&job_id)
                .ok_or(SchedulerError::JobNotFound(job_id))?;
            if job.state != JobState::Queued && job.state != JobState::Preparing {
                return Err(SchedulerError::InvalidTransition(
                    job_id,
                    job.state,
                    JobState::Running,
                ));
            }
            job.state = JobState::Running;
            job.progress_percent = 25;
            job.status_message = "Running".to_string();
            job.updated_at = Timestamp::now();
        }
        let snap = self.jobs.get(&job_id).cloned().unwrap();
        self.persist_job(&snap)?;
        Ok(self.jobs.get(&job_id).unwrap())
    }

    pub fn attach_process(&mut self, job_id: Uuid, pid: u32) -> Result<(), SchedulerError> {
        let snap = {
            let job = self
                .jobs
                .get_mut(&job_id)
                .ok_or(SchedulerError::JobNotFound(job_id))?;
            job.pid = Some(pid);
            job.updated_at = Timestamp::now();
            job.clone()
        };
        self.persist_job(&snap)?;
        Ok(())
    }

    pub fn update_progress(
        &mut self,
        job_id: Uuid,
        percent: u8,
        message: impl Into<String>,
    ) -> Result<&ScheduledJob, SchedulerError> {
        {
            let job = self
                .jobs
                .get_mut(&job_id)
                .ok_or(SchedulerError::JobNotFound(job_id))?;
            if job.state != JobState::Running
                && job.state != JobState::Preparing
                && job.state != JobState::Finalizing
            {
                return Err(SchedulerError::InvalidTransition(
                    job_id, job.state, job.state,
                ));
            }
            job.progress_percent = percent.min(100);
            job.status_message = message.into();
            job.updated_at = Timestamp::now();
        }
        let snap = self.jobs.get(&job_id).cloned().unwrap();
        self.persist_job(&snap)?;
        Ok(self.jobs.get(&job_id).unwrap())
    }

    pub fn complete_job(&mut self, job_id: Uuid) -> Result<&ScheduledJob, SchedulerError> {
        self.complete_job_with_exit(job_id, 0)
    }

    pub fn complete_job_with_exit(
        &mut self,
        job_id: Uuid,
        exit_code: i32,
    ) -> Result<&ScheduledJob, SchedulerError> {
        {
            let job = self
                .jobs
                .get_mut(&job_id)
                .ok_or(SchedulerError::JobNotFound(job_id))?;
            if job.state != JobState::Running && job.state != JobState::Finalizing {
                return Err(SchedulerError::InvalidTransition(
                    job_id,
                    job.state,
                    JobState::Completed,
                ));
            }
            job.exit_code = Some(exit_code);
            let now = Timestamp::now();
            if exit_code == 0 {
                job.state = JobState::Completed;
                job.failure_reason = None;
            } else {
                job.state = JobState::Failed;
                if job.failure_reason.is_none() {
                    job.failure_reason = Some(format!("Process exited with code {exit_code}"));
                }
            }
            job.progress_percent = 100;
            job.status_message = if exit_code == 0 {
                "Completed".to_string()
            } else {
                format!("Failed with exit code {exit_code}")
            };
            job.completed_at = Some(now);
            job.updated_at = now;
        }
        let snap = self.jobs.get(&job_id).cloned().unwrap();
        self.persist_job(&snap)?;
        Ok(self.jobs.get(&job_id).unwrap())
    }

    pub fn cancel_job(&mut self, job_id: Uuid) -> Result<&ScheduledJob, SchedulerError> {
        {
            let job = self
                .jobs
                .get_mut(&job_id)
                .ok_or(SchedulerError::JobNotFound(job_id))?;
            if job.state.is_terminal() {
                return Err(SchedulerError::InvalidTransition(
                    job_id,
                    job.state,
                    JobState::Cancelled,
                ));
            }
            job.state = JobState::Cancelled;
            job.status_message = "Cancelled by user".to_string();
            job.updated_at = Timestamp::now();
        }
        let snap = self.jobs.get(&job_id).cloned().unwrap();
        self.persist_job(&snap)?;
        Ok(self.jobs.get(&job_id).unwrap())
    }

    pub fn get_job(&self, job_id: Uuid) -> Result<&ScheduledJob, SchedulerError> {
        self.jobs
            .get(&job_id)
            .ok_or(SchedulerError::JobNotFound(job_id))
    }

    pub fn list_jobs(&self) -> Vec<ScheduledJob> {
        let mut jobs: Vec<ScheduledJob> = self.jobs.values().cloned().collect();
        jobs.sort_by(|a, b| {
            b.created_at
                .cmp(&a.created_at)
                .then_with(|| a.job_id.cmp(&b.job_id))
        });
        jobs
    }

    pub fn list_jobs_from_sqlite(db_path: &Path) -> Result<Vec<ScheduledJob>, SchedulerError> {
        let engine = Self::open(Some(db_path))?;
        Ok(engine.list_jobs())
    }
}

pub fn validate_hybrid_workflow(graph: &HybridWorkflowGraph) -> Result<(), SchedulerError> {
    if graph.stages.is_empty() {
        return Err(SchedulerError::UnpartitionableWorkflow(
            "workflow has no stages".to_string(),
        ));
    }
    let stage_ids: HashSet<&str> = graph.stages.iter().map(|s| s.stage_id.as_str()).collect();
    if stage_ids.len() != graph.stages.len() {
        return Err(SchedulerError::UnpartitionableWorkflow(
            "duplicate stage_id in workflow".to_string(),
        ));
    }
    let mut has_local = false;
    let mut has_colab = false;
    for stage in &graph.stages {
        if stage.output_files.is_empty() {
            return Err(SchedulerError::UnpartitionableWorkflow(format!(
                "stage `{}` declares no output_files for stage handoff",
                stage.stage_id
            )));
        }
        for dep in &stage.depends_on_stages {
            if !stage_ids.contains(dep.as_str()) {
                return Err(SchedulerError::UnpartitionableWorkflow(format!(
                    "stage `{}` depends on missing stage `{dep}`",
                    stage.stage_id
                )));
            }
            if dep == &stage.stage_id {
                return Err(SchedulerError::UnpartitionableWorkflow(format!(
                    "stage `{}` cannot depend on itself",
                    stage.stage_id
                )));
            }
        }
        match stage.environment {
            ExecutionEnvironment::Local => has_local = true,
            ExecutionEnvironment::ColabCpu
            | ExecutionEnvironment::ColabGpu
            | ExecutionEnvironment::ColabTpu => has_colab = true,
            ExecutionEnvironment::Hybrid => {
                return Err(SchedulerError::UnpartitionableWorkflow(format!(
                    "individual stage `{}` must target Local or a specific Colab runtime, not Hybrid",
                    stage.stage_id
                )));
            }
        }
    }
    if !(has_local && has_colab) {
        return Err(SchedulerError::UnpartitionableWorkflow(
            "hybrid workflow must contain both local and Colab stages".to_string(),
        ));
    }
    // 3-color DFS cycle detection across multi-node stage dependencies
    let adj: HashMap<&str, &[String]> = graph
        .stages
        .iter()
        .map(|s| (s.stage_id.as_str(), s.depends_on_stages.as_slice()))
        .collect();
    let mut color: HashMap<&str, u8> = HashMap::new(); // 0=unvisited, 1=visiting, 2=done
    fn dfs<'a>(
        node: &'a str,
        adj: &HashMap<&'a str, &'a [String]>,
        color: &mut HashMap<&'a str, u8>,
    ) -> Result<(), SchedulerError> {
        match color.get(node).copied().unwrap_or(0) {
            1 => {
                return Err(SchedulerError::UnpartitionableWorkflow(format!(
                    "cycle detected involving stage `{node}`"
                )))
            }
            2 => return Ok(()),
            _ => {}
        }
        color.insert(node, 1);
        if let Some(deps) = adj.get(node) {
            for dep in *deps {
                dfs(dep.as_str(), adj, color)?;
            }
        }
        color.insert(node, 2);
        Ok(())
    }
    for s in &graph.stages {
        dfs(s.stage_id.as_str(), &adj, &mut color)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persists_jobs_across_restarts_and_marks_interrupted_non_idempotent_failed() {
        let dir = std::env::temp_dir().join(format!("cuprum_sched_{}", Uuid::new_v4()));
        let db = dir.join("jobs.sqlite");

        let job_id = Uuid::new_v4();
        {
            let mut sched = SchedulerEngine::open(Some(&db)).unwrap();
            sched.record_analyzed_job(job_id, "devsim", false);
            sched.enqueue_confirmed_job(job_id, "devsim", ExecutionEnvironment::Local);
            sched.start_job(job_id).unwrap();
            sched.attach_process(job_id, 4242).unwrap();
        }

        // Reopen from disk simulating daemon restart
        let mut reopened = SchedulerEngine::open(Some(&db)).unwrap();
        let loaded = reopened.get_job(job_id).unwrap();
        assert_eq!(loaded.state, JobState::Running);
        assert_eq!(loaded.pid, Some(4242));

        let recovered = reopened.recover_interrupted_jobs().unwrap();
        assert_eq!(recovered, vec![job_id]);
        assert_eq!(reopened.get_job(job_id).unwrap().state, JobState::Failed);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn p1_6_priority_fifo_dag_cycle_capacity_and_retry_recovery() {
        let dir = std::env::temp_dir().join(format!("cuprum_sched_p16_{}", Uuid::new_v4()));
        let db = dir.join("jobs.sqlite");
        let mut sched = SchedulerEngine::open(Some(&db)).unwrap();

        let cap = ResourceCapacity {
            max_cpu_cores: 4.0,
            max_memory_mb: 4096,
            gpu_slots: 1,
            max_concurrent_jobs: 2,
        };

        let low = sched
            .submit_job(JobSubmission {
                tool_id: "iverilog".into(),
                os_user_id: "u1".into(),
                environment: ExecutionEnvironment::Local,
                priority: 1,
                depends_on: vec![],
                project_path: Some("/tmp/p".into()),
                command: vec!["iverilog".into()],
                resource_request: JobResourceRequest {
                    cpu_cores: Some(2.0),
                    memory_mb: Some(1024),
                    ..Default::default()
                },
                max_retries: 1,
                idempotent: true,
            })
            .unwrap();
        let high = sched
            .submit_job(JobSubmission {
                tool_id: "yosys".into(),
                os_user_id: "u1".into(),
                environment: ExecutionEnvironment::Local,
                priority: 10,
                depends_on: vec![],
                project_path: Some("/tmp/p".into()),
                command: vec!["yosys".into()],
                resource_request: JobResourceRequest {
                    cpu_cores: Some(2.0),
                    memory_mb: Some(1024),
                    gpu_required: true,
                    ..Default::default()
                },
                max_retries: 1,
                idempotent: true,
            })
            .unwrap();
        let child = sched
            .submit_job(JobSubmission {
                tool_id: "opensta".into(),
                os_user_id: "u1".into(),
                environment: ExecutionEnvironment::Local,
                priority: 100, // Even high priority waits for dependency!
                depends_on: vec![high.job_id],
                project_path: Some("/tmp/p".into()),
                command: vec!["sta".into()],
                resource_request: JobResourceRequest::default(),
                max_retries: 0,
                idempotent: false,
            })
            .unwrap();

        // Cycle rejection
        let cyc_err = sched.add_job_dependencies(high.job_id, &[child.job_id]);
        assert!(matches!(cyc_err, Err(SchedulerError::CyclicDependency(_))));

        // First dequeue picks `high` (priority 10 > 1, child blocked by high)
        let first = sched.dequeue_next_ready_job(&cap).unwrap().unwrap();
        assert_eq!(first.job_id, high.job_id);
        assert!(first.execution_id.is_some());

        // Second dequeue picks `low` (2.0 + 2.0 <= 4.0)
        let second = sched.dequeue_next_ready_job(&cap).unwrap().unwrap();
        assert_eq!(second.job_id, low.job_id);

        // Complete high -> fail low & test idempotent auto retry -> complete child
        sched.start_job(high.job_id).unwrap();
        sched.complete_job(high.job_id).unwrap();
        sched.start_job(low.job_id).unwrap();
        sched.complete_job_with_exit(low.job_id, 2).unwrap();
        let retried = sched.retry_job(low.job_id, false, true).unwrap();
        assert_eq!(retried.state, JobState::Queued);
        assert_eq!(retried.retry_count, 1);
        assert!(matches!(
            sched.retry_job(low.job_id, false, true),
            Err(SchedulerError::RetryRejected(_, _))
        ));

        let next = sched.dequeue_next_ready_job(&cap).unwrap().unwrap();
        assert_eq!(next.job_id, child.job_id);
        let qstat = sched.queue_status();
        assert_eq!(qstat.completed_count, 1);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
