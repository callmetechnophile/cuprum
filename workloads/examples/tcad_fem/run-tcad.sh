#!/usr/bin/env bash
set -euo pipefail

RESULTS_DIR="${1:-/workspace/results}"
SRC_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
mkdir -p "$RESULTS_DIR"

command -v ElmerGrid >/dev/null 2>&1 || { echo "Missing ElmerGrid"; exit 1; }
command -v ElmerSolver >/dev/null 2>&1 || { echo "Missing ElmerSolver"; exit 1; }

ElmerSolver --version > "$RESULTS_DIR/tool-versions.txt" 2>&1 || true

WORK="$RESULTS_DIR/elmer_work"
mkdir -p "$WORK"
cp "$SRC_DIR/poisson.grd" "$SRC_DIR/poisson.sif" "$WORK/"

(
  cd "$WORK"
  ElmerGrid 1 2 poisson.grd > "$RESULTS_DIR/elmer-grid.log" 2>&1
  ElmerSolver poisson.sif > "$RESULTS_DIR/elmer-solver.log" 2>&1
)

grep -q "ELMER SOLVER FINISHED" "$RESULTS_DIR/elmer-solver.log" || {
  echo "ElmerSolver completion marker missing" >&2
  exit 1
}
test -s "$WORK/poisson/poisson_t0001.vtu" -o -s "$WORK/poisson.vtu" || {
  echo "Expected Elmer VTU output missing" >&2
  exit 1
}

if (cd "$WORK" && ElmerSolver nonexistent.sif > "$RESULTS_DIR/negative-control.log" 2>&1); then
  echo "Negative control unexpectedly succeeded on missing SIF" >&2
  exit 1
fi

VTU_PATH="$WORK/poisson/poisson_t0001.vtu"
test -s "$VTU_PATH" || VTU_PATH="$WORK/poisson.vtu"
VTU_BYTES=$(wc -c < "$VTU_PATH" | tr -d '[:space:]')
VTU_SHA=$(sed 's/<!--[^>]*-->//g' "$VTU_PATH" | sha256sum | awk '{print $1}')
cat > "$RESULTS_DIR/tcad_summary.json" <<JSON
{
  "domain": "tcad_fem",
  "tool": "elmer_fem",
  "vtu_bytes": $VTU_BYTES,
  "vtu_payload_sha256": "$VTU_SHA",
  "negative_control": "rejected_missing_sif"
}
JSON

echo "TCAD_FEM_WORKLOAD_PASS"
