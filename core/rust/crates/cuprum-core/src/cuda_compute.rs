//! Policy-Driven Automatic NVIDIA CUDA Compute Path (`PR #31`).
//!
//! Connects:
//! - `environment_engine::hardware` (`discover_hardware_inventory`, `probe_cuda_toolkit_or_libcuda`)
//! - `workload_analyzer::CanonicalProfileSet` (`gpu_supported`, `supported_precision_modes`, `min_vram_mb`)
//! - `container_manager::HardwarePassthroughSpec` (CDI preference, WSL2 `/dev/dxg`, native `/dev/nvidia*`)
//!
//! Invariants (`docs/implementation/nvidia-cuda-auto-compute.md`):
//! - Never collapses the 6 CUDA decision states into one boolean (`Unknown` != `Available`).
//! - Never treats `nvidia-smi` driver compatibility version as proof CUDA toolkit/runtime is installed.
//! - Requires explicit user authorization before emitting GPU hardware passthrough args.
//! - Never enables rootful Podman or `--privileged` as a GPU fallback.
//! - Rejects insufficient VRAM cleanly and refuses silent CPU fallback when CUDA is mandatory.
//! - Keeps AMD/Intel/CPU-only hosts free of NVIDIA device arguments.

use container_manager::{
    validate_cdi_device_id, validate_device_node_path, HardwarePassthroughSpec,
};
use environment_engine::hardware::{discover_hardware_inventory, HardwareGpuDevice};
use environment_engine::{
    discover_architecture_report, discover_host_diagnostics, probe_cuda_toolkit_or_libcuda,
    CanonicalArch,
};
use serde::{Deserialize, Serialize};
use std::path::Path;
use thiserror::Error;
use workload_analyzer::CanonicalProfileSet;

