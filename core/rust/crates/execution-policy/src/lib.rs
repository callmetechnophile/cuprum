//! Mandatory environment confirmation, routing evaluation, and silent-fallback prevention.

use environment_engine::LocalEnvironmentSnapshot;
use registry_engine::ToolRecord;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;
use workload_analyzer::SimulationFootprint;

#[derive(Debug, Error)]
pub enum PolicyError {
    #[error("explicit user confirmation is required before executing job `{0}`")]
    ConfirmationRequired(Uuid),
    #[error("environment `{selected:?}` is incompatible for `{tool_id}`: {reason}")]
    IncompatibleEnvironment {
        tool_id: String,
        selected: ExecutionEnvironment,
        reason: String,
    },
    #[error("silent fallback from `{from:?}` to `{to:?}` is strictly prohibited")]
    SilentFallbackProhibited {
        from: ExecutionEnvironment,
        to: ExecutionEnvironment,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionEnvironment {
    Local,
    ColabCpu,
    ColabGpu,
    ColabTpu,
    Hybrid,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ColabCapabilityInput {
    pub authenticated: bool,
    pub cpu_available: bool,
    pub gpu_available: bool,
    pub gpu_vram_mb: Option<u64>,
    pub tpu_available: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnvironmentOption {
    pub environment: ExecutionEnvironment,
    pub compatible: bool,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoutingDecision {
    pub job_id: Uuid,
    pub prompt: String,
    pub recommended_environment: Option<ExecutionEnvironment>,
    pub recommendation_reason: String,
    pub options: Vec<EnvironmentOption>,
    pub user_confirmation_required: bool,
    pub execution_started: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecutionConfirmation {
    pub job_id: Uuid,
    pub selected_environment: ExecutionEnvironment,
    pub confirmed_by_user: bool,
    pub allow_fallback: bool,
}

pub fn evaluate_routing(
    tool: &ToolRecord,
    footprint: &SimulationFootprint,
    local_env: &LocalEnvironmentSnapshot,
    colab_env: &ColabCapabilityInput,
    hybrid_supported: bool,
) -> RoutingDecision {
    let mut options = Vec::new();

    // 1. Local evaluation
    let local_compat = evaluate_local(tool, footprint, local_env);
    options.push(local_compat.clone());

    // 2. Colab CPU
    let colab_cpu = evaluate_colab_cpu(tool, colab_env);
    options.push(colab_cpu.clone());

    // 3. Colab GPU
    let colab_gpu = evaluate_colab_gpu(tool, footprint, colab_env);
    options.push(colab_gpu.clone());

    // 4. Colab TPU
    let colab_tpu = evaluate_colab_tpu(tool, colab_env);
    options.push(colab_tpu);

    // 5. Hybrid
    let hybrid_opt = if hybrid_supported
        && tool.execution.supported_modes.iter().any(|m| m == "hybrid")
    {
        EnvironmentOption {
            environment: ExecutionEnvironment::Hybrid,
            compatible: local_compat.compatible && colab_env.authenticated,
            reason: if local_compat.compatible && colab_env.authenticated {
                "Staged local preprocessing -> Colab compute -> local postprocessing is supported."
                    .to_string()
            } else {
                "Hybrid mode requires both local execution readiness and authenticated Colab access."
                    .to_string()
            },
        }
    } else {
        EnvironmentOption {
            environment: ExecutionEnvironment::Hybrid,
            compatible: false,
            reason: "Tool or workflow is not defined as a safe partitioned hybrid workflow."
                .to_string(),
        }
    };
    options.push(hybrid_opt);

    let (recommended, reason) = select_recommendation(&options, footprint, local_env);

    RoutingDecision {
        job_id: footprint.job_id,
        prompt: "Where do you want to run this simulation?".to_string(),
        recommended_environment: recommended,
        recommendation_reason: reason,
        options,
        user_confirmation_required: true,
        execution_started: false,
    }
}

fn evaluate_local(
    tool: &ToolRecord,
    footprint: &SimulationFootprint,
    local_env: &LocalEnvironmentSnapshot,
) -> EnvironmentOption {
    if !tool.execution.supported_modes.iter().any(|m| m == "local") {
        return EnvironmentOption {
            environment: ExecutionEnvironment::Local,
            compatible: false,
            reason: "Tool registry does not list local execution support.".to_string(),
        };
    }

    let local_arch = environment_engine::CanonicalArch::parse(&local_env.architecture);
    if !local_arch.is_supported() {
        return EnvironmentOption {
            environment: ExecutionEnvironment::Local,
            compatible: false,
            reason: format!(
                "Local execution architecture `{}` is unknown or unsupported.",
                local_env.architecture
            ),
        };
    }
    if !tool.hardware_requirements.architecture.is_empty()
        && !tool
            .hardware_requirements
            .architecture
            .iter()
            .any(|a| local_arch.matches_tool_arch(a))
    {
        return EnvironmentOption {
            environment: ExecutionEnvironment::Local,
            compatible: false,
            reason: format!(
                "Tool `{}` does not support local execution architecture `{}` (supported: {}).",
                tool.tool_id,
                local_arch.canonical_id(),
                tool.hardware_requirements.architecture.join(", ")
            ),
        };
    }

    let gpu_demanded = tool.hardware_requirements.gpu_required
        || footprint.estimated_gpu_vram_mb.value.is_some()
        || footprint.estimated_gpu_vram_mb.estimation_method == "unverified_gpu_acceleration";
    if let (Some(req_vram), Some(gpu)) = (footprint.estimated_gpu_vram_mb.value, &local_env.gpu) {
        if let Some(avail_vram) = gpu.vram_total_mb {
            if avail_vram < req_vram {
                return EnvironmentOption {
                    environment: ExecutionEnvironment::Local,
                    compatible: false,
                    reason: format!(
                        "Insufficient local GPU VRAM ({avail_vram} MB available, {req_vram} MB estimated)."
                    ),
                };
            }
        }
    } else if gpu_demanded && local_env.gpu.is_none() {
        return EnvironmentOption {
            environment: ExecutionEnvironment::Local,
            compatible: false,
            reason:
                "GPU acceleration requested or required, but no local NVIDIA/CUDA GPU was detected."
                    .to_string(),
        };
    }

    if let (Some(req_disk_mb), Some(avail_disk_mb)) = (
        footprint.total_expected_storage_mb.value,
        local_env.available_disk_mb,
    ) {
        if (avail_disk_mb as f64) < req_disk_mb {
            return EnvironmentOption {
                environment: ExecutionEnvironment::Local,
                compatible: false,
                reason: format!(
                    "Insufficient local workspace disk space ({avail_disk_mb} MB available, {req_disk_mb:.1} MB estimated)."
                ),
            };
        }
    }

    if let (Some(req_ram), Some(avail_ram)) =
        (footprint.runtime_ram_mb.value, local_env.available_ram_mb)
    {
        if avail_ram < req_ram {
            return EnvironmentOption {
                environment: ExecutionEnvironment::Local,
                compatible: false,
                reason: format!(
                    "Insufficient local available RAM ({avail_ram} MB available, {req_ram} MB estimated)."
                ),
            };
        }
    }

    if tool.container.gui_required && !local_env.gui_display_available {
        return EnvironmentOption {
            environment: ExecutionEnvironment::Local,
            compatible: false,
            reason: "Tool requires GUI display (X11/Wayland/WSLg), but no local display socket was detected."
                .to_string(),
        };
    }

    if !tool.container.hardware_access.is_empty() {
        for req in &tool.container.hardware_access {
            let lower = req.trim().to_ascii_lowercase();
            let needs_usb = matches!(lower.as_str(), "usb" | "jtag" | "swd" | "fpga" | "sdr");
            let needs_serial = lower == "serial";
            if needs_usb
                && local_env
                    .runtime_compatibility
                    .iter()
                    .any(|s| s == "usb_unavailable")
            {
                return EnvironmentOption {
                    environment: ExecutionEnvironment::Local,
                    compatible: false,
                    reason: format!(
                        "Tool `{}` requires USB/probe passthrough ({}) which is unavailable on this host/WSL2 kernel.",
                        tool.tool_id,
                        tool.container.hardware_access.join(", ")
                    ),
                };
            }
            if needs_serial
                && !local_env
                    .runtime_compatibility
                    .iter()
                    .any(|s| s == "serial_port" || s == "usb_bus")
            {
                return EnvironmentOption {
                    environment: ExecutionEnvironment::Local,
                    compatible: false,
                    reason: format!(
                        "Tool `{}` requires serial device passthrough, and no serial or USB bus was detected.",
                        tool.tool_id
                    ),
                };
            }
            if lower == "network"
                && local_env
                    .runtime_compatibility
                    .iter()
                    .any(|s| s == "netns_unavailable")
            {
                return EnvironmentOption {
                    environment: ExecutionEnvironment::Local,
                    compatible: false,
                    reason: format!(
                        "Tool `{}` requires network capability, which is unavailable without network namespaces.",
                        tool.tool_id
                    ),
                };
            }
        }
    }

    if local_env
        .runtime_compatibility
        .iter()
        .any(|s| s == "netns_unavailable")
    {
        return EnvironmentOption {
            environment: ExecutionEnvironment::Local,
            compatible: false,
            reason:
                "Container execution requires kernel network namespaces, which are unavailable."
                    .to_string(),
        };
    }

    EnvironmentOption {
        environment: ExecutionEnvironment::Local,
        compatible: true,
        reason: if local_env.podman_available {
            "Local hardware and Podman runtime meet workload requirements.".to_string()
        } else {
            "Local hardware meets requirements; Podman runtime readiness must be verified in WSL2."
                .to_string()
        },
    }
}

fn evaluate_colab_cpu(tool: &ToolRecord, colab: &ColabCapabilityInput) -> EnvironmentOption {
    if tool.container.gui_required || !tool.container.hardware_access.is_empty() {
        return EnvironmentOption {
            environment: ExecutionEnvironment::ColabCpu,
            compatible: false,
            reason: "Tool requires GUI or local hardware passthrough, incompatible with Colab."
                .to_string(),
        };
    }
    if tool.execution.colab_compatibility == "unsupported" {
        return EnvironmentOption {
            environment: ExecutionEnvironment::ColabCpu,
            compatible: false,
            reason: "Registry marks tool as unsupported on Google Colab.".to_string(),
        };
    }
    if !colab.authenticated || !colab.cpu_available {
        return EnvironmentOption {
            environment: ExecutionEnvironment::ColabCpu,
            compatible: false,
            reason: "Google Colab authentication or CPU runtime not verified.".to_string(),
        };
    }
    EnvironmentOption {
        environment: ExecutionEnvironment::ColabCpu,
        compatible: true,
        reason: "Colab CPU execution is compatible.".to_string(),
    }
}

fn evaluate_colab_gpu(
    tool: &ToolRecord,
    footprint: &SimulationFootprint,
    colab: &ColabCapabilityInput,
) -> EnvironmentOption {
    if tool.execution.colab_compatibility == "unsupported" || tool.container.gui_required {
        return EnvironmentOption {
            environment: ExecutionEnvironment::ColabGpu,
            compatible: false,
            reason: "Tool is incompatible with Google Colab.".to_string(),
        };
    }
    if !colab.authenticated || !colab.gpu_available {
        return EnvironmentOption {
            environment: ExecutionEnvironment::ColabGpu,
            compatible: false,
            reason: "No authenticated Google Colab GPU runtime detected.".to_string(),
        };
    }
    if let (Some(req_vram), Some(avail_vram)) =
        (footprint.estimated_gpu_vram_mb.value, colab.gpu_vram_mb)
    {
        if avail_vram < req_vram {
            return EnvironmentOption {
                environment: ExecutionEnvironment::ColabGpu,
                compatible: false,
                reason: format!("Colab GPU VRAM ({avail_vram} MB) below estimate ({req_vram} MB)."),
            };
        }
    }
    EnvironmentOption {
        environment: ExecutionEnvironment::ColabGpu,
        compatible: true,
        reason: "Compatible Google Colab GPU accelerator detected.".to_string(),
    }
}

fn evaluate_colab_tpu(tool: &ToolRecord, colab: &ColabCapabilityInput) -> EnvironmentOption {
    let supports_tpu = tool
        .execution
        .supported_modes
        .iter()
        .any(|m| m == "colab_tpu");
    if !supports_tpu {
        return EnvironmentOption {
            environment: ExecutionEnvironment::ColabTpu,
            compatible: false,
            reason: "Tool does not support TPU execution.".to_string(),
        };
    }
    if !colab.authenticated || !colab.tpu_available {
        return EnvironmentOption {
            environment: ExecutionEnvironment::ColabTpu,
            compatible: false,
            reason: "No authenticated Google Colab TPU runtime detected.".to_string(),
        };
    }
    EnvironmentOption {
        environment: ExecutionEnvironment::ColabTpu,
        compatible: true,
        reason: "Compatible Google Colab TPU runtime detected.".to_string(),
    }
}

fn select_recommendation(
    options: &[EnvironmentOption],
    footprint: &SimulationFootprint,
    local_env: &LocalEnvironmentSnapshot,
) -> (Option<ExecutionEnvironment>, String) {
    let is_ok = |env: ExecutionEnvironment| {
        options
            .iter()
            .find(|o| o.environment == env)
            .map(|o| o.compatible)
            .unwrap_or(false)
    };

    if footprint.estimated_gpu_vram_mb.value.is_some()
        && !is_ok(ExecutionEnvironment::Local)
        && is_ok(ExecutionEnvironment::ColabGpu)
    {
        return (
            Some(ExecutionEnvironment::ColabGpu),
            "Estimated local GPU memory is insufficient or unavailable; Colab GPU is compatible."
                .to_string(),
        );
    }

    if is_ok(ExecutionEnvironment::Local) {
        let podman_note = if local_env.podman_available {
            "Local Podman container execution is ready and avoids data transfer overhead."
        } else {
            "Local execution is compatible with zero remote transfer overhead."
        };
        return (Some(ExecutionEnvironment::Local), podman_note.to_string());
    }

    if is_ok(ExecutionEnvironment::ColabGpu) {
        return (
            Some(ExecutionEnvironment::ColabGpu),
            "Colab GPU is the highest-performing compatible runtime.".to_string(),
        );
    }
    if is_ok(ExecutionEnvironment::ColabCpu) {
        return (
            Some(ExecutionEnvironment::ColabCpu),
            "Colab CPU is compatible while local constraints prevent local execution.".to_string(),
        );
    }

    (
        None,
        "No compatible execution environment is currently available; review constraints."
            .to_string(),
    )
}

/// Validates user confirmation before starting execution and prevents silent fallback.
pub fn enforce_confirmation(
    decision: &RoutingDecision,
    confirmation: &ExecutionConfirmation,
) -> Result<ExecutionEnvironment, PolicyError> {
    if confirmation.job_id != decision.job_id || !confirmation.confirmed_by_user {
        return Err(PolicyError::ConfirmationRequired(decision.job_id));
    }
    if confirmation.allow_fallback {
        if let Some(rec) = decision.recommended_environment {
            if rec != confirmation.selected_environment {
                return Err(PolicyError::SilentFallbackProhibited {
                    from: confirmation.selected_environment,
                    to: rec,
                });
            }
        }
    }
    let chosen = decision
        .options
        .iter()
        .find(|o| o.environment == confirmation.selected_environment);
    match chosen {
        Some(opt) if opt.compatible => Ok(opt.environment),
        Some(opt) => Err(PolicyError::IncompatibleEnvironment {
            tool_id: decision.job_id.to_string(),
            selected: confirmation.selected_environment,
            reason: opt.reason.clone(),
        }),
        None => Err(PolicyError::IncompatibleEnvironment {
            tool_id: decision.job_id.to_string(),
            selected: confirmation.selected_environment,
            reason: "Unknown execution environment.".to_string(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use environment_engine::GpuInfo;
    use registry_engine::RegistryStore;
    use std::path::PathBuf;
    use workload_analyzer::{analyze_footprint, WorkloadMetadata};

    fn load_store() -> RegistryStore {
        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("..")
            .join("..")
            .join("registry")
            .join("data")
            .join("electronics-tools.json");
        RegistryStore::from_json_file(&p, None).unwrap()
    }

    #[test]
    fn enforces_explicit_confirmation_and_rejects_incompatible_target() {
        let store = load_store();
        let pytorch = store.get_tool("pytorch").unwrap();
        let fp = analyze_footprint(
            pytorch,
            &WorkloadMetadata {
                tool_id: "pytorch".to_string(),
                simulation_type: Some("training".to_string()),
                project_size_mb: Some(1500.0),
                input_file_size_mb: Some(1500.0),
                mesh_elements: None,
                mesh_nodes: None,
                timesteps: None,
                iterations: Some(1000),
                solver_type: None,
                numerical_precision: Some("fp16".to_string()),
                parallel_workers: Some(4),
                gpu_requested: true,
                ..Default::default()
            },
        );
        let local = LocalEnvironmentSnapshot {
            os_family: "linux".to_string(),
            architecture: "x86_64".to_string(),
            is_wsl2: true,
            debian_release: Some("Debian 13".to_string()),
            logical_cpu_cores: 16,
            total_ram_mb: Some(24000),
            available_ram_mb: Some(16000),
            available_disk_mb: Some(100000),
            workspace_disk: None,
            podman_storage_disk: None,
            podman_available: true,
            podman_version: Some("5.0".to_string()),
            buildah_available: true,
            gui_display_available: false,
            gpu: Some(GpuInfo {
                name: "Test Small GPU".to_string(),
                vram_total_mb: Some(2048),
                driver_version: Some("617.42".to_string()),
                cuda_available: true,
                cuda_version: Some("12.4".to_string()),
            }),
            runtime_compatibility: vec![
                "local_cpu".to_string(),
                "local_podman".to_string(),
                "local_cuda".to_string(),
            ],
        };
        let colab = ColabCapabilityInput {
            authenticated: true,
            cpu_available: true,
            gpu_available: true,
            gpu_vram_mb: Some(15360),
            tpu_available: false,
        };

        let decision = evaluate_routing(pytorch, &fp, &local, &colab, true);
        assert!(decision.user_confirmation_required);
        assert!(!decision.execution_started);
        assert_eq!(
            decision.recommended_environment,
            Some(ExecutionEnvironment::ColabGpu)
        );

        // Unconfirmed execution rejected
        let unconfirmed = ExecutionConfirmation {
            job_id: decision.job_id,
            selected_environment: ExecutionEnvironment::ColabGpu,
            confirmed_by_user: false,
            allow_fallback: false,
        };
        assert!(enforce_confirmation(&decision, &unconfirmed).is_err());

        // Incompatible local selection rejected (no silent fallback)
        let bad_local = ExecutionConfirmation {
            job_id: decision.job_id,
            selected_environment: ExecutionEnvironment::Local,
            confirmed_by_user: true,
            allow_fallback: false,
        };
        assert!(enforce_confirmation(&decision, &bad_local).is_err());

        // Valid confirmed selection accepted
        let valid = ExecutionConfirmation {
            job_id: decision.job_id,
            selected_environment: ExecutionEnvironment::ColabGpu,
            confirmed_by_user: true,
            allow_fallback: false,
        };
        assert_eq!(
            enforce_confirmation(&decision, &valid).unwrap(),
            ExecutionEnvironment::ColabGpu
        );
    }

    #[test]
    fn blocks_local_execution_when_gui_usb_or_netns_unavailable() {
        let store = load_store();
        let kicad = store.get_tool("kicad").unwrap();
        let fp = analyze_footprint(
            kicad,
            &WorkloadMetadata {
                tool_id: "kicad".to_string(),
                ..Default::default()
            },
        );
        let mut local = LocalEnvironmentSnapshot {
            os_family: "linux".to_string(),
            architecture: "x86_64".to_string(),
            is_wsl2: true,
            debian_release: Some("Debian 13".to_string()),
            logical_cpu_cores: 8,
            total_ram_mb: Some(16000),
            available_ram_mb: Some(12000),
            available_disk_mb: Some(80000),
            workspace_disk: None,
            podman_storage_disk: None,
            podman_available: true,
            podman_version: Some("5.0".to_string()),
            buildah_available: true,
            gui_display_available: false,
            gpu: None,
            runtime_compatibility: vec!["local_cpu".into(), "local_podman".into()],
        };
        let colab = ColabCapabilityInput {
            authenticated: false,
            cpu_available: false,
            gpu_available: false,
            gpu_vram_mb: None,
            tpu_available: false,
        };
        let dec = evaluate_routing(kicad, &fp, &local, &colab, true);
        let local_opt = dec
            .options
            .iter()
            .find(|o| o.environment == ExecutionEnvironment::Local)
            .unwrap();
        assert!(!local_opt.compatible);
        assert!(local_opt.reason.contains("GUI"));

        local.gui_display_available = true;
        local.runtime_compatibility.push("netns_unavailable".into());
        let dec2 = evaluate_routing(kicad, &fp, &local, &colab, true);
        let local_opt2 = dec2
            .options
            .iter()
            .find(|o| o.environment == ExecutionEnvironment::Local)
            .unwrap();
        assert!(!local_opt2.compatible);
    }
}
