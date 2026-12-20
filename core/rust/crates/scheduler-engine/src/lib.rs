//! Persistent 12-state SQLite job scheduler and staged hybrid workflow validator.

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
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            ",
        )?;
        let has_os_user = {
            let mut stmt = conn.prepare("PRAGMA table_info(jobs)")?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
            let mut found = false;
            for r in rows {
                if r?.eq_ignore_ascii_case("os_user_id") {
                    found = true;
                }
            }
            found
        };
        if !has_os_user {
            conn.execute(
                "ALTER TABLE jobs ADD COLUMN os_user_id TEXT NOT NULL DEFAULT ''",
                [],
            )?;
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
            "SELECT job_id, tool_id, os_user_id, environment, state, progress_percent, status_message, pid, exit_code, idempotent, created_at, updated_at FROM jobs",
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
            let created_str: String = row.get(10)?;
            let updated_str: String = row.get(11)?;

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
                pid, exit_code, idempotent, created_at, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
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
        let existing = self.jobs.get(&job_id);
        let created_at = existing.map(|j| j.created_at).unwrap_or(now);
        let idempotent = existing.map(|j| j.idempotent).unwrap_or(false);
        let os_user_id = existing.map(|j| j.os_user_id.clone()).unwrap_or_default();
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
            created_at,
            updated_at: now,
        };
        self.jobs.insert(job_id, job.clone());
        let _ = self.persist_job(&job);
        job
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
            job.state = if exit_code == 0 {
                JobState::Completed
            } else {
                JobState::Failed
            };
            job.progress_percent = 100;
            job.status_message = if exit_code == 0 {
                "Completed".to_string()
            } else {
                format!("Failed with exit code {exit_code}")
            };
            job.updated_at = Timestamp::now();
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
}
