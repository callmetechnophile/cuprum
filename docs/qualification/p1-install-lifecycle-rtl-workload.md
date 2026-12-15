# P1.0 / P1.1 — Installation Lifecycle and RTL Workload Qualification

## Purpose

This milestone adds executable acceptance evidence for two product-critical workflows:

- **P1.0 — Installation lifecycle:** install a signed local release, upgrade it, reject a corrupted update without replacing the trusted installation, recover from the retained checkpoint, and uninstall without deleting user project data.
- **P1.1 — Engineering workload execution:** run a real RTL design through simulation, lint, synthesis elaboration, a deliberately failing negative control, and formal proof inside rootless OCI environments.

## P1.0 acceptance coverage

The Linux installer integration test runs against actual compiled `cuprum` and `cuprumd` binaries and a locally signed release bundle.

| Scenario | Expected result |
|---|---|
| Fresh signed install | Both binaries and installation metadata are installed. |
| Interrupted checkpoint present | A subsequent trusted install completes and clears the checkpoint. |
| Upgrade to a newer signed release | Version metadata advances; user files remain. |
| Corrupted release archive | SHA-256 validation rejects the update before replacing either executable. |
| Failed-update recovery | Reinstalling the last trusted bundle clears the checkpoint and retains the installed version. |
| Safe uninstall | Binaries/cache are removed; projects and backups remain. |

The lifecycle test uses `--skip-packages`, `--skip-systemd`, and `--skip-doctor` with isolated temporary paths. It validates release integrity, installation file operations, recovery metadata, upgrade behavior, and preservation semantics. It does **not** prove package-manager provisioning, systemd activation, or a full clean-machine host installation. Those remain separate native-runner acceptance gates.

## P1.1 reference workload

Location: `workloads/examples/rtl_verification/`

The example is a 4-bit combinational adder. Cuprum records four independent jobs against the registry tool IDs and their actual category/per-tool images. Its workload stages are:

1. Icarus Verilog: five positive simulation vectors plus a negative control that must reject a deliberately incorrect subtractor.
2. Verilator: RTL lint.
3. Yosys: elaboration, optimization, consistency checks, statistics, and JSON netlist export.
4. SymbiYosys + Z3: prove the arithmetic assertion.

The workflow builds three OCI images: the IC design category image for Icarus/Verilator, the FPGA category image for Yosys, and the SymbiYosys per-tool image for formal proof. It starts the real Rust `cuprumd` daemon, creates a project through `project_create`, submits `analyze_workload`, checks the local routing option, requires explicit `confirm_execution`, and executes both stages through the `start_job` IPC operation. The daemon's `CuprumEngine` resolves each registry image reference, creates rootless Podman plans, enforces `--network=none`, `--cap-drop=ALL`, and `--security-opt=no-new-privileges`, and mounts the project at `/workspace`. The orchestrator then queries job status and collected execution provenance, validates output artifacts, hashes the evidence, and uploads the project results and manifest as a GitHub Actions artifact.

## CI acceptance criteria

The `P1.1 RTL Reference Workload` job must fail if:

- a required tool is absent;
- positive simulation does not print `SIMULATION_PASS`;
- the defective design unexpectedly passes;
- Verilator or Yosys exits unsuccessfully;
- the synthesis netlist is absent;
- SymbiYosys does not report `DONE (PASS`;
- evidence files are not uploaded.

The complete CI run must pass before this milestone is considered qualified.

## Evidence boundaries

This is a reference workload, not a complete FPGA toolchain qualification. It does not establish:

- synthesis equivalence against a production design;
- place-and-route, timing closure, or bitstream generation;
- vendor FPGA tool support;
- board programming, JTAG, USB, or physical hardware behavior;
- analog, mixed-signal, or silicon correctness;
- cross-architecture support for every engineering tool.

The reference example proves that Cuprum can host and execute a small deterministic engineering workload and preserve its evidence. The next step is to integrate this workload with Cuprum's Rust-owned project, tool provisioning, job execution, and result-management APIs, then validate those APIs end-to-end.
