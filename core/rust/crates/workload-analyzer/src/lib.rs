//! Simulation computational footprint analyzer driven by canonical tool_profiles.json.
//!
//! Strictly separates static installation footprint, runtime RAM, runtime
//! temporary storage, output artifacts, data transfer overhead, and measured usage.

use registry_engine::ToolRecord;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use thiserror::Error;
use uuid::Uuid;

pub const DEFAULT_CANONICAL_PROFILES_JSON: &str =
    include_str!("../../../../../workloads/profiles/tool_profiles.json");

#[derive(Debug, Error)]
pub enum AnalyzerError {
    #[error("failed reading workload profiles: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid workload profile JSON: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct CanonicalProfile {
    pub category: String,
    pub adapter: String,
    pub parallelization_support: bool,
    pub baseline_ram_mb: Option<u64>,
    pub ram_mb_per_million_elements: Option<f64>,
    pub temp_storage_multiplier: f64,
    pub output_multiplier: f64,
    pub gpu_supported: bool,
    #[serde(default)]
    pub supported_precision_modes: Vec<String>,
    #[serde(default)]
    pub min_vram_mb: Option<u64>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct CanonicalProfileSet {
    pub schema_version: String,
    pub profiles: HashMap<String, CanonicalProfile>,
}

impl CanonicalProfileSet {
    pub fn load_default() -> Result<Self, AnalyzerError> {
        Ok(serde_json::from_str(DEFAULT_CANONICAL_PROFILES_JSON)?)
    }

