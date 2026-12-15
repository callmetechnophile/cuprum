#!/usr/bin/env bash
set -euo pipefail
SOURCE_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
RESULT_DIR="${1:-${SOURCE_DIR}/results}"
mkdir -p "${RESULT_DIR}"
for tool in iverilog vvp; do
  command -v "${tool}" >/dev/null 2>&1 || { echo "ERROR: required tool not found: ${tool}" >&2; exit 20; }
done
iverilog -V 2>&1 | sed -n '1p' > "${RESULT_DIR}/iverilog-version.txt"
iverilog -g2012 -s tb_adder -o "${RESULT_DIR}/adder.vvp" \
  "${SOURCE_DIR}/rtl/adder.v" "${SOURCE_DIR}/tb/tb_adder.sv"
vvp "${RESULT_DIR}/adder.vvp" | tee "${RESULT_DIR}/simulation.log"
grep -q 'SIMULATION_PASS: 5 vectors' "${RESULT_DIR}/simulation.log"
iverilog -g2012 -s tb_adder -o "${RESULT_DIR}/adder-buggy.vvp" \
  "${SOURCE_DIR}/negative/adder_buggy.v" "${SOURCE_DIR}/tb/tb_adder.sv"
if vvp "${RESULT_DIR}/adder-buggy.vvp" > "${RESULT_DIR}/negative-control.log" 2>&1; then
  echo "ERROR: negative control unexpectedly passed; testbench is not discriminating." >&2
  exit 21
fi
grep -q 'adder mismatch' "${RESULT_DIR}/negative-control.log"
printf '%s\n' "NEGATIVE_CONTROL_PASS: defective RTL rejected" | tee -a "${RESULT_DIR}/negative-control.log"
echo "IVERILOG_SIMULATION_AND_NEGATIVE_CONTROL_PASS"
