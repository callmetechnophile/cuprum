#!/usr/bin/env bash
set -euo pipefail

RESULTS_DIR="${1:-/workspace/results}"
SRC_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
mkdir -p "$RESULTS_DIR"

command -v /usr/bin/python3 >/dev/null 2>&1 && PY_BIN="/usr/bin/python3" || PY_BIN="$(command -v python3)"
"$PY_BIN" - <<'PY' > "$RESULTS_DIR/tool-versions.txt"
import numpy, torch, onnxruntime, sklearn
print(f"numpy={numpy.__version__}")
print(f"torch={torch.__version__}")
print(f"onnxruntime={onnxruntime.__version__}")
print(f"scikit-learn={sklearn.__version__}")
PY

"$PY_BIN" "$SRC_DIR/infer_benchmark.py" "$RESULTS_DIR" > "$RESULTS_DIR/aiml-infer.log" 2>&1
test -s "$RESULTS_DIR/aiml_metrics.json"

if "$PY_BIN" "$SRC_DIR/infer_benchmark.py" --bad-input "$RESULTS_DIR" > "$RESULTS_DIR/negative-control.log" 2>&1; then
  echo "Negative control unexpectedly succeeded on bad tensor shape" >&2
  exit 1
fi

echo "AIML_INFERENCE_WORKLOAD_PASS"
