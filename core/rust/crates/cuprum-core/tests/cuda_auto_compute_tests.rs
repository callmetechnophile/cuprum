use cuprum_core::{
    plan_cuda_compute, ContainerGpuTransport, CudaCheckState, CudaComputeError, CudaProbeSnapshot,
    CudaWorkloadRequirement, ExecutionBackendSelection,
};
use environment_engine::hardware::HardwareGpuDevice;

fn sample_nvidia_gpu(vram_total_mb: u64, vram_free_mb: u64) -> HardwareGpuDevice {
    HardwareGpuDevice {
        index: 0,
        vendor: "nvidia".into(),
        name: "NVIDIA GeForce RTX 5050 Laptop GPU".into(),
        vram_total_mb: Some(vram_total_mb),
        vram_free_mb: Some(vram_free_mb),
        driver_version: Some("617.42".into()),
        cuda_version: Some("12.8".into()),
        uuid: Some("GPU-test-5050".into()),
        device_nodes: vec![
            "/dev/nvidia0".into(),
            "/dev/nvidiactl".into(),
            "/dev/nvidia-uvm".into(),
        ],
    }
}

fn base_probe() -> CudaProbeSnapshot {
    CudaProbeSnapshot {
        architecture: "x86_64".into(),
        gpus: vec![sample_nvidia_gpu(8151, 6713)],
        driver_cuda_compat_version: Some("12.8".into()),
        cuda_runtime_probe: Some("libcuda:/usr/lib/wsl/lib/libcuda.so.1".into()),
        cuda_runtime_state: CudaCheckState::Available,
        nvidia_cdi_valid: false,
        wsl2_dxg_ready: true,
        native_nvidia_nodes: vec![
            "/dev/nvidia0".into(),
            "/dev/nvidiactl".into(),
            "/dev/nvidia-uvm".into(),
        ],
        rootless_podman_ready: true,
    }
}

fn base_req(tool_id: &str, authorized: bool) -> CudaWorkloadRequirement {
    CudaWorkloadRequirement {
        tool_id: tool_id.into(),
        workload_gpu_supported: true,
        cuda_required: false,
        allow_cpu_fallback: true,
        required_vram_mb: 2048,
        precision_mode: Some("fp16".into()),
        supported_precision_modes: vec!["fp32".into(), "fp16".into()],
        explicit_user_authorization: authorized,
        supported_architectures: vec!["x86_64".into(), "aarch64".into()],
    }
}

