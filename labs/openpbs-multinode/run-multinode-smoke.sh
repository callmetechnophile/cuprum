#!/usr/bin/env bash
set -euo pipefail

# Multi-node OpenPBS 23.06.06 qualification smoke test for Cuprum H3.
# Verifies >=2 execution MOMs, cross-node PBS allocation, and cluster reconciliation.

for cmd in qstat qsub pbsnodes qmgr cuprum; do
  if ! command -v "$cmd" >/dev/null 2>&1; then
    echo "Missing required lab binary: $cmd" >&2
    exit 1
  fi
done

echo "[1/4] Checking multi-node cluster registration and accounting config"
cuprum hpc scheduler cluster-check --json

echo "[2/4] Submitting multi-node placement request (select=2:ncpus=1:mem=256mb)"
IDEMP_KEY="h3-multi-smoke-$(date -u +%Y%m%d%H%M%S)"
JOB_OUT="$(qsub -N cuprum_h3_multi -q workq -l select=2:ncpus=1:mem=256mb -l walltime=00:02:00 -v "CUPRUM_IDEMPOTENCY_KEY=${IDEMP_KEY}" -- /bin/hostname)"
echo "Submitted multi-node job: ${JOB_OUT}"

echo "[3/4] Running reconciliation report against OpenPBS server + MOMs"
cuprum hpc scheduler reconcile --key "${IDEMP_KEY}" --json

echo "[4/4] Cleaning up multi-node smoke job"
qdel -- "${JOB_OUT}" || true
