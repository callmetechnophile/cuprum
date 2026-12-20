# P1.1 Domain-Specific Workload Qualification Report

- **Branch:** `feature/p1-engineering-qualification`
- **Orchestrator:** [run_p1_domain_qualification.py](file:///d:/cuprum/workloads/examples/run_p1_domain_qualification.py)
- **Execution Path:** `run_p1_domain_qualification.py` -> `cuprumd` UDS IPC (`submit_job`, `inspect_job`, `job_logs`, `observability_summary`, `queue_status`, `system_shutdown`) -> `SchedulerEngine` (SQLite WAL) -> `CuprumEngine::prepare_queued_podman_job` -> rootless `podman run` -> `result-manager` SHA-256 artifact collector.
- **CLI Smoke Checks:** `--version` (`exit 0`, `18795.46 ms`), `status --json` (`exit 0`, `164.23 ms`), `doctor --json` (`exit 0`, `27685.59 ms`), `jobs queue --json` (`exit 0`, `2305.66 ms`).

---

## Domain Coverage & Two-Run Determinism Matrix

| Domain | Tool(s) & Pod Image | Fixture Directory & Entry Script | Positive Validation | Negative Control | Run 1 -> Run 2 Output / SHA-256 | Repeatability | Status |
|---|---|---|---|---|---|---|---|
| **A. EDA & PCB** | `ngspice` (`localhost/cuprum-icdesign:latest`) | [eda_pcb_rc](file:///d:/cuprum/workloads/examples/eda_pcb_rc) / `run-eda-rc.sh` | `1 kHz` RC cutoff `vm_1k` in `[0.68, 0.73]` (`0.7071067`) + `CU_RC_MEAS_DONE` | [bad_netlist.cir](file:///d:/cuprum/workloads/examples/eda_pcb_rc/bad_netlist.cir) rejected (non-zero exit verified) | `0.7071067` == `0.7071067` (`10` artifacts, `9588` B) | **MATCH** (`true`) | **PASS** |
| **B. RTL / FPGA / ASIC** | `iverilog` -> `verilator` -> `yosys` -> `symbiyosys` 4-stage DAG (`cuprum-icdesign`, `cuprum-fpga`, `cuprum-tool-symbiyosys`) | [rtl_verification](file:///d:/cuprum/workloads/examples/rtl_verification) (`run-iverilog.sh`, `run-verilator.sh`, `run-yosys.sh`, `run-formal.sh`) | 4-bit adder sim, C++ lint, Yosys synthesis JSON, SymbiYosys + Z3 formal pass | Missing/failing assertions trapped by `set -euo pipefail` & formal proof | `adder-netlist.json` SHA-256 `6274882c682f5cc2c794e3f58226ab6574bc97c358ea8b6fc45c5a9f98ae64b0` == identical (`47` artifacts on final formal stage) | **MATCH** (`true`) | **PASS** |
| **C. Embedded Systems** | `arm_gnu_toolchain` (`localhost/cuprum-embedded:latest`) | [embedded_firmware](file:///d:/cuprum/workloads/examples/embedded_firmware) / `run-embedded.sh` | Cross-compiled Cortex-M4 `firmware.elf` (`arm-none-eabi-gcc`), linker script [linker.ld](file:///d:/cuprum/workloads/examples/embedded_firmware/linker.ld), ELF header & `size` verified | Invalid assembly/linker failure exits non-zero (`arm-none-eabi-objcopy`/size gate) | `firmware.elf` SHA-256 `611ac1bf7d16ee6ecea0ab052f77f09ab334b21c18357cab2e8cfd464865581c` == identical (`8` artifacts, `70278` B) | **MATCH** (`true`) | **PASS** |
| **D. TCAD & Semiconductor** | `elmer_fem` (`localhost/cuprum-tool-elmer-fem:latest`) | [tcad_fem](file:///d:/cuprum/workloads/examples/tcad_fem) / `run-tcad.sh` | `ElmerGrid` + `ElmerSolver` 2D Poisson electrostatics [poisson.sif](file:///d:/cuprum/workloads/examples/tcad_fem/poisson.sif), `ELMER SOLVER FINISHED` + `.vtu` (`15057` B) | `ElmerSolver nonexistent.sif` rejected non-zero | Stripped `.vtu` payload SHA-256 `cfc43ec49ababcb12627cb4ad925e2d7f30591123c84640422a55f53f844b665` == identical (`15` artifacts, `35620` B; note raw `.vtu` embeds 2-byte XML header timestamp `started at:`) | **MATCH** (`true`) | **PASS** |
| **E. RF & DSP** | `gnu_octave` (`localhost/cuprum-rf-dsp:latest`) | [rf_dsp_fft](file:///d:/cuprum/workloads/examples/rf_dsp_fft) / `run-rf-dsp.sh` | `1 kHz` FFT tone + FIR low-pass filter analysis [dsp_filter_fft.m](file:///d:/cuprum/workloads/examples/rf_dsp_fft/dsp_filter_fft.m) | Out-of-bounds assertion inside script exits non-zero | `peak_hz = 996.094` == `996.094` (`7` artifacts, `17050` B) | **MATCH** (`true`) | **PASS** |
| **F. AI & ML** | `pytorch` (`localhost/cuprum-aiml:latest`, `/usr/bin/python3`) | [aiml_inference](file:///d:/cuprum/workloads/examples/aiml_inference) / `run-aiml.sh` | Deterministic PyTorch + ONNX Runtime + scikit-learn smoke inference [infer_benchmark.py](file:///d:/cuprum/workloads/examples/aiml_inference/infer_benchmark.py) | `--bad-input` mismatched tensor shape rejected non-zero | `inference_sha256` `51695554470be6d320c0c77fcf2310c64be32e60764fb76a248a931975e8ae3c` == identical (`6` artifacts, `4515` B) | **MATCH** (`true`) | **PASS** |
| **G. Robotics & CV** | `opencv` (`localhost/cuprum-aiml:latest`, `/usr/bin/python3`) | [robotics_cv](file:///d:/cuprum/workloads/examples/robotics_cv) / `run-robotics-cv.sh` | Synthetic chessboard/Canny edge calibration (`edges.png`) [vision_calibration.py](file:///d:/cuprum/workloads/examples/robotics_cv/vision_calibration.py) | `--negative-control` blank image rejected non-zero | `edges_raw_sha256` `d3ef3ae6ef39e4af7bc0b1dd8ea4a1d5182a4fa361a73bb337ed6cf813edccf6` == identical (`7` artifacts, `7315` B) | **MATCH** (`true`) | **PASS** |

---

## Aggregate Execution Metrics (20 Real Jobs)

- **Daemon Startup Time:** `19312.48 ms` (live host hardware/platform preflight + SQLite migrations v12)
- **Daemon Resident Set Size (`VmRSS`):** `19844 KiB` (~`19.4 MiB`)
- **Scheduler Throughput:** `20/20` jobs completed (`0` failed, `0` cancelled), respecting DAG dependencies in `B_rtl_fpga` (`queue_wait_ms` `33254 ms` / `32949 ms` on dependent formal stage waiting on `iverilog -> verilator -> yosys`).
- **Observability Counts:** `140` 7-stage trace spans (`submitted`, `architecture_preflight`, `dependency_resolution`, `provisioning`, `container_start`, `artifact_collection`, `completion`), `378` structured log rows, `20` `measured: true` metric rows.
- **SQLite Sizes After Run:** `cuprum_state.sqlite` `446464 B`, `cuprum.sqlite` `4096 B`, `cuprum_jobs.sqlite` `4096 B`, `cuprum_drive.sqlite` `4096 B`.
- **Clean Shutdown:** `system_shutdown` returned `clean_shutdown: true`.
