#!/usr/bin/env bash
set -euo pipefail

# Single-host OpenPBS 23.06.06 smoke verification for Cuprum H2.
# Invokes OpenPBS commands only when running inside a prepared OpenPBS single-host lab.

for cmd in qstat qsub qdel pbsnodes qmgr cuprum; do
  if ! command -v "$cmd" >/dev/null 2>&1; then
    echo "Missing required lab binary: $cmd" >&2
    exit 1
  fi
done

echo "[1/4] Checking OpenPBS version and capabilities via cuprum"
qstat --version
cuprum hpc scheduler capabilities --json

echo "[2/4] Inspecting queues and vnodes via cuprum"
cuprum hpc scheduler queues --json
cuprum hpc scheduler nodes --json

echo "[3/4] Running idempotent unprivileged job lifecycle smoke"
IDEMP_KEY="lab-smoke-$(date -u +%Y%m%d%H%M%S)"
JOB_OUT="$(qsub -N cuprum_h2_smoke -q workq -l select=1:ncpus=1:mem=256mb -l walltime=00:02:00 -v "CUPRUM_IDEMPOTENCY_KEY=${IDEMP_KEY}" -- /bin/sleep 5)"
echo "Submitted PBS job: ${JOB_OUT}"
qstat -f -F json "${JOB_OUT}" | jq -e ".Jobs[\"${JOB_OUT}\"].Variable_List.CUPRUM_IDEMPOTENCY_KEY == \"${IDEMP_KEY}\""

echo "[4/4] Cleaning up smoke job and verifying reconcile view"
qdel -- "${JOB_OUT}" || true
cuprum hpc scheduler jobs --json >/dev/null
echo "H2 single-host OpenPBS lab smoke passed cleanly."
