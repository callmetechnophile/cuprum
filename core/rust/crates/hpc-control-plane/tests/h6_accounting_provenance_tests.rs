use hpc_contracts::{
    HpcJobState, MeasuredQuantity, MeasuredResourceVector, ResourceQuality, ResourceVector,
    TelemetryQuality, TelemetrySample, TelemetrySource,
};
use hpc_control_plane::accounting::{
    append_ndjson_telemetry_sink, build_resource_view, render_prometheus_metrics, AccountingLedger,
    AccountingScope, ArtifactDigestRecord, RecordAttemptProvenanceInput, RegisterWorkloadInput,
    ResourceViewInputs, DEFAULT_TELEMETRY_MAX_AGE_SECS,
};
use jiff::Timestamp;
use std::fs;
use uuid::Uuid;

fn tmp_dir(label: &str) -> std::path::PathBuf {
    let p = std::env::temp_dir().join(format!("cuprum_h6_{label}_{}", Uuid::new_v4()));
    fs::create_dir_all(&p).unwrap();
    p
}

fn measured_vec(
    cpu: Option<u64>,
    mem: Option<u64>,
    gpu: Option<u64>,
    quality: ResourceQuality,
    ts: Timestamp,
    src: &str,
) -> MeasuredResourceVector {
    let mk = |v: Option<u64>, unit: &str| match v {
        Some(n) => MeasuredQuantity {
            value: Some(n),
            quality,
            unit: unit.to_string(),
            measured_at: Some(ts),
            source: Some(src.to_string()),
        },
        None => MeasuredQuantity::unknown(unit),
    };
    MeasuredResourceVector {
        cpu_cores: mk(cpu, "cores"),
        memory_bytes: mk(mem, "bytes"),
        gpu_count: mk(gpu, "gpus"),
    }
}

#[test]
fn h6_resource_view_separates_all_five_tiers_and_preserves_unknown_and_stale() {
    let now: Timestamp = "2026-12-21T12:05:00Z".parse().unwrap();
    let fresh_ts: Timestamp = "2026-12-21T12:04:40Z".parse().unwrap();
    let stale_ts: Timestamp = "2026-12-21T12:00:00Z".parse().unwrap();

    let requested = ResourceVector {
        cpu_cores: 4,
        memory_bytes: 8 * 1024 * 1024 * 1024,
        gpu_count: 1,
        scratch_bytes: Some(10 * 1024 * 1024 * 1024),
    };
    let scheduler_allocated = measured_vec(
        Some(8),
        Some(16 * 1024 * 1024 * 1024),
        Some(1),
        ResourceQuality::SchedulerConfirmed,
        fresh_ts,
        "openpbs",
    );
    // Observed CPU missing -> Unknown (None), Observed memory stale -> Stale!
    let mut observed_used = measured_vec(
        None,
        Some(3 * 1024 * 1024 * 1024),
        Some(0),
        ResourceQuality::Measured,
        stale_ts,
        "podman_cgroup",
    );
    observed_used.gpu_count.measured_at = Some(fresh_ts);

    let reserved = measured_vec(
        Some(2),
        Some(4 * 1024 * 1024 * 1024),
        Some(0),
        ResourceQuality::Estimated,
        fresh_ts,
        "node_agent",
    );
    let available = measured_vec(
        Some(22),
        Some(44 * 1024 * 1024 * 1024),
        Some(3),
        ResourceQuality::Measured,
        fresh_ts,
        "node_agent",
    );

    let view = build_resource_view(ResourceViewInputs {
        requested: &requested,
        scheduler_allocated: &scheduler_allocated,
        observed_used: &observed_used,
        reserved: &reserved,
        available: &available,
        now,
        max_age_secs: DEFAULT_TELEMETRY_MAX_AGE_SECS,
    })
    .expect("resource view should validate");

    // Distinct non-conflated numbers across all 5 views:
    assert_eq!(view.requested.cpu_cores, 4);
    assert_eq!(view.scheduler_allocated.cpu_cores.value, Some(8));
    assert_eq!(
        view.scheduler_allocated.cpu_cores.quality,
        ResourceQuality::SchedulerConfirmed
    );
    // Unknown must stay None, NEVER coerced to 0!
    assert_eq!(view.observed_used.cpu_cores.value, None);
    assert_eq!(
        view.observed_used.cpu_cores.quality,
        ResourceQuality::Unknown
    );
    // Stale measurement retains last numeric value but marks quality=Stale!
    assert_eq!(
        view.observed_used.memory_bytes.value,
        Some(3 * 1024 * 1024 * 1024)
    );
    assert_eq!(
        view.observed_used.memory_bytes.quality,
        ResourceQuality::Stale
    );
    assert_eq!(view.reserved.cpu_cores.value, Some(2));
    assert_eq!(view.available.cpu_cores.value, Some(22));
}

