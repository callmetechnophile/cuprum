# Spec: PR #31 — Automatic NVIDIA CUDA Compute Path

## Source Specification
- [nvidia-cuda-auto-compute.md](../../../docs/implementation/nvidia-cuda-auto-compute.md)

## Requirements Summary
1. **Six-State Explicit CUDA Readiness Contract (Non-Collapsed):**
   - Preserve `CudaCheckState` (`available`, `unavailable`, `unknown`) and explicit decision fields without collapsing into a single boolean:
     - `gpu_detected`
     - `driver_available` (via `nvidia-smi` or equivalent supported probe — driver compatibility version is NOT proof of toolkit/runtime installation)
     - `cuda_runtime_available` (validated host/image CUDA runtime & libcuda availability)
     - `container_gpu_access_available` (validated CDI spec, WSL2 `/dev/dxg` + `/usr/lib/wsl/lib`, or native `/dev/nvidia*` nodes)
     - `workload_gpu_supported` (derived from `workload-analyzer::CanonicalProfile` `gpu_supported`, `supported_precision_modes`, and `min_vram_mb`)
     - `gpu_execution_enabled` (all checks pass AND explicit user authorization is present)
2. **VRAM & Hardware Preflight + Safe CPU Fallback:**
   - Probe both total and **free** VRAM (e.g., via `nvidia-smi --query-gpu=index,name,memory.total,memory.free,driver_version,uuid`) without fabricating defaults on missing probes.
   - Compare available VRAM against the workload's `min_vram_mb` and block CUDA overcommit with a clear reason.
   - When `allow_cpu_fallback` is true and the workload supports CPU execution, fall back cleanly to CPU with explicit `ExecutionBackend::CpuFallback { reason }` provenance (never labeling CPU fallback as CUDA).
   - Refuse silent CPU fallback when a workload explicitly requires CUDA.
3. **CDI, WSL2 `/dev/dxg`, and Native Linux Rootless Podman Integration:**
   - Reuse existing `environment-engine::hardware`, `workload-analyzer`, `execution-policy`, and `container-manager::HardwarePassthroughSpec`.
   - Validate CDI YAML (`/etc/cdi/nvidia.yaml` / `/var/run/cdi/nvidia.yaml`) rather than trusting file existence alone; prefer valid CDI first.
   - On WSL2, emit scoped `--device /dev/dxg` + read-only `/usr/lib/wsl/lib` (and `/usr/lib/wsl/drivers` if present) without overriding container `LD_LIBRARY_PATH` destructively or broadening `/dev` / `/usr`.
   - On native Linux, emit only validated `/dev/nvidia*` device nodes (including `nvidia-uvm` if present).
   - Strictly forbid rootful fallback, `--privileged` GPU shortcuts, or automatic host driver mutation.
   - Require explicit user authorization (`explicit_grant`) before enabling hardware passthrough.
   - Never pass NVIDIA device flags on AMD/Intel/CPU-only hosts.
4. **Provenance, IPC & CLI:**
   - Record execution backend (`cuda` vs `cpu` vs `cpu_fallback`), GPU model/UUID, driver/CUDA compatibility, allocated/observed VRAM, and timing in provenance / IPC / CLI (`cuprum cuda status|plan` or integrating seamlessly into `cuprum analyze` / `doctor` / `cuda_compute_plan` IPC).
   - Perform both comprehensive Rust unit/integration tests AND a real CUDA workload qualification inside rootless Podman on this WSL2 RTX 5050 host (`nvidia-smi` + actual GPU computation / `libcuda` execution inside rootless Podman, plus CPU-only regression check).
