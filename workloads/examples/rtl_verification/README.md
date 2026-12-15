# Cuprum Reference Workload: RTL Verification

This is an executable, deliberately small reference workload for qualifying Cuprum's environment and artifact lifecycle. It is not a claim that Cuprum has completed FPGA synthesis, place-and-route, timing closure, or hardware validation.

## Workload

The design is a 4-bit combinational adder with a 5-bit carry output. Cuprum runs four separately tracked tool jobs:

1. **Icarus Verilog** executes five deterministic test vectors and a negative control. The negative control must reject a deliberately defective subtractor.
2. **Verilator** performs RTL lint.
3. **Yosys** elaborates, optimizes, checks, and exports a JSON netlist.
4. **SymbiYosys + Z3** prove the combinational arithmetic assertion.

## Execute through the Cuprum control plane

The CI acceptance path is `run-through-cuprum.py`. It starts the Rust `cuprumd` daemon, creates a Cuprum project, associates all four tools, copies the workload into that project, asks the workload analyzer for local execution options, requires explicit local confirmation, and submits four real `start_job` RPCs:

- `iverilog` and `verilator`: `cuprum-icdesign` category image.
- `yosys`: `cuprum-fpga` category image.
- `symbiyosys`: dedicated per-tool image.

It then queries job status and collected provenance, validates the output files, hashes the evidence, and writes a run manifest.

Build the three images using the exact registry-resolved references, then invoke the orchestrator:

```bash
buildah bud -f environments/icdesign/Containerfile -t localhost/cuprum-icdesign:latest .
buildah bud -f environments/fpga/Containerfile -t localhost/cuprum-fpga:latest .
buildah bud -f environments/fpga/tools/symbiyosys.Containerfile \
  -t localhost/cuprum-tool-symbiyosys:latest .
cargo build --locked --manifest-path core/rust/Cargo.toml -p ipc-server --bin cuprumd
python3 workloads/examples/rtl_verification/run-through-cuprum.py \
  --daemon core/rust/target/debug/cuprumd \
  --repo-root "$PWD" \
  --workspace /tmp/cuprum-rtl-workspace \
  --results /tmp/cuprum-rtl-results
```

This is the preferred end-to-end path. It exercises Cuprum's project, workload analysis, execution confirmation, scheduler, Podman job execution, provenance, and results APIs—not just direct container commands.

## Run the tool scripts directly (diagnostic mode)

Build the category image from the repository root:

```bash
buildah bud -f environments/fpga/Containerfile -t localhost/cuprum-fpga:ci .
mkdir -p /tmp/cuprum-rtl-results
podman run --rm --network=none --cap-drop=ALL \
  -v "$PWD/workloads/examples/rtl_verification:/src:ro" \
  -v /tmp/cuprum-rtl-results:/results:Z \
  localhost/cuprum-fpga:ci \
  bash /src/run-simulation.sh /results
```

Build the dedicated SymbiYosys image and run the formal stage:

```bash
buildah bud -f environments/fpga/tools/symbiyosys.Containerfile \
  -t localhost/cuprum-symbiyosys:ci .
podman run --rm --network=none --cap-drop=ALL \
  -v "$PWD/workloads/examples/rtl_verification:/src:ro" \
  -v /tmp/cuprum-rtl-results:/results:Z \
  localhost/cuprum-symbiyosys:ci \
  bash /src/run-formal.sh /results
```

## Expected evidence

- `tool-versions.txt`
- `simulation.log`
- `verilator-lint.log`
- `yosys-synthesis.log`
- `adder-netlist.json`
- `negative-control.log`
- `formal/formal.log` and SymbiYosys engine output

The scripts fail closed if a required executable is missing, a positive simulation fails, the negative control passes, synthesis emits no netlist, or the formal proof does not report PASS.

## Scope boundaries

This workload validates command-level simulation, lint, synthesis elaboration, and a bounded combinational formal proof in pinned-base OCI images. It does not validate vendor FPGA tools, board programming, physical timing, analog behavior, hardware I/O, or full project flows.
