# Specification — Cuprum P1 Engineering Execution Programme (P1.1–P1.9)

## 1. Scope & Architectural Guardrails
Implement and qualify milestones **P1.1 through P1.9** on branch `feature/p1-engineering-qualification` (branched from `main` @ `50be24a`) while strictly preserving Cuprum's architecture:
- **Rust Control Plane:** Authoritative owner of hardware discovery, container passthrough, provisioning, tool verification/lifecycle, persistent SQLite scheduler, structured observability, and external adapter mediation.
- **Python Boundary:** Restricted strictly to external Google OAuth, Google Drive, and Google Colab adapters (`adapters/`, `interfaces/python/cuprum_api/`).
- **Rootless Containers & Security:** Rootless Podman + Buildah default (`--cap-drop=ALL`, `--security-opt=no-new-privileges`, `--network=none` unless justified); no default `--privileged` or blanket `/dev` exposure; no credential logging; no KUBERNS/distributed cluster orchestration; no GUI dashboard.
- **Truthfulness Gate:** Never fabricate live hardware, tool verification, or cloud execution results. Unprovable or blocked hardware/cloud checks remain explicitly `BLOCKED` or `PARTIAL`.

---

## 2. Dependency-Ordered Implementation & Qualification Specification

### Track Order (Fix Bugs & Foundations First)
1. **P0/Schema Bugfixes & Registry Consistency:**
   - Fix `cuprum-core/src/installer.rs::save_tool_installation` / `get_tool_installation` stale v8 column mapping so all v11 columns (`installed_edition`, `image_id`, `manifest_digest`, `verified_version_output`, `verification_status_json`, `reconcile_needed`, `updated_at`, platform metadata) round-trip cleanly.
   - Fix `cuprum-core/src/drive.rs:696-703` (`WHERE os_user_id = ?` on `drive_sync_entries`/`drive_sync_checkpoints` which lack `os_user_id`) and allowlist `upload_admin_config`/`download_admin_config` in `cuprum-core/src/external_adapter.rs`.
   - Reconcile stale `138` fixtures in Rust test data (`telemetry-engine/src/lib.rs`, `cuprum-cli/tests/terminal_compatibility_tests.rs`) and document `electronics-tools.json` (`137` canonical tools) as single source of truth alongside `tool-dependency-matrix.json`.

2. **P1.2 — Hardware Passthrough (`environment-engine`, `container-manager`, `execution-policy`):**
   - Expand `environment-engine` hardware inventory to enumerate: multiple NVIDIA GPUs (`nvidia-smi` multi-line + `/dev/nvidia*` + `/dev/nvidiactl` + `/dev/nvidia-uvm`), AMD ROCm (`/dev/kfd`, `rocm-smi`), Intel/DRI (`/dev/dri/card*`, `/dev/dri/renderD*`), Vulkan (`vulkaninfo --summary`), OpenCL (`clinfo`), USB devices (`/sys/bus/usb/devices` + `lsusb` VID/PID), serial ports (`/dev/ttyUSB*`, `/dev/ttyACM*`, `/dev/ttyS*`), JTAG/SWD/FPGA/SDR probes, V4L2 cameras (`/dev/video*`), and current user device-group permissions (`video`, `render`, `dialout`, `plugdev`, permissions/ownership check).
   - Extend `ContainerManager::plan_podman_run_with_image` (with explicit authorization + device-level scoping) to emit `--device <node>` for validated explicit device grants, `--group-add` (`video`/`render`/`dialout`/`plugdev`/`keep-groups`), NVIDIA/WSL2 CDI or `/usr/lib/wsl/lib` GPU library mounts when explicitly granted and verified, and scoped GUI X11/WSLg mounts when `gui_required` + `explicit_grant`. Never expose all `/dev` or default `--privileged`.
   - Refine `execution-policy` hardware checks to distinguish USB, serial, JTAG, FPGA, SDR, network, audio, and GPU capabilities instead of collapsing all `hardware_access` into `"usb_unavailable"`.
   - Run real Podman GPU/DRI device-visibility verification on the host's NVIDIA RTX 5050 / `/dev/dri/renderD128` inside rootless Podman where supported; record USB/FPGA/SDR hardware-absent checks as `BLOCKED`.

3. **P1.3 — Architecture-Aware Provisioning (`environment-engine`, `cuprum-core`, `resolver-engine`):**
   - Complete `PackageManagerKind::Nix` adapter selection or explicit rejection consistency, parameterize distro absent-package hints instead of hardcoding Trixie only inside `resolver-engine`, and ensure provisioning strategy enforces priority: verified native package -> upstream binary -> multi-arch OCI container -> controlled source build -> explicit `Unsupported`.
   - Execute native `x86_64` verification tests; record `aarch64` native-runner scope accurately.

4. **P1.5 — Complete Tool Lifecycle (`tool-library`, `cuprum-core`, `ipc-server`, `cuprum-cli`):**
   - Formalize the 11-state tool lifecycle model (`NOT_INSTALLED`, `RESOLVING`, `DOWNLOADING`, `VERIFYING`, `INSTALLING`, `INSTALLED`, `UPDATING`, `ROLLING_BACK`, `FAILED`, `UNINSTALLING`, `REMOVED`) mapped cleanly onto `cuprum_state.sqlite` without duplicate state tables.
   - Retain `:pre-update` image digest metadata in SQLite + `tool_update_history` so `cuprum tool rollback <tool_id>` can safely restore the prior verified image when available (or fail closed when unavailable).
   - Implement dependency-aware `cuprum tool uninstall <tool_id>` (`uninstall_tool` in `tool-library`, `cuprum-core`, `ipc-server`) checking dependent installed tools and active scheduled jobs before removal, preserving project data.
   - Acquire `ImageOpLockGuard` before reading installed state in `install_tool_with_options` to close the TOCTOU window, and pass edition/license/version options through `tool_install` / `tool_update` IPC.