    pub fn load_from_path(path: &Path) -> Result<Self, AnalyzerError> {
        let raw = std::fs::read_to_string(path)?;
        Ok(serde_json::from_str(&raw)?)
    }
}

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

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WorkloadMetadata {
    pub tool_id: String,
    pub simulation_type: Option<String>,
    #[serde(default)]
    pub project_path: Option<String>,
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

pub fn measure_directory_mb(path: &Path) -> Option<f64> {
    fn walk_size(dir: &Path) -> u64 {
        let mut total = 0u64;
        let Ok(entries) = std::fs::read_dir(dir) else {
            return 0;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file() {
                if let Ok(meta) = entry.metadata() {
                    total += meta.len();
                }
            } else if p.is_dir() {
                total += walk_size(&p);
            }
        }
        total
    }
    if !path.exists() {
        return None;
    }
    if path.is_file() {
        return path
            .metadata()
            .ok()
            .map(|m| ((m.len() as f64 / (1024.0 * 1024.0)) * 10000.0).round() / 10000.0);
    }
    let bytes = walk_size(path);
    Some(((bytes as f64 / (1024.0 * 1024.0)) * 10000.0).round() / 10000.0)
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

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

pub fn analyze_footprint_with_profiles(
    tool: &ToolRecord,
    meta: &WorkloadMetadata,
    profiles: &CanonicalProfileSet,
) -> SimulationFootprint {
    let profile = profiles.profiles.get(&tool.tool_id);
    let cpu_cores = meta
        .parallel_workers
        .or(tool.hardware_requirements.minimum_cpu_cores);

    let precision_factor = match meta
        .numerical_precision
        .as_deref()
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("fp16" | "bf16" | "float16") => 0.5,
        Some("float128" | "quad") => 2.0,
        _ => 1.0,
    };

    let baseline_ram = profile
        .and_then(|p| p.baseline_ram_mb)
        .or(tool.hardware_requirements.recommended_ram_mb);
    let element_count = meta.mesh_elements.or(meta.mesh_nodes);

    let (ram_val, ram_conf, ram_method) = match (
        element_count,
        profile.and_then(|p| p.ram_mb_per_million_elements),
    ) {
        (Some(elements), Some(ram_per_m)) => {
            let scaled = (elements as f64 / 1_000_000.0) * ram_per_m * precision_factor;
            let est = baseline_ram.unwrap_or(512).max(scaled.round() as u64);
            let adapter = profile.map(|p| p.adapter.as_str()).unwrap_or("generic");
            (
                Some(est),
                Confidence::Medium,
                format!("adapter:{adapter}_mesh_scaling"),
            )
        }
        (_, _) if baseline_ram.is_some() => {
            let adapter = profile.map(|p| p.adapter.as_str()).unwrap_or("generic");
            (
                baseline_ram,
                Confidence::Low,
                format!("profile_baseline:{adapter}"),
            )
        }
        _ => (
            None,
            Confidence::Unknown,
            "insufficient_tool_profile_or_mesh_parameters".to_string(),
        ),
    };

    let measured_project_mb = meta
        .project_path
        .as_deref()
        .map(Path::new)
        .and_then(measure_directory_mb);
    let effective_project_mb = meta.project_size_mb.or(measured_project_mb);
    let input_mb = meta.input_file_size_mb.or(effective_project_mb);
    let temp_mult = profile.map(|p| p.temp_storage_multiplier).unwrap_or(1.5);
    let out_mult = profile.map(|p| p.output_multiplier).unwrap_or(0.5);
    let timestep_factor = match meta.timesteps {
        Some(ts) if ts > 1000 => (1.0 + ((ts - 1000) as f64) / 5000.0).min(4.0),
        _ => 1.0,
    };

    let temp_mb = input_mb.map(|v| round3(v * temp_mult * timestep_factor));
    let output_mb = input_mb.map(|v| round3(v * out_mult * timestep_factor));
    let transfer_mb = match (input_mb, output_mb) {
        (Some(i), Some(o)) => Some(round3(i + o)),
        (Some(i), None) => Some(i),
        _ => None,
    };

    let gpu_req = meta.gpu_requested || tool.hardware_requirements.gpu_required;
    let gpu_supported = profile.map(|p| p.gpu_supported).unwrap_or(false);
    let min_vram = profile.and_then(|p| p.min_vram_mb).unwrap_or(2048);
    let (gpu_val, gpu_conf, gpu_method) = if gpu_req && gpu_supported {
        let vram =
            ((input_mb.unwrap_or(512.0) * 4.0 * precision_factor).max(min_vram as f64)) as u64;
        (
            Some(vram),
            Confidence::Low,
            "gpu_model_and_precision_heuristic".to_string(),
        )
    } else if gpu_req {
        (
            None,
            Confidence::Unknown,
            "unverified_gpu_acceleration".to_string(),
        )
    } else {
        (None, Confidence::Unknown, "gpu_not_requested".to_string())
    };

    let has_all_static_sizes = tool.size.installed_mb.is_some()
        && tool.size.container_image_mb.is_some()
        && tool.size.dependency_overhead_mb.is_some();
    let total_storage_mb = match (temp_mb, output_mb) {
        (Some(t), Some(o)) => Some(round3(
            tool.size.installed_mb.unwrap_or(0.0)
                + tool.size.container_image_mb.unwrap_or(0.0)
                + tool.size.dependency_overhead_mb.unwrap_or(0.0)
                + input_mb.unwrap_or(0.0)
                + t
                + o,
        )),
        _ => None,
    };

    SimulationFootprint {
        job_id: Uuid::new_v4(),
        tool_id: tool.tool_id.clone(),
        static_install_mb: MetricEstimate {
            value: tool.size.installed_mb,
            unit: "MB".to_string(),
            confidence: if tool.size.installed_mb.is_some() {
                Confidence::Medium
            } else {
                Confidence::Unknown
            },
            estimation_method: "registry_size_installed_mb".to_string(),
            measured: false,
        },
        container_overhead_mb: MetricEstimate {
            value: tool.size.container_image_mb,
            unit: "MB".to_string(),
            confidence: if tool.size.container_image_mb.is_some() {
                Confidence::Medium
            } else {
                Confidence::Unknown
            },
            estimation_method: "registry_size_container_image_mb".to_string(),
            measured: false,
        },
        dependency_overhead_mb: MetricEstimate {
            value: tool.size.dependency_overhead_mb,
            unit: "MB".to_string(),
            confidence: if tool.size.dependency_overhead_mb.is_some() {
                Confidence::Medium
            } else {
                Confidence::Unknown
            },
            estimation_method: "registry_size_dependency_overhead_mb".to_string(),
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
            value: cpu_cores,
            unit: "cores".to_string(),
            confidence: if meta.parallel_workers.is_some() {
                Confidence::Medium
            } else if tool.hardware_requirements.minimum_cpu_cores.is_some() {
                Confidence::Low
            } else {
                Confidence::Unknown
            },
            estimation_method: "requested_workers_or_registry_minimum".to_string(),
            measured: false,
        },
        estimated_gpu_vram_mb: MetricEstimate {
            value: gpu_val,
            unit: "MB".to_string(),
            confidence: gpu_conf,
            estimation_method: gpu_method,
            measured: false,
        },
        estimated_runtime_seconds: MetricEstimate {
            value: None,
            unit: "seconds".to_string(),
            confidence: Confidence::Unknown,
            estimation_method: "no_historical_benchmark_data".to_string(),
            measured: false,
        },
        temporary_storage_mb: MetricEstimate {
            value: temp_mb,
            unit: "MB".to_string(),
            confidence: if temp_mb.is_some() {
                Confidence::Low
            } else {
                Confidence::Unknown
            },
            estimation_method: "profile_temp_storage_multiplier".to_string(),
            measured: false,
        },
        input_size_mb: MetricEstimate {
            value: input_mb,
            unit: "MB".to_string(),
            confidence: if input_mb.is_some() {
                Confidence::High
            } else {
                Confidence::Unknown
            },
            estimation_method: "user_supplied_size".to_string(),
            measured: false,
        },
        output_size_mb: MetricEstimate {
            value: output_mb,
            unit: "MB".to_string(),
            confidence: if output_mb.is_some() {
                Confidence::Low
            } else {
                Confidence::Unknown
            },
            estimation_method: "profile_output_multiplier".to_string(),
            measured: false,
        },
        transfer_size_mb: MetricEstimate {
            value: transfer_mb,
            unit: "MB".to_string(),
            confidence: if transfer_mb.is_some() {
                Confidence::Low
            } else {
                Confidence::Unknown
            },
            estimation_method: "input_plus_estimated_output".to_string(),
            measured: false,
        },
        total_expected_storage_mb: MetricEstimate {
            value: total_storage_mb,
            unit: "MB".to_string(),
            confidence: if total_storage_mb.is_some() && has_all_static_sizes {
                Confidence::Medium
            } else if total_storage_mb.is_some() {
                Confidence::Low
            } else {
                Confidence::Unknown
            },
            estimation_method: if has_all_static_sizes {
                "sum_disk_footprints_excluding_ram".to_string()
            } else {
                "partial_sum_unknown_static_omitted".to_string()
            },
            measured: false,
        },
    }
}

pub fn analyze_footprint(tool: &ToolRecord, meta: &WorkloadMetadata) -> SimulationFootprint {
    let profiles = CanonicalProfileSet::load_default().unwrap_or(CanonicalProfileSet {
        schema_version: "1.0".to_string(),
        profiles: HashMap::new(),
    });
    analyze_footprint_with_profiles(tool, meta, &profiles)
}

#[cfg(test)]
mod tests {
    use super::*;
    use registry_engine::RegistryStore;
    use std::path::PathBuf;

    #[test]
    fn matches_golden_canonical_profile_numbers_with_python() {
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
                project_path: None,
                project_size_mb: None,
                input_file_size_mb: Some(40.0),
                mesh_elements: Some(2_000_000),
                mesh_nodes: None,
                timesteps: Some(500),
                iterations: None,
                solver_type: Some("Newton".to_string()),
                numerical_precision: Some("float64".to_string()),
                parallel_workers: Some(4),
                gpu_requested: false,
            },
        );
        assert_eq!(fp.runtime_ram_mb.value, Some(4800));
        assert_eq!(fp.temporary_storage_mb.value, Some(60.0));
        assert_eq!(fp.output_size_mb.value, Some(20.0));
        assert_eq!(fp.total_expected_storage_mb.value, Some(120.0));
        assert_eq!(fp.estimated_runtime_seconds.value, None);
    }

    #[test]
    fn unknown_size_or_gpu_metadata_remains_none_not_zero() {
        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("..")
            .join("..")
            .join("registry")
            .join("data")
            .join("electronics-tools.json");
        let store = RegistryStore::from_json_file(&p, None).unwrap();
        let mut partial = store.get_tool("devsim").unwrap().clone();
        partial.size.installed_mb = None;
        let fp = analyze_footprint(
            &partial,
            &WorkloadMetadata {
                tool_id: "devsim".to_string(),
                simulation_type: Some("2d_drift_diffusion".to_string()),
                project_path: None,
                project_size_mb: None,
                input_file_size_mb: None,
                mesh_elements: None,
                mesh_nodes: None,
                timesteps: None,
                iterations: None,
                solver_type: None,
                numerical_precision: None,
                parallel_workers: None,
                gpu_requested: false,
            },
        );
        assert_eq!(fp.static_install_mb.value, None);
        assert_eq!(fp.container_overhead_mb.value, None);
        assert_eq!(fp.dependency_overhead_mb.value, None);
        assert_eq!(fp.total_expected_storage_mb.value, None);
        assert_eq!(fp.estimated_gpu_vram_mb.value, None);
        assert_eq!(fp.estimated_runtime_seconds.value, None);
    }
}
