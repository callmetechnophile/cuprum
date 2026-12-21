# HPC Resource Accounting and Execution Provenance (`H6`)

**Status:** Implemented (`H6`)  
**Contracts:** `core/rust/crates/hpc-contracts/src/lib.rs` (`ResourceView`, `MeasuredQuantity`, `TelemetrySample`, `PersistenceEntityEnvelope`)  
**Implementation:** `core/rust/crates/hpc-control-plane/src/accounting.rs`

## 1. Strict Five-Tier Resource Separation

Cuprum never conflates resource accounting dimensions (`ADR-011`):

| Tier | Rust Type | Source of Truth |
|---|---|---|
| `requested` | `ResourceVector` | Submitting user / workload contract |
| `scheduler_allocated` | `MeasuredResourceVector` | OpenPBS allocation (`qstat -fx`) |
| `observed_used` | `MeasuredResourceVector` | Rootless Podman / cgroup / node-agent telemetry |
| `reserved` | `MeasuredResourceVector` | Controller/node reservations |
| `available` | `MeasuredResourceVector` | Allocatable cluster/node capacity |

## 2. Unknown and Stale Preservation

- Missing counters MUST remain `MeasuredQuantity { value: None, quality: ResourceQuality::Unknown }` (or `TelemetryQuality::Unknown`). Zero coercion (`0`) is rejected.
- Samples older than `max_age_secs` (default `90s`) automatically degrade from `Measured` / `Estimated` to `ResourceQuality::Stale` / `TelemetryQuality::Stale`, preserving the last timestamped reading rather than presenting stale state as live.
- Prometheus exposition (`render_prometheus_metrics`) emits `cuprum_hpc_sample_unknown = 1` without emitting a synthetic zero metric line when `value` is `None`.

## 3. Durable Provenance Across Retries and Controller Restarts

`AccountingLedger` persists normalized tables in controller-local non-NFS SQLite (WAL + `PRAGMA foreign_keys = ON`):
- `hpc_workloads`: initial request vector, tool identity/version, pinned OCI image digest, and source revision.
- `hpc_scheduler_jobs`: PBS job IDs, raw PBS state, and normalized `HpcJobState`.
- `hpc_allocations`: OpenPBS confirmed vnodes and allocated resource vectors.
- `hpc_execution_attempts`: monotonic `attempt_number` records across retries.
- `hpc_artifacts`: validated relative artifact paths and `sha256:<64 hex>` hashes.
- `hpc_provenance_records`: full per-attempt provenance queryable via `cuprum hpc provenance --db <path> --workload <uuid> --json`.

## 4. Bounded SQLite Sample Ring vs. External Time-Series Sinks

- `hpc_resource_samples` enforces a bounded ring capacity (`DEFAULT_SAMPLE_RING_CAPACITY = 64` per `(scope_kind, scope_id, metric_name)`) inside an atomic transaction so controller SQLite never becomes an unbounded time-series table.
- Long-horizon streams are exported outside SQLite via:
  - Prometheus / OpenMetrics text (`cuprum hpc accounting --db <path> --prometheus --json`)
  - Append-only NDJSON sink (`append_ndjson_telemetry_sink`).
