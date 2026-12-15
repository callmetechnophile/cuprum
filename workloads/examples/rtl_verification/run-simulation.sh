#!/usr/bin/env bash
set -euo pipefail
SOURCE_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
RESULT_DIR="${1:-${SOURCE_DIR}/results}"
mkdir -p "${RESULT_DIR}"
bash "${SOURCE_DIR}/run-iverilog.sh" "${RESULT_DIR}"
bash "${SOURCE_DIR}/run-verilator.sh" "${RESULT_DIR}"
bash "${SOURCE_DIR}/run-yosys.sh" "${RESULT_DIR}"
cat "${RESULT_DIR}/iverilog-version.txt" "${RESULT_DIR}/verilator-version.txt" "${RESULT_DIR}/yosys-version.txt" > "${RESULT_DIR}/tool-versions.txt"
echo "RTL_SIMULATION_LINT_SYNTHESIS_PASS"
