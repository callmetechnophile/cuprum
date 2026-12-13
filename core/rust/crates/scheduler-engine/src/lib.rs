//! Job lifecycle scheduler and staged hybrid workflow graph validation.

use chrono::{DateTime, Utc};
use execution_policy::ExecutionEnvironment;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error)]
pub enum SchedulerError {
    #[error("job `{0}` not found")]
    JobNotFound(Uuid),
    #[error("invalid state transition for job `{0}` from `{1:?}`")]
    InvalidTransition(Uuid, JobState),
    #[error("workflow graph cannot be safely partitioned: {0}")]
    UnpartitionableWorkflow(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    PendingConfirmation,
    Queued,
    Running,
    Completed,
    Failed,
    Cancelled,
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
    pub environment: ExecutionEnvironment,
    pub state: JobState,
    pub progress_percent: u8,
    pub status_message: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Default)]
pub struct SchedulerEngine {
    jobs: HashMap<Uuid, ScheduledJob>,
}

impl SchedulerEngine {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn enqueue_confirmed_job(
        &mut self,
        job_id: Uuid,
        tool_id: impl Into<String>,
        environment: ExecutionEnvironment,
    ) -> ScheduledJob {
        let now = Utc::now();
        let job = ScheduledJob {
            job_id,
            tool_id: tool_id.into(),
            environment,
            state: JobState::Queued,
            progress_percent: 0,
            status_message: "Confirmed and queued for execution".to_string(),
            created_at: now,
            updated_at: now,
        };
        self.jobs.insert(job_id, job.clone());
        job
    }

    pub fn start_job(&mut self, job_id: Uuid) -> Result<&ScheduledJob, SchedulerError> {
        let job = self
            .jobs
            .get_mut(&job_id)
            .ok_or(SchedulerError::JobNotFound(job_id))?;
        if job.state != JobState::Queued {
            return Err(SchedulerError::InvalidTransition(job_id, job.state));
        }
        job.state = JobState::Running;
        job.progress_percent = 5;
        job.status_message = "Running".to_string();
        job.updated_at = Utc::now();
        Ok(job)
    }

    pub fn update_progress(
        &mut self,
        job_id: Uuid,
        percent: u8,
        message: impl Into<String>,
    ) -> Result<&ScheduledJob, SchedulerError> {
        let job = self
            .jobs
            .get_mut(&job_id)
            .ok_or(SchedulerError::JobNotFound(job_id))?;
        if job.state != JobState::Running {
            return Err(SchedulerError::InvalidTransition(job_id, job.state));
        }
        job.progress_percent = percent.min(100);
        job.status_message = message.into();
        job.updated_at = Utc::now();
        Ok(job)
    }

    pub fn complete_job(&mut self, job_id: Uuid) -> Result<&ScheduledJob, SchedulerError> {
        let job = self
            .jobs
            .get_mut(&job_id)
            .ok_or(SchedulerError::JobNotFound(job_id))?;
        if job.state != JobState::Running {
            return Err(SchedulerError::InvalidTransition(job_id, job.state));
        }
        job.state = JobState::Completed;
        job.progress_percent = 100;
        job.status_message = "Completed".to_string();
        job.updated_at = Utc::now();
        Ok(job)
    }

    pub fn cancel_job(&mut self, job_id: Uuid) -> Result<&ScheduledJob, SchedulerError> {
        let job = self
            .jobs
            .get_mut(&job_id)
            .ok_or(SchedulerError::JobNotFound(job_id))?;
        match job.state {
            JobState::PendingConfirmation | JobState::Queued | JobState::Running => {
                job.state = JobState::Cancelled;
                job.status_message = "Cancelled by user".to_string();
                job.updated_at = Utc::now();
                Ok(job)
            }
            _ => Err(SchedulerError::InvalidTransition(job_id, job.state)),
        }
    }

    pub fn get_job(&self, job_id: Uuid) -> Result<&ScheduledJob, SchedulerError> {
        self.jobs
            .get(&job_id)
            .ok_or(SchedulerError::JobNotFound(job_id))
    }
}

/// Validates staged hybrid workflows (e.g. Local preprocessing -> Colab compute -> Local postprocessing).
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
    fn validates_staged_hybrid_pipeline_and_cancels_jobs() {
        let graph = HybridWorkflowGraph {
            workflow_id: "wf-1".to_string(),
            stages: vec![
                WorkflowStage {
                    stage_id: "preprocess".to_string(),
                    tool_id: "gmsh".to_string(),
                    environment: ExecutionEnvironment::Local,
                    input_files: vec!["device.geo".to_string()],
                    output_files: vec!["device.msh".to_string()],
                    dependencies: vec!["gmsh".to_string()],
                    estimated_transfer_mb: 20.0,
                    checkpoint_enabled: true,
                    depends_on_stages: vec![],
                },
                WorkflowStage {
                    stage_id: "compute".to_string(),
                    tool_id: "pytorch".to_string(),
                    environment: ExecutionEnvironment::ColabGpu,
                    input_files: vec!["device.msh".to_string()],
                    output_files: vec!["weights.pt".to_string()],
                    dependencies: vec!["pytorch".to_string()],
                    estimated_transfer_mb: 80.0,
                    checkpoint_enabled: true,
                    depends_on_stages: vec!["preprocess".to_string()],
                },
                WorkflowStage {
                    stage_id: "postprocess".to_string(),
                    tool_id: "numpy".to_string(),
                    environment: ExecutionEnvironment::Local,
                    input_files: vec!["weights.pt".to_string()],
                    output_files: vec!["report.csv".to_string()],
                    dependencies: vec!["numpy".to_string()],
                    estimated_transfer_mb: 5.0,
                    checkpoint_enabled: false,
                    depends_on_stages: vec!["compute".to_string()],
                },
            ],
        };
        assert!(validate_hybrid_workflow(&graph).is_ok());

        let mut sched = SchedulerEngine::new();
        let id = Uuid::new_v4();
        sched.enqueue_confirmed_job(id, "devsim", ExecutionEnvironment::Local);
        sched.start_job(id).unwrap();
        let cancelled = sched.cancel_job(id).unwrap();
        assert_eq!(cancelled.state, JobState::Cancelled);
    }
}
