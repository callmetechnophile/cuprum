#!/usr/bin/env bash
set -euo pipefail

RESULTS_DIR="${1:-/workspace/results}"
SRC_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
mkdir -p "$RESULTS_DIR"

command -v /usr/bin/python3 >/dev/null 2>&1 && PY_BIN="/usr/bin/python3" || PY_BIN="$(command -v python3)"
"$PY_BIN" - <<'PY' > "$RESULTS_DIR/tool-versions.txt"
import cv2, numpy
print(f"opencv={cv2.__version__}")
print(f"numpy={numpy.__version__}")
PY

"$PY_BIN" "$SRC_DIR/vision_calibration.py" "$RESULTS_DIR" > "$RESULTS_DIR/cv-vision.log" 2>&1
test -s "$RESULTS_DIR/edges.png"
test -s "$RESULTS_DIR/vision_summary.json"

if "$PY_BIN" "$SRC_DIR/vision_calibration.py" --negative-control "$RESULTS_DIR" > "$RESULTS_DIR/negative-control.log" 2>&1; then
  echo "Negative control unexpectedly passed on blank image" >&2
  exit 1
fi

echo "ROBOTICS_CV_WORKLOAD_PASS"
