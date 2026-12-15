#!/usr/bin/env bash
set -euo pipefail

SOURCE_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
RESULT_DIR="${1:-${SOURCE_DIR}/results}"
mkdir -p "${RESULT_DIR}"

for tool in iverilog vvp verilator yosys; do
  command -v "${tool}" >/dev/null 2>&1 || {
    echo "ERROR: required RTL tool not found: ${tool}" >&2
    exit 20
  }
done

{
  iverilog -V 2>&1 | sed -n '1p'
  verilator --version
  yosys -V
} > "${RESULT_DIR}/tool-versions.txt"

iverilog -g2012 -s tb_adder \
  -o "${RESULT_DIR}/adder.vvp" \
  "${SOURCE_DIR}/rtl/adder.v" "${SOURCE_DIR}/tb/tb_adder.sv"
vvp "${RESULT_DIR}/adder.vvp" | tee "${RESULT_DIR}/simulation.log"
grep -q 'SIMULATION_PASS: 5 vectors' "${RESULT_DIR}/simulation.log"

verilator --lint-only --Wall --Wno-fatal --top-module simple_adder \
  "${SOURCE_DIR}/rtl/adder.v" 2>&1 | tee "${RESULT_DIR}/verilator-lint.log"

yosys -Q -p "read_verilog ${SOURCE_DIR}/rtl/adder.v; hierarchy -check -top simple_adder; proc; opt; check; stat; write_json ${RESULT_DIR}/adder-netlist.json" \
  2>&1 | tee "${RESULT_DIR}/yosys-synthesis.log"
test -s "${RESULT_DIR}/adder-netlist.json"

# Negative control: the same testbench MUST reject a deliberately broken implementation.
iverilog -g2012 -s tb_adder \
  -o "${RESULT_DIR}/adder-buggy.vvp" \
  "${SOURCE_DIR}/negative/adder_buggy.v" "${SOURCE_DIR}/tb/tb_adder.sv"
if vvp "${RESULT_DIR}/adder-buggy.vvp" > "${RESULT_DIR}/negative-control.log" 2>&1; then
  echo "ERROR: negative control unexpectedly passed; testbench is not discriminating." >&2
  exit 21
fi
grep -q 'adder mismatch' "${RESULT_DIR}/negative-control.log"
printf '%s\n' "NEGATIVE_CONTROL_PASS: defective RTL rejected" | tee -a "${RESULT_DIR}/negative-control.log"

echo "RTL_SIMULATION_LINT_SYNTHESIS_PASS"
