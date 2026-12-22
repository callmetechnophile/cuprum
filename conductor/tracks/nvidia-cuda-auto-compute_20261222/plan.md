# Plan: PR #31 — Automatic NVIDIA CUDA Compute Path

- [x] **0. Baseline & Host Probe**
  - Re-anchored `feature/nvidia-cuda-auto-compute` onto `main` (`62f32a4`) preserving `docs/implementation/nvidia-cuda-auto-compute.md`.
  - Verified host WSL2 Debian GPU environment: `NVIDIA GeForce RTX 5050 Laptop GPU` (8151 MiB total / 6713 MiB free VRAM, driver `617.42`), `/dev/dxg`, `/usr/lib/wsl/lib/libcuda.so.1`, `/usr/lib/wsl/lib/nvidia-smi`, Podman `5.4.2` rootless.
  - Audited existing hooks in `environment-engine/src/hardware.rs`, `workload-analyzer/src/lib.rs`, `execution-policy/src/lib.rs`, and `container-manager/src/lib.rs`.

- [x] **1. Extend Hardware, Workload Profile & Container Passthrough Layers**
  - `core/rust/crates/environment-engine/src/hardware.rs`: extend `HardwareGpuDevice` / `nvidia-smi` probe to capture optional `vram_free_mb` and distinguish driver compatibility vs validated runtime availability; validate NVIDIA CDI spec files rather than blind existence check; probe scoped native nodes (`/dev/nvidia0`, `/dev/nvidiactl`, `/dev/nvidia-uvm`).
  - `core/rust/crates/workload-analyzer/src/lib.rs` & `workloads/profiles/tool_profiles.json`: add optional `supported_precision_modes` and `min_vram_mb` fields with clean defaults so existing profiles keep working and GPU profiles declare minimum VRAM & precision support explicitly.
  - `core/rust/crates/container-manager/src/lib.rs`: refine `build_run_args` CUDA path to validate CDI specs before selecting CDI, include `/dev/nvidia-uvm` on native Linux when present, preserve strict rootless + `--cap-drop=ALL` + `--security-opt=no-new-privileges` (never `--privileged`), and emit zero NVIDIA flags on CPU/AMD/Intel hosts.

- [x] **2. Implement Policy-Driven CUDA Compute Planner (`cuprum-core::cuda_compute`) + IPC + CLI**
  - Create `core/rust/crates/cuprum-core/src/cuda_compute.rs` exposing the 6-state decision contract (`gpu_detected`, `driver_available`, `cuda_runtime_available`, `container_gpu_access_available`, `workload_gpu_supported`, `gpu_execution_enabled`), VRAM sufficiency verification, explicit authorization gate, CPU fallback semantics (`ExecutionBackend`), provenance recording (`cuda_compute` metadata), and safe arg planning via `container_manager::HardwarePassthroughSpec`.
  - Wire `CuprumEngine` methods (`cuda_compute_status`, `cuda_compute_plan`) in `core/rust/crates/cuprum-core/src/lib.rs`, IPC op `cuda_compute_plan` in `core/rust/crates/ipc-server/src/lib.rs`, and `cuprum cuda status|plan` in `core/rust/crates/cuprum-cli/src/lib.rs`.

- [x] **3. Add Comprehensive Unit Tests, Real Rootless Podman CUDA Qualification & Report**
  - Add `core/rust/crates/cuprum-core/tests/cuda_auto_compute_tests.rs` covering all 11 spec unit test cases (CUDA enabled when all pass; driver unavailable; unsupported workload stays CPU; unknown runtime state not treated as available; insufficient VRAM blocked; unauthorized passthrough fails closed; AMD/Intel/CPU-only emits no NVIDIA flags; valid CDI preference; WSL2 `/dev/dxg` scoped args; native `/dev/nvidia*` scoped args; distinct CPU fallback provenance).
  - Run real rootless Podman GPU qualification in WSL2 Debian on RTX 5050 (`nvidia-smi` inside rootless Podman + real GPU CUDA operation/execution using a minimal CUDA container/runtime path, plus CPU-only regression verification) and record verifiable evidence in `reports/cuda/cuda-runtime-qualification.md` & `docs/architecture/nvidia-cuda-compute.md`.

- [x] **4. Verify Locally, Push & Complete PR #31**
  - Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`, `cargo test --locked -p cuprum-core -p ipc-server -p container-manager -p environment-engine -p workload-analyzer -p cuprum-cli --lib`, `validate_registry.py`, and CUDA qualification tests in WSL Debian.
  - Update `conductor/tracks.md` and `plan.md`, check PII/secrets on diff, commit, mark PR `#31` ready, push, confirm 15/15 CI passes, and squash-merge into `main` before proceeding to `#34`, `#33`, `#36`, `#35`.
