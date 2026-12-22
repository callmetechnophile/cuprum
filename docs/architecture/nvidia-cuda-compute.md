# Automatic NVIDIA CUDA Compute Path (`PR #31`)

- Implemented across `environment-engine::hardware`, `workload-analyzer`, `container-manager`, `cuprum-core::cuda_compute`, `ipc-server`, and `cuprum-cli` (`cuprum cuda status|plan`).
- **Six-State Readiness Contract:** Separates `gpu_detected`, `driver_available`, `cuda_runtime_available`, `container_gpu_access_available`, `workload_gpu_supported`, and `gpu_execution_enabled`. Unknown states fail closed rather than aliasing to available.
- **Scoped Rootless Podman Transport (`--privileged` forbidden):**
  1. Validated NVIDIA CDI specification (`/etc/cdi/nvidia.yaml` or `/var/run/cdi/nvidia.yaml` containing `cdiVersion` + `nvidia.com/gpu`).
  2. WSL2 `/dev/dxg` + read-only `/usr/lib/wsl/lib` (and `/usr/lib/wsl/drivers` if present).
  3. Native Linux validated `/dev/nvidia*` nodes (`/dev/nvidia0`, `/dev/nvidiactl`, `/dev/nvidia-uvm`).
- **VRAM & Fallback Invariants:** Compares `required_vram_mb` against probed `vram_free_mb`/`vram_total_mb`; requires `explicit_user_authorization`; emits zero NVIDIA flags on CPU/AMD/Intel hosts; records explicit `ExecutionBackendSelection::Cuda` vs `Cpu` vs `CpuFallback { reason }` provenance.
