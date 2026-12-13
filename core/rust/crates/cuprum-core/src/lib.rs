//! Authoritative Cuprum core engine composing registry, policy, storage, and scheduling.

use colab_manager::ColabCapabilities;
use container_manager::ContainerManager;
use environment_engine::{discover_local_environment, LocalEnvironmentSnapshot};
use execution_policy::{
    enforce_confirmation, evaluate_routing, ColabCapabilityInput, ExecutionConfirmation,
    PolicyError, RoutingDecision,
};
use registry_engine::{CategoryRecord, MissingMetadataReport, RegistryError, RegistryStore, ToolRecord};
use resolver_engine::{resolve_dependencies, ResolutionPlan, ResolverError};
use result_manager::ExecutionProvenance;
use scheduler_engine::{
    validate_hybrid_workflow, HybridWorkflowGraph, ScheduledJob, SchedulerEngine, SchedulerError,
};
use security_manager::SecurityError;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use storage_manager::{StorageBudgetReport, StorageError, StorageManager, StorageUsage};
use telemetry_engine::{TelemetryLevel, TelemetryLog};
use thiserror::Error;
pub use transfer_manager::{TransferError, TransferItem, TransferManifest};
use uuid::Uuid;
use workload_analyzer::{analyze_footprint, SimulationFootprint, WorkloadMetadata};