#[test]
fn cuda_acceptance_suite_covers_all_11_decision_paths() {
    // 1. NVIDIA present + driver + CUDA runtime + supported workload + authorized passthrough -> CUDA
    let plan = plan_cuda_compute(&base_probe(), &base_req("pytorch", true)).unwrap();
    assert!(plan.states.gpu_execution_enabled);
    assert_eq!(plan.states.gpu_detected, CudaCheckState::Available);
    assert_eq!(plan.states.driver_available, CudaCheckState::Available);
    assert_eq!(
        plan.states.cuda_runtime_available,
        CudaCheckState::Available
    );
    assert!(matches!(
        plan.selected_backend,
        ExecutionBackendSelection::Cuda { .. }
    ));
    assert_eq!(plan.provenance.backend, "cuda");
    assert_eq!(plan.provenance.gpu_uuid.as_deref(), Some("GPU-test-5050"));

    // 2. NVIDIA present but driver unavailable -> does NOT select CUDA, falls back to CPU
    let mut no_drv = base_probe();
    no_drv.gpus[0].driver_version = None;
    let p_nodrv = plan_cuda_compute(&no_drv, &base_req("pytorch", true)).unwrap();
    assert!(!p_nodrv.states.gpu_execution_enabled);
    assert_eq!(p_nodrv.states.driver_available, CudaCheckState::Unavailable);
    assert!(matches!(
        p_nodrv.selected_backend,
        ExecutionBackendSelection::CpuFallback { .. }
    ));

    // 3. Driver available but workload profile does NOT support GPU -> stays cleanly on CPU
    let mut cpu_tool = base_req("verilator", true);
    cpu_tool.workload_gpu_supported = false;
    let p_cpu = plan_cuda_compute(&base_probe(), &cpu_tool).unwrap();
    assert!(!p_cpu.states.gpu_execution_enabled);
    assert!(!p_cpu.states.workload_gpu_supported);
    assert!(matches!(
        p_cpu.selected_backend,
        ExecutionBackendSelection::Cpu { .. }
    ));
    assert!(p_cpu.container_device_args.is_empty());

    // 4. Unknown CUDA runtime state NOT treated as available (`nvidia-smi` alone is insufficient)
    let mut unk_rt = base_probe();
    unk_rt.cuda_runtime_probe = None;
    unk_rt.cuda_runtime_state = CudaCheckState::Unknown;
    let mut req_strict = base_req("pytorch", true);
    req_strict.cuda_required = true;
    req_strict.allow_cpu_fallback = false;
    assert!(matches!(
        plan_cuda_compute(&unk_rt, &req_strict),
        Err(CudaComputeError::CudaRequiredUnavailable { .. })
    ));

    // 5. Insufficient VRAM blocks CUDA selection with specific reason
    let mut big_vram_req = base_req("pytorch", true);
    big_vram_req.required_vram_mb = 24_000;
    assert!(matches!(
        plan_cuda_compute(&base_probe(), &big_vram_req),
        Err(CudaComputeError::InsufficientVram {
            available_mb: 6713,
            required_mb: 24_000,
            ..
        })
    ));

    // 6. Unauthorized GPU passthrough fails closed
    assert!(matches!(
        plan_cuda_compute(&base_probe(), &base_req("pytorch", false)),
        Err(CudaComputeError::UnauthorizedPassthrough)
    ));

    // 7. AMD / CPU-only hosts do NOT receive NVIDIA device arguments
    let mut amd_probe = base_probe();
    amd_probe.gpus = vec![HardwareGpuDevice {
        index: 0,
        vendor: "amd".into(),
        name: "AMD Radeon".into(),
        vram_total_mb: Some(8192),
        vram_free_mb: Some(8192),
        driver_version: Some("amdgpu".into()),
        cuda_version: None,
        uuid: None,
        device_nodes: vec!["/dev/kfd".into()],
    }];
    amd_probe.wsl2_dxg_ready = false;
    amd_probe.nvidia_cdi_valid = false;
    amd_probe.native_nvidia_nodes.clear();
    let p_amd = plan_cuda_compute(&amd_probe, &base_req("pytorch", true)).unwrap();
    assert!(p_amd.container_device_args.is_empty());
    assert_eq!(p_amd.transport, ContainerGpuTransport::None);
    assert!(!p_amd.passthrough_spec.allow_gpu_cuda);

    // 8. CDI path preferred when valid CDI spec present
    let mut cdi_probe = base_probe();
    cdi_probe.nvidia_cdi_valid = true;
    let p_cdi = plan_cuda_compute(&cdi_probe, &base_req("pytorch", true)).unwrap();
    assert_eq!(p_cdi.transport, ContainerGpuTransport::NvidiaCdi);
    assert_eq!(
        p_cdi.container_device_args,
        vec!["--device".to_string(), "nvidia.com/gpu=all".to_string()]
    );

    // 9. WSL2 path passes only scoped /dev/dxg + ro WSL lib mounts (no broad /dev or /usr)
    let p_wsl = plan_cuda_compute(&base_probe(), &base_req("pytorch", true)).unwrap();
    assert_eq!(p_wsl.transport, ContainerGpuTransport::Wsl2Dxg);
    assert!(p_wsl
        .container_device_args
        .contains(&"/dev/dxg".to_string()));
    assert!(p_wsl
        .container_device_args
        .contains(&"/usr/lib/wsl/lib:/usr/lib/wsl/lib:ro".to_string()));
    assert!(!p_wsl
        .container_device_args
        .contains(&"--privileged".to_string()));

    // 10. Native Linux path passes only validated NVIDIA device nodes
    let mut nat_probe = base_probe();
    nat_probe.wsl2_dxg_ready = false;
    nat_probe.nvidia_cdi_valid = false;
    let p_nat = plan_cuda_compute(&nat_probe, &base_req("pytorch", true)).unwrap();
    assert_eq!(p_nat.transport, ContainerGpuTransport::NativeNvidiaNodes);
    assert!(p_nat
        .container_device_args
        .contains(&"/dev/nvidia0".to_string()));
    assert!(p_nat
        .container_device_args
        .contains(&"/dev/nvidia-uvm".to_string()));

    // 11. CPU fallback provenance distinct from CUDA execution
    assert_eq!(p_nodrv.provenance.backend, "cpu_fallback");
    assert!(p_nodrv.provenance.fallback_reason.is_some());
    assert!(p_cpu.provenance.fallback_reason.is_none());
    assert_eq!(p_cpu.provenance.backend, "cpu");
}