#[derive(Debug, Error)]
pub enum CudaComputeError {
    #[error("CUDA hardware passthrough requires explicit user authorization")]
    UnauthorizedPassthrough,
    #[error("CUDA execution required by `{tool_id}` but unavailable: {reason}")]
    CudaRequiredUnavailable { tool_id: String, reason: String },
    #[error("insufficient GPU VRAM for `{tool_id}`: available {available_mb} MiB < required {required_mb} MiB")]
    InsufficientVram {
        tool_id: String,
        available_mb: u64,
        required_mb: u64,
    },
    #[error("incompatible host architecture `{arch}` for tool `{tool_id}`")]
    IncompatibleArchitecture { tool_id: String, arch: String },
    #[error("invalid precision mode `{precision}` for `{tool_id}`")]
    UnsupportedPrecision { tool_id: String, precision: String },
    #[error("invalid container GPU device path: {0}")]
    InvalidDevice(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CudaCheckState {
    Available,
    Unavailable,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContainerGpuTransport {
    None,
    NvidiaCdi,
    Wsl2Dxg,
    NativeNvidiaNodes,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CudaDecisionStates {
    pub gpu_detected: CudaCheckState,
    pub driver_available: CudaCheckState,
    pub cuda_runtime_available: CudaCheckState,
    pub container_gpu_access_available: CudaCheckState,
    pub workload_gpu_supported: bool,
    pub gpu_execution_enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CudaProbeSnapshot {
    pub architecture: String,
    pub gpus: Vec<HardwareGpuDevice>,
    pub driver_cuda_compat_version: Option<String>,
    pub cuda_runtime_probe: Option<String>,
    pub cuda_runtime_state: CudaCheckState,
    pub nvidia_cdi_valid: bool,
    pub wsl2_dxg_ready: bool,
    pub native_nvidia_nodes: Vec<String>,
    pub rootless_podman_ready: bool,
}

impl CudaProbeSnapshot {
    pub fn probe_host() -> Self {
        let arch_rep = discover_architecture_report(false);
        let host_diag = discover_host_diagnostics(None);
        let inv = discover_hardware_inventory();
        let rt_probe = probe_cuda_toolkit_or_libcuda();
        let has_nvidia = inv.gpus.iter().any(|g| g.vendor == "nvidia");

        let native_nodes: Vec<String> = inv
            .gpus
            .iter()
            .filter(|g| g.vendor == "nvidia")
            .flat_map(|g| g.device_nodes.iter().cloned())
            .filter(|n| n.starts_with("/dev/nvidia"))
            .collect();

        let cuda_runtime_state = if rt_probe.is_some() {
            CudaCheckState::Available
        } else if has_nvidia {
            CudaCheckState::Unknown
        } else {
            CudaCheckState::Unavailable
        };

        Self {
            architecture: arch_rep.execution.kernel_architecture,
            gpus: inv.gpus,
            driver_cuda_compat_version: inv.compute_runtimes.cuda_version,
            cuda_runtime_probe: rt_probe,
            cuda_runtime_state,
            nvidia_cdi_valid: inv.compute_runtimes.nvidia_cdi,
            wsl2_dxg_ready: inv.compute_runtimes.wsl2_dxg,
            native_nvidia_nodes: native_nodes,
            rootless_podman_ready: host_diag.podman_available,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CudaWorkloadRequirement {
    pub tool_id: String,
    pub workload_gpu_supported: bool,
    pub cuda_required: bool,
    pub allow_cpu_fallback: bool,
    pub required_vram_mb: u64,
    pub precision_mode: Option<String>,
    pub supported_precision_modes: Vec<String>,
    pub explicit_user_authorization: bool,
    pub supported_architectures: Vec<String>,
}

impl CudaWorkloadRequirement {
    pub fn from_tool_profile(
        tool_id: &str,
        explicit_user_authorization: bool,
        cuda_required: bool,
        required_vram_override_mb: Option<u64>,
    ) -> Self {
        let profiles = CanonicalProfileSet::load_default().ok();
        let prof = profiles.as_ref().and_then(|p| p.profiles.get(tool_id));
        let workload_gpu_supported = prof.map(|p| p.gpu_supported).unwrap_or(false);
        let min_vram = required_vram_override_mb
            .or_else(|| prof.and_then(|p| p.min_vram_mb))
            .unwrap_or(if workload_gpu_supported { 1024 } else { 0 });
        let supported_precision_modes = prof
            .map(|p| p.supported_precision_modes.clone())
            .unwrap_or_default();

        Self {
            tool_id: tool_id.to_string(),
            workload_gpu_supported,
            cuda_required,
            allow_cpu_fallback: !cuda_required,
            required_vram_mb: min_vram,
            precision_mode: None,
            supported_precision_modes,
            explicit_user_authorization,
            supported_architectures: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "backend", rename_all = "snake_case")]
pub enum ExecutionBackendSelection {
    Cuda {
        device_index: usize,
        device_name: String,
        device_uuid: Option<String>,
        driver_version: Option<String>,
        cuda_compat_version: Option<String>,
        runtime_version: String,
        vram_total_mb: Option<u64>,
        vram_free_mb: Option<u64>,
        transport: ContainerGpuTransport,
    },
    Cpu {
        reason: String,
    },
    CpuFallback {
        reason: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CudaExecutionProvenance {
    pub tool_id: String,
    pub architecture: String,
    pub backend: String,
    pub gpu_model: Option<String>,
    pub gpu_uuid: Option<String>,
    pub driver_version: Option<String>,
    pub cuda_compat_version: Option<String>,
    pub cuda_runtime_probe: Option<String>,
    pub allocated_or_observed_vram_mb: Option<u64>,
    pub transport: ContainerGpuTransport,
    pub fallback_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CudaComputePlan {
    pub tool_id: String,
    pub architecture: String,
    pub states: CudaDecisionStates,
    pub selected_backend: ExecutionBackendSelection,
    pub transport: ContainerGpuTransport,
    pub container_device_args: Vec<String>,
    pub passthrough_spec: HardwarePassthroughSpec,
    pub provenance: CudaExecutionProvenance,
}

fn select_transport(probe: &CudaProbeSnapshot) -> (CudaCheckState, ContainerGpuTransport) {
    if !probe.gpus.iter().any(|g| g.vendor == "nvidia") {
        return (CudaCheckState::Unavailable, ContainerGpuTransport::None);
    }
    if probe.nvidia_cdi_valid {
        (CudaCheckState::Available, ContainerGpuTransport::NvidiaCdi)
    } else if probe.wsl2_dxg_ready {
        (CudaCheckState::Available, ContainerGpuTransport::Wsl2Dxg)
    } else if !probe.native_nvidia_nodes.is_empty() {
        (
            CudaCheckState::Available,
            ContainerGpuTransport::NativeNvidiaNodes,
        )
    } else {
        (CudaCheckState::Unavailable, ContainerGpuTransport::None)
    }
}

fn build_scoped_container_args(
    transport: ContainerGpuTransport,
    native_nodes: &[String],
) -> Result<Vec<String>, CudaComputeError> {
    let mut args = Vec::new();
    match transport {
        ContainerGpuTransport::None => {}
        ContainerGpuTransport::NvidiaCdi => {
            let safe = validate_cdi_device_id("nvidia.com/gpu=all")
                .map_err(|e| CudaComputeError::InvalidDevice(e.to_string()))?;
            args.push("--device".to_string());
            args.push(safe);
        }
        ContainerGpuTransport::Wsl2Dxg => {
            let safe = validate_device_node_path("/dev/dxg")
                .map_err(|e| CudaComputeError::InvalidDevice(e.to_string()))?;
            args.push("--device".to_string());
            args.push(safe);
            args.push("-v".to_string());
            args.push("/usr/lib/wsl/lib:/usr/lib/wsl/lib:ro".to_string());
            if Path::new("/usr/lib/wsl/drivers").exists() {
                args.push("-v".to_string());
                args.push("/usr/lib/wsl/drivers:/usr/lib/wsl/drivers:ro".to_string());
            }
            args.push("-e".to_string());
            args.push("LD_LIBRARY_PATH=/usr/lib/wsl/lib".to_string());
        }
        ContainerGpuTransport::NativeNvidiaNodes => {
            for node in native_nodes {
                let safe = validate_device_node_path(node)
                    .map_err(|e| CudaComputeError::InvalidDevice(e.to_string()))?;
                args.push("--device".to_string());
                args.push(safe);
            }
        }
    }
    Ok(args)
}

fn finalize_cpu_plan(
    probe: &CudaProbeSnapshot,
    req: &CudaWorkloadRequirement,
    states: CudaDecisionStates,
    is_fallback: bool,
    reason: String,
) -> CudaComputePlan {
    let selected_backend = if is_fallback {
        ExecutionBackendSelection::CpuFallback {
            reason: reason.clone(),
        }
    } else {
        ExecutionBackendSelection::Cpu {
            reason: reason.clone(),
        }
    };
    let backend_str = if is_fallback { "cpu_fallback" } else { "cpu" }.to_string();
    CudaComputePlan {
        tool_id: req.tool_id.clone(),
        architecture: probe.architecture.clone(),
        states,
        selected_backend,
        transport: ContainerGpuTransport::None,
        container_device_args: Vec::new(),
        passthrough_spec: HardwarePassthroughSpec::default(),
        provenance: CudaExecutionProvenance {
            tool_id: req.tool_id.clone(),
            architecture: probe.architecture.clone(),
            backend: backend_str,
            gpu_model: None,
            gpu_uuid: None,
            driver_version: None,
            cuda_compat_version: None,
            cuda_runtime_probe: None,
            allocated_or_observed_vram_mb: None,
            transport: ContainerGpuTransport::None,
            fallback_reason: is_fallback.then_some(reason),
        },
    }
}

pub fn plan_cuda_compute(
    probe: &CudaProbeSnapshot,
    req: &CudaWorkloadRequirement,
) -> Result<CudaComputePlan, CudaComputeError> {
    let host_arch = CanonicalArch::parse(&probe.architecture);
    if !req.supported_architectures.is_empty()
        && !req
            .supported_architectures
            .iter()
            .any(|a| host_arch.matches_tool_arch(a))
    {
        return Err(CudaComputeError::IncompatibleArchitecture {
            tool_id: req.tool_id.clone(),
            arch: probe.architecture.clone(),
        });
    }

    if let Some(ref prec) = req.precision_mode {
        if !req.supported_precision_modes.is_empty()
            && !req
                .supported_precision_modes
                .iter()
                .any(|p| p.eq_ignore_ascii_case(prec))
        {
            return Err(CudaComputeError::UnsupportedPrecision {
                tool_id: req.tool_id.clone(),
                precision: prec.clone(),
            });
        }
    }

    let nvidia_gpu = probe.gpus.iter().find(|g| g.vendor == "nvidia");
    let gpu_detected = if nvidia_gpu.is_some() {
        CudaCheckState::Available
    } else {
        CudaCheckState::Unavailable
    };
    let driver_available = match nvidia_gpu {
        Some(g) if g.driver_version.is_some() => CudaCheckState::Available,
        Some(_) => CudaCheckState::Unavailable,
        None => CudaCheckState::Unavailable,
    };
    let cuda_runtime_available = if gpu_detected == CudaCheckState::Available {
        probe.cuda_runtime_state
    } else {
        CudaCheckState::Unavailable
    };
    let (container_gpu_access_available, transport) = select_transport(probe);

    let mut states = CudaDecisionStates {
        gpu_detected,
        driver_available,
        cuda_runtime_available,
        container_gpu_access_available,
        workload_gpu_supported: req.workload_gpu_supported,
        gpu_execution_enabled: false,
    };

    if !req.workload_gpu_supported {
        return Ok(finalize_cpu_plan(
            probe,
            req,
            states,
            false,
            "workload profile does not support GPU acceleration; using CPU".into(),
        ));
    }

    let blocker = if gpu_detected != CudaCheckState::Available {
        Some("no NVIDIA GPU detected on Linux host".to_string())
    } else if driver_available != CudaCheckState::Available {
        Some("NVIDIA driver interface unavailable".to_string())
    } else if cuda_runtime_available != CudaCheckState::Available {
        Some("CUDA runtime state is unavailable or unknown (nvidia-smi compat alone is insufficient)".to_string())
    } else if !probe.rootless_podman_ready {
        Some("rootless Podman unavailable; rootful fallback forbidden".to_string())
    } else if container_gpu_access_available != CudaCheckState::Available {
        Some("container GPU transport unavailable (no valid CDI spec, WSL2 /dev/dxg, or native /dev/nvidia* nodes)".to_string())
    } else {
        None
    };

    if let Some(reason) = blocker {
        if req.cuda_required || !req.allow_cpu_fallback {
            return Err(CudaComputeError::CudaRequiredUnavailable {
                tool_id: req.tool_id.clone(),
                reason,
            });
        }
        return Ok(finalize_cpu_plan(probe, req, states, true, reason));
    }

    let gpu = nvidia_gpu.expect("checked above");
    let available_vram = gpu.vram_free_mb.or(gpu.vram_total_mb);
    if req.required_vram_mb > 0 {
        match available_vram {
            Some(avail) if avail < req.required_vram_mb => {
                return Err(CudaComputeError::InsufficientVram {
                    tool_id: req.tool_id.clone(),
                    available_mb: avail,
                    required_mb: req.required_vram_mb,
                });
            }
            None => {
                return Err(CudaComputeError::InsufficientVram {
                    tool_id: req.tool_id.clone(),
                    available_mb: 0,
                    required_mb: req.required_vram_mb,
                });
            }
            Some(_) => {}
        }
    }

    if !req.explicit_user_authorization {
        return Err(CudaComputeError::UnauthorizedPassthrough);
    }

    let container_device_args = build_scoped_container_args(transport, &probe.native_nvidia_nodes)?;
    states.gpu_execution_enabled = true;

    let passthrough_spec = HardwarePassthroughSpec {
        explicit_grant: true,
        device_nodes: match transport {
            ContainerGpuTransport::NvidiaCdi => Vec::new(),
            ContainerGpuTransport::Wsl2Dxg => vec!["/dev/dxg".to_string()],
            ContainerGpuTransport::NativeNvidiaNodes => probe.native_nvidia_nodes.clone(),
            ContainerGpuTransport::None => Vec::new(),
        },
        cdi_devices: match transport {
            ContainerGpuTransport::NvidiaCdi => vec!["nvidia.com/gpu=all".to_string()],
            _ => Vec::new(),
        },
        group_adds: Vec::new(),
        allow_gpu_cuda: true,
        allow_dri: false,
        allow_gui: false,
        ..Default::default()
    };

    let rt_ver = probe
        .cuda_runtime_probe
        .clone()
        .unwrap_or_else(|| "verified".into());

    Ok(CudaComputePlan {
        tool_id: req.tool_id.clone(),
        architecture: probe.architecture.clone(),
        states,
        selected_backend: ExecutionBackendSelection::Cuda {
            device_index: gpu.index,
            device_name: gpu.name.clone(),
            device_uuid: gpu.uuid.clone(),
            driver_version: gpu.driver_version.clone(),
            cuda_compat_version: probe
                .driver_cuda_compat_version
                .clone()
                .or_else(|| gpu.cuda_version.clone()),
            runtime_version: rt_ver.clone(),
            vram_total_mb: gpu.vram_total_mb,
            vram_free_mb: gpu.vram_free_mb,
            transport,
        },
        transport,
        container_device_args,
        passthrough_spec,
        provenance: CudaExecutionProvenance {
            tool_id: req.tool_id.clone(),
            architecture: probe.architecture.clone(),
            backend: "cuda".to_string(),
            gpu_model: Some(gpu.name.clone()),
            gpu_uuid: gpu.uuid.clone(),
            driver_version: gpu.driver_version.clone(),
            cuda_compat_version: probe
                .driver_cuda_compat_version
                .clone()
                .or_else(|| gpu.cuda_version.clone()),
            cuda_runtime_probe: Some(rt_ver),
            allocated_or_observed_vram_mb: available_vram,
            transport,
            fallback_reason: None,
        },
    })
}