#[derive(Debug, Error)]
pub enum CoreError {
    #[error(transparent)]
    Registry(#[from] RegistryError),
    #[error(transparent)]
    Resolver(#[from] ResolverError),
    #[error(transparent)]
    Storage(#[from] StorageError),
    #[error(transparent)]
    Policy(#[from] PolicyError),
    #[error(transparent)]
    Scheduler(#[from] SchedulerError),
    #[error(transparent)]
    Security(#[from] SecurityError),
    #[error("no pending routing decision found for job `{0}`")]
    PendingDecisionNotFound(Uuid),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkloadAnalysisOutcome {
    pub footprint: SimulationFootprint,
    pub routing: RoutingDecision,
    pub resolution: ResolutionPlan,
}

pub struct CuprumEngine {
    pub registry: RegistryStore,
    pub storage: StorageManager,
    pub containers: ContainerManager,
    pub scheduler: SchedulerEngine,
    pub telemetry: TelemetryLog,
    pending_decisions: HashMap<Uuid, (String, RoutingDecision)>,
    provenance_records: HashMap<Uuid, ExecutionProvenance>,
    colab_caps: ColabCapabilities,
}

impl CuprumEngine {
    pub fn open(
        manifest_path: &Path,
        sqlite_db_path: Option<&Path>,
        initial_storage: StorageUsage,
    ) -> Result<Self, CoreError> {
        let registry = RegistryStore::from_json_file(manifest_path, sqlite_db_path)?;
        let mut telemetry = TelemetryLog::new();
        telemetry.record(
            TelemetryLevel::Info,
            "cuprum-core",
            "Initialized Cuprum core engine",
            serde_json::json!({
                "categories": registry.registry().categories.len(),
                "tools": registry.sqlite_tool_count()?,
            }),
        );
        Ok(Self {
            registry,
            storage: StorageManager::new(initial_storage),
            containers: ContainerManager::new(),
            scheduler: SchedulerEngine::new(),
            telemetry,
            pending_decisions: HashMap::new(),
            provenance_records: HashMap::new(),
            colab_caps: ColabCapabilities::default(),
        })
    }

    pub fn update_colab_capabilities(&mut self, caps: ColabCapabilities) {
        self.colab_caps = caps;
    }

    pub fn get_category(&self, category_id: &str) -> Result<&CategoryRecord, CoreError> {
        Ok(self.registry.get_category(category_id)?)
    }

    pub fn get_tool(&self, tool_id: &str) -> Result<&ToolRecord, CoreError> {
        Ok(self.registry.get_tool(tool_id)?)
    }

    pub fn incomplete_registry_records(&self) -> Vec<MissingMetadataReport> {
        self.registry.detect_incomplete_records()
    }

    pub fn inspect_environment(&self) -> LocalEnvironmentSnapshot {
        discover_local_environment()
    }

    pub fn storage_status(&self) -> StorageBudgetReport {
        self.storage.evaluate()
    }

    pub fn reserve_staging(&mut self, bytes: u64) -> Result<StorageBudgetReport, CoreError> {
        Ok(self.storage.reserve_staging(bytes)?)
    }

    pub fn analyze_and_route(
        &mut self,
        meta: &WorkloadMetadata,
        hybrid_supported: bool,
    ) -> Result<WorkloadAnalysisOutcome, CoreError> {
        let tool = self.registry.get_tool(&meta.tool_id)?.clone();
        let resolution =
            resolve_dependencies(&self.registry, &[tool.tool_id.clone()], &HashMap::new())?;
        let footprint = analyze_footprint(&tool, meta);
        let local_env = discover_local_environment();
        let colab_input = ColabCapabilityInput {
            authenticated: self.colab_caps.authenticated,
            cpu_available: self.colab_caps.cpu_available,
            gpu_available: self.colab_caps.gpu_available,
            gpu_vram_mb: self.colab_caps.gpu_vram_mb,
            tpu_available: self.colab_caps.tpu_available,
        };
        let routing = evaluate_routing(&tool, &footprint, &local_env, &colab_input, hybrid_supported);
        self.pending_decisions
            .insert(routing.job_id, (tool.tool_id.clone(), routing.clone()));
        self.telemetry.record(
            TelemetryLevel::Info,
            "workload-analyzer",
            "Analyzed simulation footprint and prepared routing options",
            serde_json::json!({
                "job_id": routing.job_id.to_string(),
                "tool_id": tool.tool_id,
                "recommended": routing.recommended_environment,
            }),
        );
        Ok(WorkloadAnalysisOutcome {
            footprint,
            routing,
            resolution,
        })
    }

    pub fn confirm_and_schedule(
        &mut self,
        confirmation: &ExecutionConfirmation,
    ) -> Result<ScheduledJob, CoreError> {
        let (tool_id, decision) = self
            .pending_decisions
            .get(&confirmation.job_id)
            .ok_or(CoreError::PendingDecisionNotFound(confirmation.job_id))?
            .clone();

        let env = enforce_confirmation(&decision, confirmation)?;
        let budget = self.storage.evaluate();
        if !budget.staging_allowed {
            return Err(CoreError::Storage(StorageError::BudgetExceeded {
                used_bytes: budget.used_cache_bytes,
                requested_bytes: 0,
                limit_bytes: budget.budget_bytes,
            }));
        }

        let job = self
            .scheduler
            .enqueue_confirmed_job(confirmation.job_id, tool_id, env);
        self.pending_decisions.remove(&confirmation.job_id);
        Ok(job)
    }

    pub fn validate_hybrid(&self, graph: &HybridWorkflowGraph) -> Result<(), CoreError> {
        Ok(validate_hybrid_workflow(graph)?)
    }

    pub fn cancel_job(&mut self, job_id: Uuid) -> Result<ScheduledJob, CoreError> {
        Ok(self.scheduler.cancel_job(job_id)?.clone())
    }

    pub fn job_status(&self, job_id: Uuid) -> Result<ScheduledJob, CoreError> {
        Ok(self.scheduler.get_job(job_id)?.clone())
    }

    pub fn record_provenance(
        &mut self,
        job_id: Uuid,
        provenance: ExecutionProvenance,
    ) {
        self.provenance_records.insert(job_id, provenance);
    }

    pub fn get_provenance(&self, job_id: Uuid) -> Option<&ExecutionProvenance> {
        self.provenance_records.get(&job_id)
    }

    pub fn export_registry_json(&self) -> Result<String, CoreError> {
        serde_json::to_string_pretty(self.registry.registry())
            .map_err(|e| CoreError::Registry(RegistryError::Json(e)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use execution_policy::ExecutionEnvironment;
    use std::path::PathBuf;

    fn manifest_path() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("..")
            .join("..")
            .join("registry")
            .join("data")
            .join("electronics-tools.json")
    }

    #[test]
    fn analyzes_requires_confirmation_and_schedules() {
        let mut engine = CuprumEngine::open(
            &manifest_path(),
            None,
            StorageUsage {
                podman_cache_bytes: 0,
                package_cache_bytes: 0,
                staging_bytes: 0,
                user_projects_bytes: 0,
                simulation_results_bytes: 0,
            },
        )
        .expect("open engine");

        let outcome = engine
            .analyze_and_route(
                &WorkloadMetadata {
                    tool_id: "ngspice".to_string(),
                    simulation_type: Some("transient".to_string()),
                    project_size_mb: Some(10.0),
                    input_file_size_mb: Some(2.0),
                    mesh_elements: None,
                    mesh_nodes: None,
                    timesteps: Some(1000),
                    iterations: None,
                    solver_type: Some("Gear".to_string()),
                    numerical_precision: Some("float64".to_string()),
                    parallel_workers: Some(2),
                    gpu_requested: false,
                },
                false,
            )
            .expect("analyze ngspice");

        assert!(outcome.routing.user_confirmation_required);
        assert!(!outcome.routing.execution_started);
        assert_eq!(
            outcome.routing.recommended_environment,
            Some(ExecutionEnvironment::Local)
        );

        let job = engine
            .confirm_and_schedule(&ExecutionConfirmation {
                job_id: outcome.routing.job_id,
                selected_environment: ExecutionEnvironment::Local,
                confirmed_by_user: true,
                allow_fallback: false,
            })
            .expect("confirm and schedule");
        assert_eq!(job.environment, ExecutionEnvironment::Local);
    }
}
