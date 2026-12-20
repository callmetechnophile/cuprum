#!/usr/bin/env bash
set -euo pipefail

RESULTS_DIR="${1:-/workspace/results}"
SRC_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
mkdir -p "$RESULTS_DIR"

command -v octave >/dev/null 2>&1 || { echo "Missing octave"; exit 1; }
command -v python3 >/dev/null 2>&1 || { echo "Missing python3"; exit 1; }

octave --version | head -n 3 > "$RESULTS_DIR/tool-versions.txt"
octave --no-gui --quiet "$SRC_DIR/dsp_filter_fft.m" "$RESULTS_DIR" > "$RESULTS_DIR/octave-dsp.log" 2>&1

python3 - "$RESULTS_DIR/dsp_summary.json" <<'PY'
import json, sys
from pathlib import Path
d = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
if abs(d["peak_hz"] - 1000.0) > 20.0:
    raise SystemExit(f"Unexpected peak_hz={d['peak_hz']}")
if d["stopband_attenuation_db"] < 20.0:
    raise SystemExit(f"Insufficient stopband attenuation={d['stopband_attenuation_db']}")
print(f"Verified DSP passband peak {d['peak_hz']} Hz, attenuation {d['stopband_attenuation_db']:.2f} dB")
PY

if octave --no-gui --quiet --eval "error('CU_NEGATIVE_CONTROL');" > "$RESULTS_DIR/negative-control.log" 2>&1; then
  echo "Negative control unexpectedly succeeded" >&2
  exit 1
fi

echo "RF_DSP_WORKLOAD_PASS"
