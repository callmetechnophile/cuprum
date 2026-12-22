# NVIDIA CUDA Runtime Qualification Report (`PR #31`)

## Environment
- **Host / Kernel Target:** Debian GNU/Linux (WSL2, `amd64` / `x86_64`)
- **Detected GPU:** `NVIDIA GeForce RTX 5050 Laptop GPU` (`GPU-ed8d7b70-c0ac-a21c-fe4b-09f4b14c4fc1`)
- **NVIDIA Driver / Compat:** `617.42` (CUDA compatibility `13.4`)
- **CUDA Runtime Probe:** `libcuda:/usr/lib/wsl/lib/libcuda.so.1`
- **Container Engine:** Rootless Podman `5.4.2` (`--cap-drop=ALL --security-opt=no-new-privileges --network=none`)
- **Transport Selected:** `wsl2_dxg` (`/dev/dxg` + read-only `/usr/lib/wsl/lib` and `/usr/lib/wsl/drivers`)

## Results Summary

| Check | Result | Observed Evidence |
|---|---|---|
| Rust Unit/Acceptance Suite (`cuda_auto_compute_tests`) | PASS | All 11 required policy/transport/VRAM/authorization/fallback cases passed (`1 passed; 0 failed`) |
| `cuprum cuda status` (via live `cuprumd` UDS IPC) | PASS | Reported `vram_total_mb: 8151`, `vram_free_mb: 6770`, `wsl2_dxg_ready: true`, `nvidia_cdi_valid: false`, `rootless_podman_ready: true` |
| `cuprum cuda plan --tool pytorch --authorize` | PASS | Selected `"backend": "cuda"` via `"transport": "wsl2_dxg"` with scoped `/dev/dxg` + `:ro` mounts |
| `cuprum cuda plan --tool verilator` (CPU-only workload) | PASS | Selected `"backend": "cpu"` with `gpu_execution_enabled: false` and empty `container_device_args` |
| Rootless Podman `nvidia-smi` | PASS | `0, NVIDIA GeForce RTX 5050 Laptop GPU, 8151 MiB, 6779 MiB, 617.42, GPU-ed8d7b70-c0ac-a21c-fe4b-09f4b14c4fc1` |
| Rootless Podman `libcuda.so.1` Alloc & H2D/D2H | PASS | `cuInit(0)`, `cuCtxCreate_v2`, `cuMemGetInfo_v2` (`7062 MiB` free / `8123 MiB` total), `4 MiB` VRAM alloc & roundtrip verified |
| Rootless Podman PTX Vector-Add Kernel | PASS | `cuModuleLoadData` + `cuLaunchKernel` (`256` GPU threads) + `cuCtxSynchronize` verified `c[10] == 110` |
| CPU-only Container Isolation | PASS | `/dev/dxg` absent (`cpu_isolation_verified=True`) |
| Native Linux CDI / Bare-Metal `/dev/nvidia*` Live Hardware Run | NOT TESTED | WSL2 host exposes `/dev/dxg` without native `/dev/nvidia0` or `/etc/cdi/nvidia.yaml`; covered via unit tests |

## Architectural Guarantees Verified
- Never runs rootful Podman or `--privileged`.
- Never conflates `nvidia-smi` driver compatibility with installed CUDA runtime.
- Refuses unauthorized passthrough and insufficient VRAM cleanly.
- Keeps CPU-only / AMD / Intel workloads free of NVIDIA device arguments.
