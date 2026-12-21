# Specification: PR #18 (H6) — Resource Accounting and Execution Provenance

**Track ID:** `hpc-h6-resource-accounting-provenance_20261221`  
**Branch:** `hpc/h6-resource-accounting-provenance-v2` -> `main` (PR `#18`)  
**Dependencies:** `H5` (`a4270ae` merged on `main`, `crates/hpc-contracts`, `crates/hpc-control-plane`, `crates/result-manager`)

## 1. Goal

Implement strict typed resource accounting (`ResourceView`) and durable execution/artifact provenance persistence across retries and controller restarts (`ADR-011`, `docs/implementation/hpc/h6-resource-accounting-provenance-v2.md`).

## 2. Requirements & Invariants

1. **Zero Conflation of Resource Dimensions:**
   - Join requested workload resources (`ResourceVector`), scheduler-confirmed OpenPBS allocations (`MeasuredResourceVector`, quality=`scheduler_confirmed`), observed node/container usage (`observed_used`), reserved resources (`reserved`), and available capacity (`available`) strictly as distinct typed fields.
   - Preserve `ResourceQuality::Unknown` (`value: None`) and `ResourceQuality::Stale` (timestamp older than freshness threshold) explicitly; never coerce unknown usage/capacity to `0`.
2. **Bounded SQLite Resource Samples & External Metrics Sink (`ADR-011`):**
   - Persist transactional latest-sample summaries in SQLite capped via a hard retention ring (`MAX_RESOURCE_SAMPLES_PER_NODE`), AND emit append-only external Prometheus/OpenMetrics textfile + NDJSON metrics sink cleanly outside transactional SQLite so SQLite never grows as an unbounded time-series table.
3. **Complete Durable Execution Provenance Across Retries & Restarts:**
   - Persist `workloads`, `scheduler_jobs`, `allocations`, `execution_attempts` (with `attempt_number`, `idempotency_key`, `pbs_job_id`, `assigned_vnodes`), `artifacts`, and `provenance_records` (`image_digest`, `tool_id`, `tool_version`, `source_revision`, `artifact_sha256`, `exit_code`, timestamps).
   - Retries must append new attempt/provenance records rather than overwriting prior failed attempt history, and all provenance must survive controller SQLite close/reopen restarts cleanly.

## 3. Out of Scope (Later Milestones H7–H8)

- Read-only & mutation MCP server interface (`H7`)
- Cluster SSH installer & deployment profiles (`H8`)
