# Compute Orchestration & Routing Architecture

Cuprum combines canonical workload footprint profiles (`workloads/profiles/tool_profiles.json`), live host hardware probes (`environment-engine`), and mandatory user confirmation (`execution-policy`) before executing any simulation.

## Hardware Intelligence (`environment-engine`)

`discover_local_environment()` and `discover_environment_for_paths()` detect:
- CPU core count, OS family, architecture, WSL2 vs. native Debian indicator (`/etc/os-release`)
- Total and available system RAM
- Exact filesystem capacity for `<workspace_root>` and Podman storage (including `/mnt/*` DrvFs detection)
- NVIDIA GPU name, VRAM, driver version, CUDA version (`nvcc --version` / `nvidia-smi`), and `runtime_compatibility` tags (`local_cpu`, `local_podman`, `local_buildah`, `local_cuda`)

## Mandatory Execution Policy

1. `analyze_workload` computes resource estimates with explicit values, units, confidence levels, and `predicted` vs. `measured` flags—never fabricating unknown runtime durations.
2. `execution-policy::evaluate_routing()` scores Local Debian, Colab CPU, Colab GPU, Colab TPU (when compatible), and Hybrid staged workflows without starting computation (`execution_started = false`).
3. `confirm_execution` validates user confirmation and rejects unsupported targets or unauthorized fallbacks.

## 6. Workload Routing Diagram

```mermaid
flowchart TD
    Analyze["analyze_workload (canonical tool_profiles.json)"] --> Probe["Probe Local Hardware & ColabCapabilities"]
    Probe --> Eval["evaluate_routing: Local CPU/GPU vs Colab CPU/GPU/TPU vs Hybrid"]
    Eval --> Prompt["Present Compatible Options & Recommendation (execution_started=false)"]
    Prompt --> Confirm{"Explicit User confirm_execution?"}
    Confirm -->|"No / Rejected / Incompatible"| Abort["Reject without silent fallback"]
    Confirm -->|"Local"| PodmanExec["Run rootless Podman via Rust ContainerManager"]
    Confirm -->|"Colab"| ColabExec["Execute confirmed job via colab_cli_adapter & record provenance"]
    Confirm -->|"Hybrid"| HybridExec["Run validated multi-stage workflow with checkpoints"]
```
