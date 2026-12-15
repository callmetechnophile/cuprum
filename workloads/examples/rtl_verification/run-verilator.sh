#!/usr/bin/env bash
set -euo pipefail
SOURCE_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
RESULT_DIR="${1:-${SOURCE_DIR}/results}"
mkdir -p "${RESULT_DIR}"
command -v verilator >/dev/null 2>&1 || { echo "ERROR: verilator not found" >&2; exit 22; }
verilator --version > "${RESULT_DIR}/verilator-version.txt"
verilator --lint-only --Wall --Wno-fatal --top-module simple_adder \
  "${SOURCE_DIR}/rtl/adder.v" 2>&1 | tee "${RESULT_DIR}/verilator-lint.log"
echo "VERILATOR_LINT_PASS"
