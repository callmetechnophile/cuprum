#!/usr/bin/env bash
set -euo pipefail

SOURCE_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
RESULT_DIR="${1:-${SOURCE_DIR}/results}"
FORMAL_DIR="${RESULT_DIR}/formal"
mkdir -p "${FORMAL_DIR}"
FORMAL_DIR="$(cd "${FORMAL_DIR}" && pwd)"
command -v sby >/dev/null 2>&1 || { echo "ERROR: sby not found" >&2; exit 30; }
sby --version > "${FORMAL_DIR}/sby-version.txt"

cp "${SOURCE_DIR}/rtl/adder.v" "${FORMAL_DIR}/adder.v"
cp "${SOURCE_DIR}/formal/formal_top.sv" "${FORMAL_DIR}/formal_top.sv"
cp "${SOURCE_DIR}/formal/adder.sby" "${FORMAL_DIR}/adder.sby"

(
  cd "${FORMAL_DIR}"
  sby -f -d "${FORMAL_DIR}/sby" adder.sby
) 2>&1 | tee "${FORMAL_DIR}/formal.log"
grep -q 'DONE (PASS' "${FORMAL_DIR}/formal.log"
test -s "${FORMAL_DIR}/sby/PASS"
test -s "${FORMAL_DIR}/sby/engine_0/logfile_basecase.txt"
test -s "${FORMAL_DIR}/sby/engine_0/logfile_induction.txt"
echo "RTL_FORMAL_PASS"
