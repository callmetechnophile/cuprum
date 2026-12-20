# P1.2 Hardware Passthrough Qualification Report

- **Branch:** `feature/p1-engineering-qualification`
- **Primary Files:**
  - [environment-engine/src/hardware.rs](file:///d:/cuprum/core/rust/crates/environment-engine/src/hardware.rs)
  - [container-manager/src/lib.rs](file:///d:/cuprum/core/rust/crates/container-manager/src/lib.rs)
- **Policy Principle:** Least-privilege hardware passthrough. Never pass raw `/dev` or default `--privileged`; only scoped `--device`, `--group-add`, and explicit read-only WSLg/WSL driver mounts when explicitly requested and authorized (`allow_hardware_access: true`).

---

## Implemented Capabilities

1. **Live Multi-Layer Hardware Inventory (`environment-engine`):**
   - **GPUs & Compute Drivers:** Multi-GPU `nvidia-smi` parsing, `/dev/nvidia*`, AMD `/dev/kfd`, DRI `/dev/dri/renderD*` + `/dev/dri/card*`, WSL2 `/dev/dxg`, plus `rocm-smi`, `vulkaninfo`, `clinfo` capability probing with 30s probe caching (`CUPRUM_NO_HARDWARE_CACHE` bypass) while keeping device node scans live.
   - **USB / Serial / Embedded / Robotics Devices:** `/sys/bus/usb/devices`, `lsusb`, `/dev/ttyUSB*`, `/dev/ttyACM*`, V4L2 `/dev/video*`, FPGA/JTAG & SDR VID/PID classification.
   - **Group Membership Checks:** Reads active UID/groups (`video`, `render`, `plugdev`, `dialout`) to flag host permission blockers honestly.
2. **Scoped Podman Container Passthrough (`ContainerManager::plan_podman_run_with_image`):**
   - Validates explicit device allowlist paths (rejects traversal/wildcards).
   - Appends `--group-add=keep-groups` alongside scoped `--device` nodes.
   - For WSL2 CUDA GPU passthrough without CDI (`--device nvidia.com/gpu=all`), maps `--device /dev/dxg`, `-v /usr/lib/wsl/lib:/usr/lib/wsl/lib:ro`, `-v /usr/lib/wsl/drivers:/usr/lib/wsl/drivers:ro` (fixed during P1 qualification), and `-e LD_LIBRARY_PATH=/usr/lib/wsl/lib` — **without** `--privileged` and keeping `--cap-drop=ALL --security-opt=no-new-privileges`.
   - Blocks dangerous environment overrides (`LD_PRELOAD`, `LD_AUDIT`, `BASH_ENV`, `ENV`).

---

## Verification Evidence

| Check | Scope | Result | Observed Evidence |
|---|---|---|---|
| **Live Rootless Podman GPU Passthrough** | `localhost/cuprum-aiml:latest` with `--cap-drop=ALL --security-opt=no-new-privileges --group-add=keep-groups --device /dev/dri/renderD128 --device /dev/dxg -v /usr/lib/wsl/lib:/usr/lib/wsl/lib:ro -v /usr/lib/wsl/drivers:/usr/lib/wsl/drivers:ro -e LD_LIBRARY_PATH=/usr/lib/wsl/lib` | **PASS** | `/usr/lib/wsl/lib/nvidia-smi --query-gpu=name,driver_version,memory.total --format=csv,noheader` returned `NVIDIA GeForce RTX 5050 Laptop GPU, 617.42, 8151 MiB` |
| **USB / Serial Hardware Check on WSL2 Host** | Live `cuprum doctor --json` check against Debian 13 WSL2 host | **PASS** (Honest Unavailable) | Host properly reported `usb_hardware: unavailable` (`reason: "/dev/bus/usb unavailable"`), confirming no synthetic USB device fabrication |
| **`environment-engine` Unit Tests** | `parses_multi_gpu_nvidia_smi_and_classifies_usb_devices` + 10 others | **PASS** (`11/11`) | Verified in full `cargo test --workspace` run |
| **`container-manager` Security Regression** | `p1_2_hardware_passthrough_requires_grant_and_validates_device_allowlist` | **PASS** | Verifies ungranted passthrough blocked, valid devices scoped, unsafe paths rejected |
| **`execution-policy` & `security-manager`** | `blocks_local_execution_when_gui_usb_or_netns_unavailable`, `denies_unauthorized_privileged_container` | **PASS** (`2/2`, `6/6`) | Confirms `--privileged` remains denied without explicit privileged grant |
| **Unplugged Physical USB/JTAG/Serial/V4L2 Hardware** | Physical board flashing, live FTDI/ST-Link, physical camera capture | **BLOCKED (External Hardware)** | No physical USB microcontroller/JTAG/V4L2 device attached to test runner; `/dev/bus/usb` absent in WSL2 |