#[test]
fn h6_bounded_sqlite_sample_ring_caps_rows_and_streams_external_sinks() {
    let dir = tmp_dir("ring_cap");
    let db_path = dir.join("controller.db");
    let ndjson_path = dir.join("telemetry.ndjson");

    let ledger = AccountingLedger::open_with_capacity(&db_path, 16).unwrap();
    let cluster_id = Uuid::new_v4();
    let node_id = Uuid::new_v4();
    let now: Timestamp = "2026-12-21T12:10:00Z".parse().unwrap();

    let mut all_samples = Vec::new();
    for i in 0..100 {
        let ts = now;
        let sample = TelemetrySample {
            metric_name: "cpu_utilization_pct".to_string(),
            value: if i == 99 { None } else { Some(f64::from(i)) },
            unit: "percent".to_string(),
            source: TelemetrySource::Agent,
            quality: if i == 99 {
                TelemetryQuality::Unknown
            } else {
                TelemetryQuality::Measured
            },
            measured_at: ts,
        };
        ledger
            .record_bounded_sample(
                cluster_id,
                AccountingScope::Node,
                node_id,
                &sample,
                now,
                DEFAULT_TELEMETRY_MAX_AGE_SECS,
            )
            .unwrap();
        all_samples.push(sample);
    }

    // SQLite ring is strictly bounded to 16 rows despite 100 inserts:
    assert_eq!(ledger.count_samples().unwrap(), 16);
    let stored = ledger.list_samples(Some(node_id)).unwrap();
    assert_eq!(stored.len(), 16);
    let last = stored.last().unwrap();
    assert_eq!(last.sample.value, None);
    assert_eq!(last.sample.quality, TelemetryQuality::Unknown);

    // External Prometheus text does NOT coerce the final Unknown sample to 0:
    let prom = render_prometheus_metrics(&stored);
    assert!(prom.contains("cuprum_hpc_sample_unknown{"));
    assert!(prom.ends_with(" 1\n"));

    // External NDJSON sink preserves full 100-sample stream outside SQLite:
    let written = append_ndjson_telemetry_sink(
        &ndjson_path,
        cluster_id,
        AccountingScope::Node,
        node_id,
        &all_samples,
    )
    .unwrap();
    assert_eq!(written, 100);
    let raw_ndjson = fs::read_to_string(&ndjson_path).unwrap();
    let lines: Vec<&str> = raw_ndjson.lines().collect();
    assert_eq!(lines.len(), 100);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn h6_provenance_and_allocations_survive_retries_and_sqlite_restart() {
    let dir = tmp_dir("provenance_restart");
    let db_path = dir.join("controller.db");

    let cluster_id = Uuid::new_v4();
    let workload_id = Uuid::new_v4();
    let node_id = Uuid::new_v4();
    let t0: Timestamp = "2026-12-21T13:00:00Z".parse().unwrap();
    let t1: Timestamp = "2026-12-21T13:02:00Z".parse().unwrap();
    let t2: Timestamp = "2026-12-21T13:05:00Z".parse().unwrap();

    let digest_img = "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    let art1_sha = "sha256:1111111111111111111111111111111111111111111111111111111111111111";
    let art2_sha = "sha256:2222222222222222222222222222222222222222222222222222222222222222";

    {
        let ledger = AccountingLedger::open(&db_path).unwrap();
        let req = ResourceVector {
            cpu_cores: 4,
            memory_bytes: 8 * 1024 * 1024 * 1024,
            gpu_count: 0,
            scratch_bytes: None,
        };
        ledger
            .register_workload(&RegisterWorkloadInput {
                workload_id,
                cluster_id,
                submitting_user: "engineer01",
                idempotency_key: "sub-h6-retry-0001",
                tool_id: "verilator",
                tool_version: "5.028",
                image_digest: digest_img,
                source_revision: "git:abc123def456",
                requested: &req,
                created_at: t0,
            })
            .unwrap();

        let alloc1 = measured_vec(
            Some(4),
            Some(8 * 1024 * 1024 * 1024),
            Some(0),
            ResourceQuality::SchedulerConfirmed,
            t0,
            "openpbs",
        );
        // Attempt 1 failed on node compute-01
        ledger
            .record_attempt_provenance(&RecordAttemptProvenanceInput {
                workload_id,
                cluster_id,
                attempt_number: 1,
                submitting_user: "engineer01",
                pbs_job_id: Some("1001.pbs-head"),
                raw_pbs_state: Some("F"),
                normalized_state: HpcJobState::Failed,
                assigned_vnodes: &["compute-01".to_string()],
                allocated_resources: Some(&alloc1),
                node_id: Some(node_id),
                image_ref: "ghcr.io/cuprum/eda@sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
                image_digest: digest_img,
                tool_id: "verilator",
                tool_version: "5.028",
                source_revision: "git:abc123def456",
                artifacts: &[ArtifactDigestRecord {
                    id: Uuid::new_v4(),
                    relative_path: "logs/attempt1.log".to_string(),
                    sha256: art1_sha.to_string(),
                    size_bytes: 512,
                }],
                exit_code: Some(2),
                cleanup_executed: true,
                started_at: t0,
                completed_at: Some(t1),
            })
            .unwrap();

        // Attempt 2 succeeded on retry with PBS job 1002 across 2 vnodes
        let alloc2 = measured_vec(
            Some(8),
            Some(16 * 1024 * 1024 * 1024),
            Some(0),
            ResourceQuality::SchedulerConfirmed,
            t1,
            "openpbs",
        );
        ledger
            .record_attempt_provenance(&RecordAttemptProvenanceInput {
                workload_id,
                cluster_id,
                attempt_number: 2,
                submitting_user: "engineer01",
                pbs_job_id: Some("1002.pbs-head"),
                raw_pbs_state: Some("F"),
                normalized_state: HpcJobState::Completed,
                assigned_vnodes: &["compute-01".to_string(), "compute-02".to_string()],
                allocated_resources: Some(&alloc2),
                node_id: Some(node_id),
                image_ref: "ghcr.io/cuprum/eda@sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
                image_digest: digest_img,
                tool_id: "verilator",
                tool_version: "5.028",
                source_revision: "git:abc123def456",
                artifacts: &[ArtifactDigestRecord {
                    id: Uuid::new_v4(),
                    relative_path: "sim/wave.vcd".to_string(),
                    sha256: art2_sha.to_string(),
                    size_bytes: 4096,
                }],
                exit_code: Some(0),
                cleanup_executed: true,
                started_at: t1,
                completed_at: Some(t2),
            })
            .unwrap();
    }

    // Reopen SQLite from scratch (simulating controller restart)
    let reopened = AccountingLedger::open(&db_path).unwrap();
    let summary = reopened
        .get_workload_summary(workload_id)
        .unwrap()
        .expect("workload must survive controller DB restart");

    assert_eq!(summary.requested.cpu_cores, 4);
    assert_eq!(summary.latest_pbs_job_id.as_deref(), Some("1002.pbs-head"));
    assert_eq!(
        summary.latest_normalized_state,
        Some(HpcJobState::Completed)
    );
    assert_eq!(
        summary
            .latest_allocated
            .as_ref()
            .and_then(|v| v.cpu_cores.value),
        Some(8)
    );
    assert_eq!(summary.attempts.len(), 2);
    assert_eq!(
        summary.attempts[0].pbs_job_id.as_deref(),
        Some("1001.pbs-head")
    );
    assert_eq!(summary.attempts[0].exit_code, Some(2));
    assert_eq!(summary.attempts[0].artifacts[0].sha256, art1_sha);

    assert_eq!(
        summary.attempts[1].pbs_job_id.as_deref(),
        Some("1002.pbs-head")
    );
    assert_eq!(
        summary.attempts[1].assigned_vnodes,
        vec!["compute-01".to_string(), "compute-02".to_string()]
    );
    assert_eq!(summary.attempts[1].tool_version, "5.028");
    assert_eq!(summary.attempts[1].source_revision, "git:abc123def456");
    assert_eq!(summary.attempts[1].artifacts[0].sha256, art2_sha);

    let env = AccountingLedger::to_provenance_envelope(&summary.attempts[1]).unwrap();
    assert_eq!(env.schema_version, "hpc.v1");

    let _ = fs::remove_dir_all(&dir);
}