5. **P1.6 — Persistent Local Scheduler (`scheduler-engine`, `cuprum-core`, `ipc-server`, `cuprum-cli`):**
   - Add SQLite schema migration for priority, FIFO queue position, dependencies (`depends_on_job_ids`), resource requirements (`cpu_cores`, `memory_mb`, `gpu_required`, `required_devices`), retry count/max_retries, backend, execution attempt ID, artifact locations, and timestamps (`submitted_at`, `started_at`, `completed_at`, `exit_code`, `failure_reason`).
   - Implement deterministic background queue dispatcher inside `cuprumd` respecting priority + FIFO within equal priority, dependency completion, host CPU/RAM/GPU/device capacity limits, configurable concurrency limit, cancellation, timeout, retry policy, and duplicate-execution prevention across restarts/crashes.
   - Implement `cuprum jobs <list|submit|inspect|cancel|retry|logs|queue>` CLI commands and matching IPC handlers.

6. **P1.7 — Execution Observability (`telemetry-engine`, `result-manager`, `cuprum-core`, `ipc-server`, `cuprum-cli`):**
   - Persist structured execution logs & 9-stage trace transitions (`Submitted` -> `Dependency Resolution` -> `Provisioning` -> `Installation / Preparation` -> `Scheduling` -> `Execution` -> `Output Validation` -> `Artifact Registration` -> `Completed / Failed`) in SQLite / structured ring files with strict `redact_secrets` scrubbing and bounded retention (never pruning user project results).
   - Record real measured metrics (queue depth, duration, exit code, peak RSS/CPU/disk usage from container/cgroup or `/proc`, artifact SHA-256 hashes & sizes via `result-manager`) and surface them via `cuprum status`, `cuprum doctor`, `cuprum jobs inspect`, and `cuprum jobs logs`.

7. **P1.4 — Remaining Tool Verification (`registry/`, `tool-library`, Containerfiles):**
   - Add explicit **Verification Levels 0–5** (`Level0Metadata` .. `Level5Reproducible`) persisted alongside `VerificationAxes`.
   - Fix metadata/build defects in the 10 tracked entries (`devsim`, `openvaf`, `cace`, `kikit`, `gerbonara`, `pcb_tools`, `openhtf`, `saleae_logic`, `litert`, `apache_tvm`), including fixing `export_tool_catalog.py` URL splitting bug for `saleae_logic` and validating Containerfiles / installation routes where viable in Debian 13 (keeping blocked entries accurately marked `BLOCKED` or `LICENSE RESTRICTED`, never faked).
   - Build and qualify real Containerfiles and produce the 137-tool `reports/p1/tool-verification-matrix.md`.

8. **P1.1 — Domain-Specific Workload Qualification (`workloads/examples/`, cross-system scenarios):**
   - Build real, deterministic engineering workload fixtures (source inputs, expected outputs, validation script, reproducibility check) across all 7 domains:
     - **A. EDA & PCB:** KiCad / ngspice schematic & netlist simulation + BOM/DRC output validation.
     - **B. RTL, FPGA & ASIC:** Existing `rtl_verification` (`iverilog`, `verilator`, `yosys`, `symbiyosys` + `z3`) integrated through `cuprum jobs submit` / rootless Podman.
     - **C. Embedded Systems:** `arm-none-eabi-gcc` bare-metal firmware compile + `arm-none-eabi-size` / `readelf` ELF section validation (+ hardware flash marked `BLOCKED` when board absent).
     - **D. TCAD & Semiconductor:** Numerical solver / device model workload (`ngspice` / `gmsh` / `python3-scipy` or `devsim` if built) with PDE/IV extraction & reproducibility verification.
     - **E. RF & DSP:** `python3-scipy` / `octave` / `gnuradio` FFT + FIR filter response validation.
     - **F. AI & ML:** Real ONNX/PyTorch/NumPy inference + benchmark (+ GPU execution check if CUDA/DRI passes inside Podman; else CPU PASS + GPU noted).
     - **G. Robotics & Computer Vision:** OpenCV image processing + feature/edge validation inside `cuprum-aiml` / CV container.
   - Execute end-to-end through `cuprumd` persistent scheduler + Podman + observability + artifact hashing, recording performance/latency baselines.

9. **P1.8 & P1.9 — Live Google Drive & Google Colab Validation (`adapters/`, `cuprum-core`, `tests/`):**
   - Fix Rust `external_adapter.rs` allowlist + `drive.rs` email-change SQL + `DriveAdapter` SQLite sync-entry hydration + `colab_cli_adapter` `gpu_vram_mb` / Rust Colab job integration.
   - Check for real user OAuth credentials/CLI sessions in the environment; run live API tests if present and authorized, or report `BLOCKED` with exact deterministic local/loopback verification evidence and never fabricate live cloud success.

10. **Reports & PR Delivery:**
    - Produce all 10 qualification reports under `reports/p1/`:
      - `p1-baseline-audit.md` (done)
      - `domain-workload-qualification.md`
      - `hardware-passthrough-qualification.md`
      - `architecture-provisioning-qualification.md`
      - `tool-verification-matrix.md`
      - `tool-lifecycle-qualification.md`
      - `scheduler-qualification.md`
      - `execution-observability-qualification.md`
      - `google-drive-live-qualification.md`
      - `google-colab-live-qualification.md`
      - `p1-complete-qualification-report.md`
    - Run full `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --all-features`, `cargo test --workspace --all-features`, `cargo audit`, and Python test suites, then push `feature/p1-engineering-qualification` and open a PR against `main` (do not merge).
