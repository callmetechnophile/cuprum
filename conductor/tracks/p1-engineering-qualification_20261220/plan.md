# Implementation Plan — Cuprum P1 Engineering Execution Programme (P1.1–P1.9)

> **Conductor Gate:** No application source files will be modified until the user approves `reports/p1/p1-baseline-audit.md`, `spec.md`, and this `plan.md`.

## Phase 1 — P0 Schema Bugfixes & Registry Consistency Foundation
- [x] Fix `cuprum-core/src/installer.rs` (`save_tool_installation` / `get_tool_installation`) to persist/read all v11 `tool_installations` columns.
- [x] Fix `cuprum-core/src/drive.rs` (`auth_complete_with_identity` email-change SQL bug on `drive_sync_entries`/`drive_sync_checkpoints`), allowlist `upload_admin_config`/`download_admin_config` in `cuprum-core/src/external_adapter.rs`, and wire SQLite `sync_entries` hydration into `DriveAdapter` calls.
- [x] Update stale `138` test fixtures in `cuprum-cli/tests/terminal_compatibility_tests.rs` and `telemetry-engine/src/lib.rs` to `137` matching `electronics-tools.json`.

## Phase 2 — P1.2 Hardware Passthrough & P1.3 Architecture-Aware Provisioning
- [x] Upgrade `environment-engine` hardware discovery: multi-GPU (`nvidia-smi` + `/dev/nvidia*`), AMD `/dev/kfd`, DRI `/dev/dri/*`, Vulkan/OpenCL checks, USB (`lsusb`/sysfs), serial (`/dev/ttyUSB*`, `/dev/ttyACM*`), JTAG/FPGA/SDR/V4L2 camera detection, and user device-group/permission checks.
- [x] Upgrade `ContainerManager::plan_podman_run_with_image` & `execution-policy` for explicit scoped `--device`, `--group-add`, GPU/CDI (`nvidia-container-toolkit` / WSL2 `/usr/lib/wsl/lib` + `/usr/lib/wsl/drivers` when verified), and scoped X11/WSLg mounts; add security regression tests verifying no default `/dev` or `--privileged`.
- [x] Finalize P1.3 provisioning consistency (`pkg_adapter` Nix handling, distro-parameterized `resolver-engine` hints, priority order verification) and test live GPU/DRI container visibility in Debian WSL2.

## Phase 3 — P1.5 Complete Tool Lifecycle & P1.6 Persistent Local Scheduler
- [x] Implement 11-state lifecycle tracking, lock-before-read ordering in `install_tool_with_options`, `tool_install` edition/license passthrough, dependency-safe `uninstall_tool` (`cuprum tool uninstall`), and post-commit digest-verified `rollback_tool` (`cuprum tool rollback`) in `tool-library`, `cuprum-core`, `ipc-server`, and `cuprum-cli`.
- [x] Upgrade `scheduler-engine` + SQLite (`cuprum_jobs.sqlite`) with priority, FIFO ordering, multi-node DAG cycle detection & dependency waits, retry counts/policies, resource slot accounting (CPU/RAM/GPU/concurrency), duplicate-execution prevention across restarts, background `cuprumd` dispatcher, and `cuprum jobs <list|submit|inspect|cancel|retry|logs|queue>`.

## Phase 4 — P1.7 Execution Observability & Diagnostics
- [x] Upgrade `telemetry-engine` + `result-manager` + `cuprum-core` (`cuprum_state.sqlite`) with persistent structured logs (secret-redacted), 9-stage workload lifecycle execution traces with timestamps + execution IDs, measured metrics (queue depth, duration, peak RSS/CPU, disk, container state, artifact SHA-256 + byte size), and bounded retention excluding user project outputs.
- [x] Enhance `cuprum status`, `cuprum doctor`, `cuprum jobs inspect`, and `cuprum jobs logs` with actionable diagnostics and trace/metric output.

## Phase 5 — P1.4 Tool Verification (Levels 0–5 & 10 Remaining Entries)
- [x] Add `VerificationLevel` (`0..5`) tracking to `tool-library` & registry reporting without falsifying runtime levels.
- [x] Fix registry/catalog bugs (`saleae_logic` URL in `export_tool_catalog.py`, `tool-dependencies.yaml` invalid APT tokens, metadata gaps for `devsim`, `openvaf`, `cace`, `kikit`, `gerbonara`, `pcb_tools`, `openhtf`, `litert`, `apache_tvm`), validate Containerfiles in rootless Podman/Buildah where Debian 13 + upstream packages permit, and generate `reports/p1/tool-verification-matrix.md`.

## Phase 6 — P1.1 Domain Workload Qualification & P1.8/P1.9 Live Cloud Checks
- [x] Author and qualify reproducible fixtures across all 7 engineering domains under `workloads/examples/` (EDA/PCB, RTL/FPGA/ASIC, Embedded, TCAD, RF/DSP, AI/ML, Robotics/CV), running through `cuprum jobs submit` -> `cuprumd` -> rootless Podman -> `result-manager` + reproducibility repeat run.
- [x] Verify Drive (`P1.8`) and Colab (`P1.9`) fixes (`upload_admin_config`, `drive.rs` identity SQL, `colab_adapter`, `gpu_vram_mb`), probe for authorized live credentials/CLI sessions cleanly (recording exact `BLOCKED` status for absent OAuth credentials).

## Phase 7 — Regression, Performance Baselines, Qualification Reports & PR
- [x] Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --all-features`, `cargo test --workspace --all-features`, `cargo audit`, and Python tests.
- [x] Write all remaining qualification reports under `reports/p1/` including `p1-complete-qualification-report.md`.
- [x] Review full diff, commit cleanly in logical groups on `feature/p1-engineering-qualification`, push, and open a PR against `main` (do not merge).

---

## Handoff Summary (Roo Code / FreeLLMAPI Modular Notes)
- **Active Branch:** `feature/p1-engineering-qualification` off `main` (`50be24a`).
- **Build/Test Caches:** Always use `/mnt/d/Packages/rustup-linux`, `/mnt/d/Packages/cargo-linux`, `/mnt/d/Packages/target-linux`, and `/mnt/d/Packages/venv-cuprum-qual` inside Debian WSL2.
- **No Fabrication Rule:** Never promote tools above verified runtime level, never mock GPU/hardware/Drive/Colab results as live passes.
