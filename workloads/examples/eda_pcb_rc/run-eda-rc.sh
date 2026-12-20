#!/usr/bin/env bash
set -euo pipefail

RESULTS_DIR="${1:-/workspace/results}"
SRC_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
mkdir -p "$RESULTS_DIR"

command -v ngspice >/dev/null 2>&1 || { echo "Missing ngspice"; exit 1; }
ngspice --version | head -n 5 > "$RESULTS_DIR/tool-versions.txt"

cp "$SRC_DIR/rc_filter.cir" "$RESULTS_DIR/rc_filter.cir"
sed "s|/results|$RESULTS_DIR|g" "$SRC_DIR/rc_filter.cir" > "$RESULTS_DIR/rc_run.cir"

ngspice -b "$RESULTS_DIR/rc_run.cir" > "$RESULTS_DIR/ngspice-rc.log" 2>&1

grep -q "CU_RC_MEAS_DONE" "$RESULTS_DIR/ngspice-rc.log" || {
  echo "ngspice measurement marker missing" >&2
  exit 1
}

python3 - "$RESULTS_DIR/ngspice-rc.log" "$RESULTS_DIR/eda_summary.json" <<'PY'
import json, re, sys
from pathlib import Path
log_text = Path(sys.argv[1]).read_text(encoding="utf-8", errors="replace")
m = re.search(r"vm_1k\s*=\s*([0-9.eE+-]+)", log_text)
if not m:
    raise SystemExit("vm_1k cutoff measurement not found in ngspice log")
vm_1k = float(m.group(1))
if not (0.68 <= vm_1k <= 0.73):
    raise SystemExit(f"Expected -3dB magnitude ~0.707 at 1kHz, got {vm_1k}")
Path(sys.argv[2]).write_text(json.dumps({
    "domain": "eda_pcb",
    "tool": "ngspice",
    "cutoff_hz": 1000.0,
    "measured_vm_1k": vm_1k,
    "negative_control": "pending"
}, indent=2) + "\n", encoding="utf-8")
print(f"Verified RC cutoff gain at 1 kHz: {vm_1k:.6f}")
PY

if ngspice -b "$SRC_DIR/bad_netlist.cir" > "$RESULTS_DIR/negative-control.log" 2>&1; then
  echo "Negative control unexpectedly succeeded on malformed SPICE netlist" >&2
  exit 1
fi

python3 - "$RESULTS_DIR/eda_summary.json" <<'PY'
import json, sys
from pathlib import Path
p = Path(sys.argv[1])
d = json.loads(p.read_text(encoding="utf-8"))
d["negative_control"] = "rejected_malformed_netlist"
p.write_text(json.dumps(d, indent=2) + "\n", encoding="utf-8")
PY

echo "EDA_PCB_WORKLOAD_PASS"
