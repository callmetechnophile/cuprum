# NVIDIA CUDA Automatic Compute — Implementation Specification

## Status

Proposed implementation scope. This document does not claim that automatic CUDA execution is already implemented or qualified.

## Objective

When Cuprum detects a usable NVIDIA GPU, it must automatically select CUDA acceleration for workloads whose tool profile and execution backend support it. Workloads that do not support GPU execution remain on CPU. A GPU being present is not, by itself, proof that CUDA execution is available.

## Runtime decision contract

Cuprum must distinguish these states:

- `gpu_detected`: NVIDIA hardware is visible to the Linux execution environment.
- `driver_available`: the NVIDIA driver interface is operational (validated through `nvidia-smi` or an equivalent supported probe).
- `cuda_runtime_available`: a compatible CUDA runtime is usable by the selected workload image or host backend.
- `container_gpu_access_available`: the target rootless Podman container can access the GPU through NVIDIA CDI or the supported WSL2 device/library passthrough.
- `workload_gpu_supported`: the selected tool profile declares a supported CUDA backend.
- `gpu_execution_enabled`: all required conditions pass and the execution request is authorized.

Do not collapse these states into a single boolean. Preserve unknown and unavailable as distinct results.

## Required execution behaviour

1. Discover NVIDIA devices, UUID, VRAM, driver version, CUDA compatibility information, and relevant device nodes.
2. Validate the host driver and runtime. Treat the CUDA version reported by `nvidia-smi` as driver compatibility information, not proof that the CUDA toolkit or a workload runtime is installed.
3. Select CUDA only when the workload profile supports it and the selected environment passes runtime checks.
4. Prefer NVIDIA Container Device Interface (CDI) for Podman when a valid NVIDIA CDI specification is present.
5. Support WSL2 NVIDIA passthrough using `/dev/dxg` and read-only mounts of the WSL-provided driver libraries where those paths exist.
6. Support native Linux NVIDIA device nodes without granting broad host access. Never use `--privileged` as a GPU-enablement shortcut.
7. Preserve rootless Podman execution, capability dropping, no-new-privileges, existing network isolation, and the device-path allowlist.
8. Require explicit user authorization for hardware passthrough. Automatic detection and workload selection must not silently grant device access.
9. Check available VRAM against the workload's declared or estimated requirement. Reject or request an explicit alternative when the requirement cannot be satisfied; do not silently overcommit.
10. Fall back to CPU only when the workload permits it. Report the fallback reason and do not label a CPU run as CUDA-enabled.
11. Record actual execution backend, GPU identity, driver/runtime compatibility, allocated/observed VRAM where measurable, and timing in job provenance.

## Workload integration

- Use workload-specific CUDA-capable images and libraries. Do not inject CUDA libraries into arbitrary images and assume compatibility.
- PyTorch, CuPy, and other framework backends must perform their own runtime availability checks inside the actual execution environment.
- Workload profiles must explicitly declare GPU support, supported precision modes, and any minimum VRAM requirements.
- Keep CPU implementations available for workloads that support both CPU and CUDA.
- Do not compile custom CUDA kernels or install/replace host NVIDIA drivers as part of this milestone.

## Existing Cuprum integration points

The implementation must connect and verify the existing GPU discovery in `environment-engine`, workload metadata in `workload-analyzer`, routing in `execution-policy`, and scoped device passthrough in `container-manager`. Avoid creating a second, conflicting GPU inventory or execution policy.

The current container planning API exposes `HardwarePassthroughSpec::allow_gpu_cuda` and already has CDI and WSL2 passthrough branches. The missing work is the safe, policy-driven connection from detected capability and workload requirements to an authorized, verified CUDA execution path.

## Acceptance tests

### Unit tests

- NVIDIA device present + CUDA driver available + supported workload + authorized passthrough selects CUDA.
- NVIDIA device present but driver unavailable does not select CUDA.
- Driver available but workload profile does not support GPU stays on CPU.
- Unknown CUDA/runtime state is not treated as available.
- Insufficient VRAM blocks CUDA selection with a specific reason.
- Unauthorized GPU passthrough fails closed.
- AMD/Intel/CPU-only hosts do not receive NVIDIA-specific device arguments.
- CDI path is preferred when a valid CDI spec is present.
- WSL2 path includes only the required scoped device and read-only driver-library mounts.
- Native Linux path passes only validated NVIDIA device nodes.
- CPU fallback is recorded distinctly from successful CUDA execution.

### Runtime qualification

Run on a supported NVIDIA Linux host and a supported WSL2 host:

1. Run `nvidia-smi` from the Cuprum daemon execution context.
2. Verify GPU device visibility inside rootless Podman.
3. Run a small CUDA workload (for example, a PyTorch matrix multiplication) inside the selected workload image.
4. Assert that the framework reports CUDA available and that the operation executes on the NVIDIA device.
5. Record GPU model, driver/runtime versions, execution backend, and peak VRAM where measurable.
6. Repeat on a CPU-only host and verify unchanged CPU execution.

A host-side `nvidia-smi` result alone is not a passing container CUDA test.

## Security and compatibility constraints

- No rootful Podman fallback.
- No `--privileged` GPU fallback.
- No automatic host driver installation or mutation.
- No broad `/dev`, `/usr`, or writable driver-library mounts.
- No silent CPU fallback for a workload that explicitly requires CUDA.
- Preserve x86_64 and ARM64 awareness; only advertise CUDA when the actual device, driver, architecture, and workload image are compatible.
- Preserve local Unix-domain socket IPC. This feature does not introduce remote execution.

## Completion criteria

The feature is complete only when the unit tests pass and runtime qualification demonstrates a real CUDA operation inside rootless Podman. Detection-only success, argument-generation tests, or a mocked `torch.cuda.is_available()` result are insufficient.
