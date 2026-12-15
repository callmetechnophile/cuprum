#!/usr/bin/env bash
set -euo pipefail
SOURCE_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
RESULT_DIR="${1:-${SOURCE_DIR}/results}"
mkdir -p "${RESULT_DIR}"
command -v yosys >/dev/null 2>&1 || { echo "ERROR: yosys not found" >&2; exit 23; }
yosys -V > "${RESULT_DIR}/yosys-version.txt"
yosys -Q -p "read_verilog ${SOURCE_DIR}/rtl/adder.v; hierarchy -check -top simple_adder; proc; opt; check; stat; write_json ${RESULT_DIR}/adder-netlist.json" \
  2>&1 | tee "${RESULT_DIR}/yosys-synthesis.log"
test -s "${RESULT_DIR}/adder-netlist.json"
echo "YOSYS_SYNTHESIS_PASS"
