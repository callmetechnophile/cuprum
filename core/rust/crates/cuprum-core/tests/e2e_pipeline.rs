//! End-to-end integration test across Cuprum's Rust core crates.

use colab_manager::ColabCapabilities;
use cuprum_core::CuprumEngine;
use execution_policy::{ExecutionConfirmation, ExecutionEnvironment};
use jiff::Timestamp;
use result_manager::{ArtifactRecord, ExecutionProvenance, MeasuredConsumption};
use scheduler_engine::{HybridWorkflowGraph, JobState, WorkflowStage};
use std::path::PathBuf;
use storage_manager::{BudgetSeverity, StorageUsage, GIB};
use workload_analyzer::WorkloadMetadata;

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
fn end_to_end_simulation_pipeline_storage_and_recovery() {
    let mut engine = CuprumEngine::open(
        &manifest_path(),
        None,
        StorageUsage {
            podman_cache_bytes: 39 * GIB,
            user_projects_bytes: 25 * GIB,
            simulation_results_bytes: 12 * GIB,
            ..Default::default()
        },
    )
    .expect("open CuprumEngine");

    // 1. Storage budget threshold check: 39 -> 41 GB triggers Warning, >50 GB blocks
    let warn_report = engine
        .reserve_staging(2 * GIB)
        .expect("41 GB within budget");
    assert_eq!(warn_report.severity, BudgetSeverity::Warning);
    assert!(engine.reserve_staging(10 * GIB).is_err());

    // 2. Analyze workload and require explicit confirmation
    engine.update_colab_capabilities(ColabCapabilities {
        authenticated: true,
        cpu_available: true,
        gpu_available: true,
        gpu_vram_mb: Some(15360),
        ..Default::default()
    });

    let outcome = engine
        .analyze_and_route(
            &WorkloadMetadata {
                tool_id: "pytorch".to_string(),
                simulation_type: Some("surrogate_training".to_string()),
                project_size_mb: Some(300.0),
                input_file_size_mb: Some(150.0),
                mesh_elements: None,
                mesh_nodes: None,
                timesteps: None,
                iterations: Some(500),
                solver_type: Some("AdamW".to_string()),
                numerical_precision: Some("fp16".to_string()),
                parallel_workers: Some(4),
                gpu_requested: true,
                ..Default::default()
            },
            true,
        )
        .expect("analyze pytorch");

    assert!(outcome.routing.user_confirmation_required);
    assert!(!outcome.routing.execution_started);
    assert!(outcome
        .resolution
        .ordered_tool_ids
        .contains(&"pytorch".to_string()));

    // 3. Confirm execution, advance lifecycle, record provenance
    let job = engine
        .confirm_and_schedule(&ExecutionConfirmation {
            job_id: outcome.routing.job_id,
            selected_environment: ExecutionEnvironment::ColabGpu,
            confirmed_by_user: true,
            allow_fallback: false,
        })
        .expect("confirm job");

    engine.scheduler.start_job(job.job_id).expect("start job");
    engine
        .scheduler
        .update_progress(job.job_id, 60, "Training epoch 3/5")
        .expect("progress");
    let completed = engine.scheduler.complete_job(job.job_id).expect("complete");
    assert_eq!(completed.state, JobState::Completed);

    engine
        .record_provenance(
            job.job_id,
            ExecutionProvenance {
                job_id: job.job_id.to_string(),
                tool_id: "pytorch".to_string(),
                execution_environment: "colab_gpu".to_string(),
                container_image: None,
                completed_at: Timestamp::now(),
                exit_code: 0,
                artifacts: vec![ArtifactRecord {
                    name: "model.pt".to_string(),
                    path: PathBuf::from("results/model.pt"),
                    size_bytes: 1_048_576,
                    sha256: None,
                }],
                measured_consumption: MeasuredConsumption {
                    peak_ram_mb: Some(3800),
                    elapsed_seconds: Some(42.5),
                    output_bytes: Some(1_048_576),
                    measured: true,
                },
                log_path: Some(PathBuf::from("logs/job.log")),
            },
        )
        .expect("record provenance");
    assert!(engine.get_provenance(job.job_id).is_some());

    // 4. Hybrid staged workflow validation
    let wf = HybridWorkflowGraph {
        workflow_id: "tcad-surrogate".to_string(),
        stages: vec![
            WorkflowStage {
                stage_id: "pre".to_string(),
                tool_id: "gmsh".to_string(),
                environment: ExecutionEnvironment::Local,
                input_files: vec!["geo.step".to_string()],
                output_files: vec!["mesh.msh".to_string()],
                dependencies: vec!["gmsh".to_string()],
                estimated_transfer_mb: 15.0,
                checkpoint_enabled: true,
                depends_on_stages: vec![],
            },
            WorkflowStage {
                stage_id: "train".to_string(),
                tool_id: "pytorch".to_string(),
                environment: ExecutionEnvironment::ColabGpu,
                input_files: vec!["mesh.msh".to_string()],
                output_files: vec!["weights.pt".to_string()],
                dependencies: vec!["pytorch".to_string()],
                estimated_transfer_mb: 40.0,
                checkpoint_enabled: true,
                depends_on_stages: vec!["pre".to_string()],
            },
        ],
    };
    engine.validate_hybrid(&wf).expect("valid hybrid workflow");
}
