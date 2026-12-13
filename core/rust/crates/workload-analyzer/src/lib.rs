//! Simulation computational footprint analyzer.
//!
//! Strictly separates static installation footprint, runtime RAM, runtime
//! temporary storage, output artifacts, data transfer overhead, and measured usage.

use registry_engine::ToolRecord;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Confidence {
    High,
    Medium,
    Low,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MetricEstimate<T> {
    pub value: Option<T>,
    pub unit: String,
    pub confidence: Confidence,
    pub estimation_method: String,
    pub measured: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkloadMetadata {
    pub tool_id: String,
    pub simulation_type: Option<String>,
    pub project_size_mb: Option<f64>,
    pub input_file_size_mb: Option<f64>,
    pub mesh_elements: Option<u64>,
    pub mesh_nodes: Option<u64>,
    pub timesteps: Option<u64>,
    pub iterations: Option<u64>,
    pub solver_type: Option<String>,
    pub numerical_precision: Option<String>,
    pub parallel_workers: Option<u32>,
    #[serde(default)]
    pub gpu_requested: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SimulationFootprint {
    pub job_id: Uuid,
    pub tool_id: String,
    pub static_install_mb: MetricEstimate<f64>,
    pub container_overhead_mb: MetricEstimate<f64>,
    pub dependency_overhead_mb: MetricEstimate<f64>,
    pub runtime_ram_mb: MetricEstimate<u64>,
    pub estimated_cpu_cores: MetricEstimate<u32>,
    pub estimated_gpu_vram_mb: MetricEstimate<u64>,
    pub estimated_runtime_seconds: MetricEstimate<u64>,
    pub temporary_storage_mb: MetricEstimate<f64>,
    pub input_size_mb: MetricEstimate<f64>,
    pub output_size_mb: MetricEstimate<f64>,
    pub transfer_size_mb: MetricEstimate<f64>,
    pub total_expected_storage_mb: MetricEstimate<f64>,
}

pub fn analyze_footprint(tool: &ToolRecord, meta: &WorkloadMetadata) -> SimulationFootprint {
    let cpu_cores = meta
        .parallel_workers
        .or(tool.hardware_requirements.minimum_cpu_cores)
        .unwrap_or(2);

    // Conservative heuristic only when mesh/element count or baseline tool RAM is supplied.
    let (ram_val, ram_conf, ram_method) = match (meta.mesh_elements, tool.hardware_requirements.recommended_ram_mb) {
        (Some(elements), base) => {
            let mesh_mb = (elements as f64 * 0.004).ceil() as u64;
            let est = base.unwrap_or(1024).max(mesh_mb);
            (
                Some(est),
                Confidence::Low,
                "heuristic: max(tool_baseline_ram, mesh_elements * 4 KB)".to_string(),
            )
        }
        (None, Some(base)) => (
            Some(base),
            Confidence::Low,
            "registry_baseline: hardware_requirements.recommended_ram_mb".to_string(),
        ),
        (None, None) => (
            None,
            Confidence::Unknown,
            "insufficient_parameters: neither mesh_elements nor baseline RAM available".to_string(),
        ),
    };

    let input_mb = meta.input_file_size_mb.or(meta.project_size_mb);
    let temp_mb = input_mb.map(|v| (v * 1.5).max(64.0));
    let output_mb = input_mb.map(|v| (v * 0.5).max(16.0));
    let transfer_mb = match (input_mb, output_mb) {
        (Some(i), Some(o)) => Some(i + o),
        (Some(i), None) => Some(i),
        _ => None,
    };

    let total_storage_mb = match (
        tool.size.installed_mb,
        tool.size.container_image_mb,
        tool.size.dependency_overhead_mb,
        temp_mb,
        output_mb,
    ) {
        (i, c, d, Some(t), Some(o)) => Some(i.unwrap_or(0.0) + c.unwrap_or(0.0) + d.unwrap_or(0.0) + t + o),
        _ => None,
    };

    SimulationFootprint {
        job_id: Uuid::new_v4(),
        tool_id: tool.tool_id.clone(),
        static_install_mb: MetricEstimate {
            value: tool.size.installed_mb,
            unit: "MB".to_string(),
            confidence: if tool.size.installed_mb.is_some() { Confidence::Medium } else { Confidence::Unknown },
            estimation_method: "registry_static_install".to_string(),
            measured: false,
        },
        container_overhead_mb: MetricEstimate {
            value: tool.size.container_image_mb,
            unit: "MB".to_string(),
            confidence: if tool.size.container_image_mb.is_some() { Confidence::Medium } else { Confidence::Unknown },
            estimation_method: "registry_container_image".to_string(),
            measured: false,
        },
        dependency_overhead_mb: MetricEstimate {
            value: tool.size.dependency_overhead_mb,
            unit: "MB".to_string(),
            confidence: if tool.size.dependency_overhead_mb.is_some() { Confidence::Medium } else { Confidence::Unknown },
            estimation_method: "registry_dependency_overhead".to_string(),
            measured: false,
        },
        runtime_ram_mb: MetricEstimate {
            value: ram_val,
            unit: "MB".to_string(),
            confidence: ram_conf,
            estimation_method: ram_method,
            measured: false,
        },
        estimated_cpu_cores: MetricEstimate {
            value: Some(cpu_cores),
            unit: "cores".to_string(),
            confidence: Confidence::Low,
            estimation_method: "requested_or_tool_minimum_cores".to_string(),
            measured: false,
        },
        estimated_gpu_vram_mb: MetricEstimate {
            value: if meta.gpu_requested || tool.hardware_requirements.gpu_required {
                Some(4096)
            } else {
                None
            },
            unit: "MB".to_string(),
            confidence: if meta.gpu_requested { Confidence::Low } else { Confidence::Unknown },
            estimation_method: "gpu_baseline_when_requested".to_string(),
            measured: false,
        },
        // Never invent precise runtime predictions without historical benchmarks.
        estimated_runtime_seconds: MetricEstimate {
            value: None,
            unit: "seconds".to_string(),
            confidence: Confidence::Unknown,
            estimation_method: "no_historical_benchmark_available".to_string(),
            measured: false,
        },
        temporary_storage_mb: MetricEstimate {
            value: temp_mb,
            unit: "MB".to_string(),
            confidence: if temp_mb.is_some() { Confidence::Low } else { Confidence::Unknown },
            estimation_method: "input_size_1.5x_scratch_heuristic".to_string(),
            measured: false,
        },
        input_size_mb: MetricEstimate {
            value: input_mb,
            unit: "MB".to_string(),
            confidence: if input_mb.is_some() { Confidence::High } else { Confidence::Unknown },
            estimation_method: "workload_input_metadata".to_string(),
            measured: input_mb.is_some(),
        },
        output_size_mb: MetricEstimate {
            value: output_mb,
            unit: "MB".to_string(),
            confidence: if output_mb.is_some() { Confidence::Low } else { Confidence::Unknown },
            estimation_method: "input_size_0.5x_artifact_heuristic".to_string(),
            measured: false,
        },
        transfer_size_mb: MetricEstimate {
            value: transfer_mb,
            unit: "MB".to_string(),
            confidence: if transfer_mb.is_some() { Confidence::Low } else { Confidence::Unknown },
            estimation_method: "sum(input_size, estimated_output_size)".to_string(),
            measured: false,
        },
        total_expected_storage_mb: MetricEstimate {
            value: total_storage_mb,
            unit: "MB".to_string(),
            confidence: if total_storage_mb.is_some() { Confidence::Low } else { Confidence::Unknown },
            estimation_method: "sum(static_disk_and_runtime_disk_excluding_ram)".to_string(),
            measured: false,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use registry_engine::RegistryStore;
    use std::path::PathBuf;

    #[test]
    fn keeps_ram_separate_from_disk_and_never_invents_runtime() {
        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("..")
            .join("..")
            .join("registry")
            .join("data")
            .join("electronics-tools.json");
        let store = RegistryStore::from_json_file(&p, None).unwrap();
        let devsim = store.get_tool("devsim").unwrap();
        let fp = analyze_footprint(
            devsim,
            &WorkloadMetadata {
                tool_id: "devsim".to_string(),
                simulation_type: Some("2d_drift_diffusion".to_string()),
                project_size_mb: Some(200.0),
                input_file_size_mb: Some(100.0),
                mesh_elements: Some(500_000),
                mesh_nodes: None,
                timesteps: Some(100),
                iterations: None,
                solver_type: Some("Newton".to_string()),
                numerical_precision: Some("float64".to_string()),
                parallel_workers: Some(4),
                gpu_requested: false,
            },
        );
        assert_eq!(fp.estimated_runtime_seconds.value, None);
        assert_eq!(fp.runtime_ram_mb.value, Some(4096));
        assert_eq!(fp.temporary_storage_mb.value, Some(150.0));
        assert_ne!(
            fp.runtime_ram_mb.estimation_method,
            fp.temporary_storage_mb.estimation_method
        );
    }
}
