//! Policy-Driven AMD ROCm Compute Path (mirrors `cuda_compute.rs`).
//!
//! Invariants:
//! - Never collapses the 6 ROCm decision states into one boolean (`Unknown` != `Available`).
//! - Requires explicit user authorization before emitting `/dev/kfd` or `/dev/dri/renderD<N>` args.
//! - Never enables rootful Podman or `--privileged` as a GPU fallback.
//! - Rejects insufficient VRAM cleanly and refuses silent CPU fallback when ROCm is mandatory.
//! - Keeps NVIDIA/Intel/CPU-only hosts free of AMD device arguments.

use container_manager::{validate_device_node_path, HardwarePassthroughSpec};
use environment_engine::hardware::{discover_hardware_inventory, HardwareGpuDevice};
use environment_engine::{discover_architecture_report, discover_host_diagnostics};
use serde::{Deserialize, Serialize};
use std::path::Path;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum RocmComputeError {
    #[error("ROCm hardware passthrough requires explicit user authorization")]
    UnauthorizedPassthrough,
    #[error("ROCm execution required by `{tool_id}` but unavailable: {reason}")]
    RocmRequiredUnavailable { tool_id: String, reason: String },
    #[error(
        "insufficient GPU VRAM for `{tool_id}`: available {available_mb} MiB < required {required_mb} MiB"
    )]
    InsufficientVram {
        tool_id: String,
        available_mb: u64,
        required_mb: u64,
    },
    #[error("invalid container ROCm device path: {0}")]
    InvalidDevice(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RocmCheckState {
    Available,
    Unavailable,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContainerRocmTransport {
    None,
    KfdAndDriNodes,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RocmDecisionStates {
    pub gpu_detected: RocmCheckState,
    pub driver_available: RocmCheckState,
    pub rocm_runtime_available: RocmCheckState,
    pub container_gpu_access_available: RocmCheckState,
    pub workload_gpu_supported: bool,
    pub gpu_execution_enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RocmProbeSnapshot {
    pub architecture: String,
    pub gpus: Vec<HardwareGpuDevice>,
    pub rocm_version: Option<String>,
    pub rocm_runtime_state: RocmCheckState,
    pub kfd_present: bool,
    pub render_nodes: Vec<String>,
    pub rootless_podman_ready: bool,
}

fn find_dri_render_nodes() -> Vec<String> {
    let Ok(entries) = std::fs::read_dir("/dev/dri") else {
        return Vec::new();
    };
    let mut nodes: Vec<String> = entries
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("renderD"))
        .map(|n| format!("/dev/dri/{n}"))
        .collect();
    nodes.sort();
    nodes
}

fn probe_rocm_version() -> Option<String> {
    std::fs::read_to_string("/opt/rocm/.info/version")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

impl RocmProbeSnapshot {
    pub fn probe_host() -> Self {
        let arch_rep = discover_architecture_report(false);
        let host_diag = discover_host_diagnostics(None);
        let inv = discover_hardware_inventory();
        let has_amd = inv.gpus.iter().any(|g| g.vendor == "amd");
        let rocm_version = probe_rocm_version();
        let kfd_present = Path::new("/dev/kfd").exists();
        let render_nodes = find_dri_render_nodes();

        let rocm_runtime_state = if rocm_version.is_some() {
            RocmCheckState::Available
        } else if has_amd {
            RocmCheckState::Unknown
        } else {
            RocmCheckState::Unavailable
        };

        Self {
            architecture: arch_rep.execution.kernel_architecture,
            gpus: inv.gpus,
            rocm_version,
            rocm_runtime_state,
            kfd_present,
            render_nodes,
            rootless_podman_ready: host_diag.podman_available,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RocmWorkloadRequirement {
    pub tool_id: String,
    pub explicit_user_authorization: bool,
    pub rocm_required: bool,
    pub required_vram_mb: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RocmComputePlan {
    pub tool_id: String,
    pub selected_transport: ContainerRocmTransport,
    pub decision_states: RocmDecisionStates,
    pub passthrough: HardwarePassthroughSpec,
    pub podman_device_args: Vec<String>,
    pub fallback_to_cpu: bool,
    pub notes: Vec<String>,
}

/// Evaluates ROCm hardware, runtime, authorization, and VRAM invariants fail-closed.
pub fn plan_rocm_compute(
    probe: &RocmProbeSnapshot,
    req: &RocmWorkloadRequirement,
) -> Result<RocmComputePlan, RocmComputeError> {
    let amd_gpus: Vec<&HardwareGpuDevice> =
        probe.gpus.iter().filter(|g| g.vendor == "amd").collect();
    let gpu_detected = if !amd_gpus.is_empty() {
        RocmCheckState::Available
    } else {
        RocmCheckState::Unavailable
    };
    let driver_available = if probe.kfd_present && !probe.render_nodes.is_empty() {
        RocmCheckState::Available
    } else if !amd_gpus.is_empty() {
        RocmCheckState::Unknown
    } else {
        RocmCheckState::Unavailable
    };
    let container_gpu_access_available =
        if probe.rootless_podman_ready && probe.kfd_present && !probe.render_nodes.is_empty() {
            RocmCheckState::Available
        } else {
            RocmCheckState::Unavailable
        };

    let mut notes = Vec::new();
    let can_use_rocm = gpu_detected == RocmCheckState::Available
        && driver_available == RocmCheckState::Available
        && probe.rocm_runtime_state == RocmCheckState::Available
        && container_gpu_access_available == RocmCheckState::Available;

    if !can_use_rocm {
        if req.rocm_required {
            return Err(RocmComputeError::RocmRequiredUnavailable {
                tool_id: req.tool_id.clone(),
                reason: format!(
                    "gpu={gpu_detected:?}, driver={driver_available:?}, runtime={:?}, container_access={container_gpu_access_available:?}",
                    probe.rocm_runtime_state
                ),
            });
        }
        notes.push("ROCm unavailable; planning CPU-only execution without AMD device args.".into());
        return Ok(RocmComputePlan {
            tool_id: req.tool_id.clone(),
            selected_transport: ContainerRocmTransport::None,
            decision_states: RocmDecisionStates {
                gpu_detected,
                driver_available,
                rocm_runtime_available: probe.rocm_runtime_state,
                container_gpu_access_available,
                workload_gpu_supported: true,
                gpu_execution_enabled: false,
            },
            passthrough: HardwarePassthroughSpec::default(),
            podman_device_args: Vec::new(),
            fallback_to_cpu: true,
            notes,
        });
    }

    if !req.explicit_user_authorization {
        return Err(RocmComputeError::UnauthorizedPassthrough);
    }

    if let Some(required_mb) = req.required_vram_mb {
        let best_vram_mb = amd_gpus
            .iter()
            .filter_map(|g| g.vram_total_mb)
            .max()
            .unwrap_or(0);
        if best_vram_mb < required_mb {
            return Err(RocmComputeError::InsufficientVram {
                tool_id: req.tool_id.clone(),
                available_mb: best_vram_mb,
                required_mb,
            });
        }
    }

    let mut device_nodes = vec!["/dev/kfd".to_string()];
    if let Some(render) = probe.render_nodes.first() {
        device_nodes.push(render.clone());
    }
    let mut podman_device_args = Vec::new();
    for dev in &device_nodes {
        validate_device_node_path(dev)
            .map_err(|e| RocmComputeError::InvalidDevice(e.to_string()))?;
        podman_device_args.push("--device".to_string());
        podman_device_args.push(dev.clone());
    }

    notes.push("ROCm scoped device passthrough enabled (no --privileged fallback).".into());
    Ok(RocmComputePlan {
        tool_id: req.tool_id.clone(),
        selected_transport: ContainerRocmTransport::KfdAndDriNodes,
        decision_states: RocmDecisionStates {
            gpu_detected,
            driver_available,
            rocm_runtime_available: probe.rocm_runtime_state,
            container_gpu_access_available,
            workload_gpu_supported: true,
            gpu_execution_enabled: true,
        },
        passthrough: HardwarePassthroughSpec {
            device_nodes,
            ..HardwarePassthroughSpec::default()
        },
        podman_device_args,
        fallback_to_cpu: false,
        notes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn amd_probe(vram_mb: Option<u64>) -> RocmProbeSnapshot {
        RocmProbeSnapshot {
            architecture: "x86_64".into(),
            gpus: vec![HardwareGpuDevice {
                index: 0,
                vendor: "amd".into(),
                name: "AMD Instinct MI250X".into(),
                vram_total_mb: vram_mb,
                vram_free_mb: vram_mb,
                driver_version: Some("amdgpu".into()),
                cuda_version: None,
                uuid: None,
                device_nodes: vec!["/dev/kfd".into(), "/dev/dri/renderD128".into()],
            }],
            rocm_version: Some("6.2.0".into()),
            rocm_runtime_state: RocmCheckState::Available,
            kfd_present: true,
            render_nodes: vec!["/dev/dri/renderD128".into()],
            rootless_podman_ready: true,
        }
    }

    #[test]
    fn rocm_plan_enforces_auth_vram_and_scoped_nodes() {
        let probe = amd_probe(Some(65_536));

        // Unauthorized must fail closed.
        let unauth = RocmWorkloadRequirement {
            tool_id: "pytorch".into(),
            explicit_user_authorization: false,
            rocm_required: false,
            required_vram_mb: Some(8192),
        };
        assert!(matches!(
            plan_rocm_compute(&probe, &unauth),
            Err(RocmComputeError::UnauthorizedPassthrough)
        ));

        // Insufficient VRAM fails cleanly.
        let big = RocmWorkloadRequirement {
            tool_id: "pytorch".into(),
            explicit_user_authorization: true,
            rocm_required: true,
            required_vram_mb: Some(131_072),
        };
        assert!(matches!(
            plan_rocm_compute(&probe, &big),
            Err(RocmComputeError::InsufficientVram { .. })
        ));

        // Authorized valid request emits scoped /dev/kfd + /dev/dri/renderD128 without --privileged.
        let ok_req = RocmWorkloadRequirement {
            tool_id: "pytorch".into(),
            explicit_user_authorization: true,
            rocm_required: true,
            required_vram_mb: Some(8192),
        };
        let plan = plan_rocm_compute(&probe, &ok_req).unwrap();
        assert_eq!(
            plan.selected_transport,
            ContainerRocmTransport::KfdAndDriNodes
        );
        assert!(plan.decision_states.gpu_execution_enabled);
        assert!(plan.podman_device_args.contains(&"/dev/kfd".to_string()));
        assert!(plan
            .podman_device_args
            .contains(&"/dev/dri/renderD128".to_string()));
        assert!(!plan
            .podman_device_args
            .contains(&"--privileged".to_string()));
    }

    #[test]
    fn nvidia_only_host_falls_back_or_rejects_when_rocm_required() {
        let probe = RocmProbeSnapshot {
            architecture: "x86_64".into(),
            gpus: vec![HardwareGpuDevice {
                index: 0,
                vendor: "nvidia".into(),
                name: "RTX 5050".into(),
                vram_total_mb: Some(8151),
                vram_free_mb: Some(6900),
                driver_version: Some("nvidia".into()),
                cuda_version: Some("12.8".into()),
                uuid: None,
                device_nodes: vec![],
            }],
            rocm_version: None,
            rocm_runtime_state: RocmCheckState::Unavailable,
            kfd_present: false,
            render_nodes: vec![],
            rootless_podman_ready: true,
        };
        let optional = RocmWorkloadRequirement {
            tool_id: "pytorch".into(),
            explicit_user_authorization: true,
            rocm_required: false,
            required_vram_mb: None,
        };
        let plan = plan_rocm_compute(&probe, &optional).unwrap();
        assert!(plan.fallback_to_cpu);
        assert!(plan.podman_device_args.is_empty());

        let mandatory = RocmWorkloadRequirement {
            tool_id: "pytorch".into(),
            explicit_user_authorization: true,
            rocm_required: true,
            required_vram_mb: None,
        };
        assert!(matches!(
            plan_rocm_compute(&probe, &mandatory),
            Err(RocmComputeError::RocmRequiredUnavailable { .. })
        ));
    }
}
