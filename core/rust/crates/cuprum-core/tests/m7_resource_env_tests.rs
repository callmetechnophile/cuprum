use cuprum_core::{
    cleanup_project_environment, create_project_for_actor, get_project_environment,
    list_resource_audit_events, open_project_environment, preflight_environment_resources,
    reconcile_orphaned_environments, record_environment_telemetry, request_allocation_resize,
    AllocationSpec, CuprumEngine, EnvironmentRuntimeKind, HostCapacitySnapshot,
    HpcJobSubmissionSpec, MeasuredQuantity, MeasuredResourceVector, OpenProjectEnvInput,
    ProjectResourceQuota, ResourceEnvError, ResourceQuality, SchedulerAdapter,
    SchedulerCapabilities, SchedulerJobId, SchedulerJobRecord, SqliteGraphContextStore,
    ToolResourceRequirements, WorkspaceLayoutConfig, CURRENT_SCHEMA_VERSION,
};
use hpc_contracts::{ContractError, HpcJobState, QueueSpec, SubmissionIdempotencyKey, VnodeSpec};
use jiff::Timestamp;
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;
use storage_manager::StorageUsage;
use uuid::Uuid;

struct MockOpenPbs {
    reject_submit: bool,
    allocate_immediately: bool,
    jobs: Mutex<HashMap<SchedulerJobId, (SchedulerJobRecord, Option<AllocationSpec>)>>,
}

impl MockOpenPbs {
    fn new(reject_submit: bool, allocate_immediately: bool) -> Self {
        Self {
            reject_submit,
            allocate_immediately,
            jobs: Mutex::new(HashMap::new()),
        }
    }
}

impl SchedulerAdapter for MockOpenPbs {
    fn discover_capabilities(&self) -> Result<SchedulerCapabilities, ContractError> {
        Ok(SchedulerCapabilities {
            scheduler_type: "openpbs".into(),
            version: "23.06.06".into(),
            supports_per_user_submission: true,
            supports_gpu_resources: false,
        })
    }

    fn list_partitions_or_queues(&self) -> Result<Vec<QueueSpec>, ContractError> {
        Ok(vec![])
    }

    fn list_nodes(&self) -> Result<Vec<VnodeSpec>, ContractError> {
        Ok(vec![])
    }

    fn submit_job(&self, spec: &HpcJobSubmissionSpec) -> Result<SchedulerJobRecord, ContractError> {
        if self.reject_submit {
            return Err(ContractError::Scheduler(
                "qsub rejected: queue policy limit exceeded".into(),
            ));
        }
        let pbs_id = "1001.cuprum-pbs".to_string();
        let job_id = SchedulerJobId(pbs_id.clone());
        let now = Timestamp::now();
        let rec = SchedulerJobRecord {
            pbs_job_id: Some(pbs_id.clone()),
            raw_pbs_state: Some(if self.allocate_immediately { "R" } else { "Q" }.into()),
            normalized_state: if self.allocate_immediately {
                HpcJobState::Running
            } else {
                HpcJobState::Pending
            },
        };
        let alloc = if self.allocate_immediately {
            Some(AllocationSpec {
                allocation_id: Uuid::new_v4(),
                pbs_job_id: pbs_id,
                assigned_vnodes: vec!["node-cpu-01".into()],
                allocated_resources: MeasuredResourceVector {
                    cpu_cores: MeasuredQuantity {
                        value: Some(spec.requested_resources.cpu_cores),
                        quality: ResourceQuality::SchedulerConfirmed,
                        unit: "cores".into(),
                        measured_at: Some(now),
                        source: Some("openpbs".into()),
                    },
                    memory_bytes: MeasuredQuantity {
                        value: Some(spec.requested_resources.memory_bytes),
                        quality: ResourceQuality::SchedulerConfirmed,
                        unit: "bytes".into(),
                        measured_at: Some(now),
                        source: Some("openpbs".into()),
                    },
                    gpu_count: MeasuredQuantity {
                        value: Some(0),
                        quality: ResourceQuality::SchedulerConfirmed,
                        unit: "gpus".into(),
                        measured_at: Some(now),
                        source: Some("openpbs".into()),
                    },
                },
            })
        } else {
            None
        };
        self.jobs
            .lock()
            .unwrap()
            .insert(job_id, (rec.clone(), alloc));
        Ok(rec)
    }

    fn get_job(&self, job_id: &SchedulerJobId) -> Result<SchedulerJobRecord, ContractError> {
        self.jobs
            .lock()
            .unwrap()
            .get(job_id)
            .map(|(r, _)| r.clone())
            .ok_or_else(|| ContractError::Scheduler("job not found".into()))
    }

    fn list_jobs(
        &self,
        _submitting_user: Option<&str>,
    ) -> Result<Vec<SchedulerJobRecord>, ContractError> {
        Ok(self
            .jobs
            .lock()
            .unwrap()
            .values()
            .map(|(r, _)| r.clone())
            .collect())
    }

    fn cancel_job(
        &self,
        job_id: &SchedulerJobId,
        _requesting_user: &str,
    ) -> Result<SchedulerJobRecord, ContractError> {
        self.get_job(job_id)
    }

    fn get_allocation(
        &self,
        job_id: &SchedulerJobId,
    ) -> Result<Option<AllocationSpec>, ContractError> {
        Ok(self
            .jobs
            .lock()
            .unwrap()
            .get(job_id)
            .and_then(|(_, a)| a.clone()))
    }

    fn reconcile(
        &self,
        _known_keys: &[SubmissionIdempotencyKey],
    ) -> Result<Vec<SchedulerJobRecord>, ContractError> {
        Ok(vec![])
    }
}

fn repo_registry_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../..")
        .join("registry/data/electronics-tools.json")
}

#[test]
fn m7_resource_env_preflight_openpbs_resize_telemetry_cleanup_and_isolation() {
    let tmp = std::env::temp_dir().join(format!("cuprum_m7_env_{}", Uuid::new_v4()));
    fs::create_dir_all(&tmp).unwrap();
    let reg_path = repo_registry_path();
    let reg_db = tmp.join("cuprum.sqlite");
    let layout = WorkspaceLayoutConfig::from_root(&tmp);

    let mut engine = CuprumEngine::open(&reg_path, Some(&reg_db), StorageUsage::default())
        .expect("open engine with v20 migrations");
    engine.layout = layout.clone();
    assert_eq!(
        engine.migration_report.current_version,
        CURRENT_SCHEMA_VERSION
    );
    assert!(engine.migration_report.applied_versions.contains(&20));

    let conn = &engine.state_conn;
    let proj = create_project_for_actor(
        conn,
        &layout,
        "os_alice",
        "m7-sim-proj",
        "RTL Simulation",
        None,
        None,
    )
    .unwrap();

    let now_ts = Timestamp::now().to_string();
    let host = HostCapacitySnapshot::measured_cpu_host(
        16,
        2,
        16 * 1024 * 1024 * 1024,
        2 * 1024 * 1024 * 1024,
        100 * 1024 * 1024 * 1024,
        now_ts.clone(),
    );
    let quota = ProjectResourceQuota::default();

    let reqs = ToolResourceRequirements {
        tool_id: "verilator".into(),
        cpu_cores: 4,
        memory_bytes: 2 * 1024 * 1024 * 1024,
        gpu_count: 0,
        vram_bytes: 0,
        storage_bytes: 1024 * 1024 * 1024,
        runtime_kind: EnvironmentRuntimeKind::OpenPbsAllocation,
        mpi_ranks: 0,
        interconnect_required: false,
        image_digest: Some(format!("sha256:{}", "a".repeat(64))),
        rootful_requested: false,
        mounts: vec![],
    };

    // 1. Stale telemetry must fail preflight explicitly
    let mut stale_host = host.clone();
    stale_host.measured_at = Some("2000-01-01T00:00:00Z".into());
    assert!(matches!(
        preflight_environment_resources(&reqs, &stale_host, &quota, 0, None),
        Err(ResourceEnvError::StaleTelemetry { .. })
    ));

    // 2. Unqualified GPU / MPI / rootful request must fail closed
    let mut gpu_req = reqs.clone();
    gpu_req.gpu_count = 1;
    assert!(matches!(
        preflight_environment_resources(&gpu_req, &host, &quota, 0, None),
        Err(ResourceEnvError::CapabilityUnqualified(_))
    ));
    let mut rootful_req = reqs.clone();
    rootful_req.rootful_requested = true;
    assert!(matches!(
        preflight_environment_resources(&rootful_req, &host, &quota, 0, None),
        Err(ResourceEnvError::RootfulForbidden(_))
    ));

    // 3. Scheduler rejection propagates cleanly without false admission
    let rejecting_pbs = MockOpenPbs::new(true, false);
    let rej_res = open_project_environment(
        conn,
        Some(&rejecting_pbs),
        &OpenProjectEnvInput {
            caller_os_actor: "os_alice",
            cuprum_user_id: None,
            project_name_or_id: &proj.project_id,
            requirements: &reqs,
            host_capacity: &host,
            quota: &quota,
            queue_name: "workq",
            walltime_secs: 600,
            approval_id: None,
            idempotency_key: None,
            expires_at: None,
        },
    );
    assert!(
        matches!(rej_res, Err(ResourceEnvError::SchedulerRejected(_))),
        "expected SchedulerRejected, got {rej_res:?}"
    );

    // 4. Insufficient immediate host capacity on OpenPBS runtime recommends queuing, then creates queued env
    let mut busy_reqs = reqs.clone();
    busy_reqs.cpu_cores = 24;
    let pre = preflight_environment_resources(&busy_reqs, &host, &quota, 0, None).unwrap();
    assert!(pre.queue_required);
    assert_eq!(
        pre.resource_view.scheduler_allocated.cpu_cores.quality,
        ResourceQuality::Unknown
    );
    assert_eq!(
        pre.resource_view.observed_used.cpu_cores.quality,
        ResourceQuality::Unknown
    );

    // 5. Real allocation via authoritative OpenPBS adapter + rootless Podman policy
    let live_pbs = MockOpenPbs::new(false, true);
    let env = open_project_environment(
        conn,
        Some(&live_pbs),
        &OpenProjectEnvInput {
            caller_os_actor: "os_alice",
            cuprum_user_id: None,
            project_name_or_id: &proj.project_id,
            requirements: &reqs,
            host_capacity: &host,
            quota: &quota,
            queue_name: "workq",
            walltime_secs: 1800,
            approval_id: None,
            idempotency_key: None,
            expires_at: Some("2099-01-01T00:00:00Z"),
        },
    )
    .unwrap();
    assert_eq!(env.state, "active");
    assert_eq!(
        env.resource_view.scheduler_allocated.cpu_cores.value,
        Some(4)
    );
    assert_eq!(
        env.resource_view.scheduler_allocated.cpu_cores.quality,
        ResourceQuality::SchedulerConfirmed
    );
    assert!(env.podman_policy.as_ref().unwrap().rootless);
    assert!(!env.podman_policy.as_ref().unwrap().privileged);

    // 6. Live allocation resize MUST reject cleanly (no fabricated dynamic expansion)
    assert!(matches!(
        request_allocation_resize(conn, "os_alice", &env.env_id, 8, 4 * 1024 * 1024 * 1024),
        Err(ResourceEnvError::ResizeUnsupported { .. })
    ));

    // 7. Cross-user isolation blocks os_bob from inspecting or cleaning up os_alice's env
    assert!(matches!(
        get_project_environment(conn, "os_bob", &env.env_id),
        Err(ResourceEnvError::AccessDenied(_))
    ));
    assert!(matches!(
        cleanup_project_environment(conn, "os_bob", &env.env_id),
        Err(ResourceEnvError::AccessDenied(_))
    ));

    // 8. Record observed telemetry + verify M2 graph provenance & cleanup
    let obs = MeasuredResourceVector {
        cpu_cores: MeasuredQuantity {
            value: Some(3),
            quality: ResourceQuality::Measured,
            unit: "cores".into(),
            measured_at: Some(Timestamp::now()),
            source: Some("cgroup_v2".into()),
        },
        memory_bytes: MeasuredQuantity {
            value: Some(1024 * 1024 * 1024),
            quality: ResourceQuality::Measured,
            unit: "bytes".into(),
            measured_at: Some(Timestamp::now()),
            source: Some("cgroup_v2".into()),
        },
        gpu_count: MeasuredQuantity::unknown("gpus"),
    };
    let updated = record_environment_telemetry(
        conn,
        "os_alice",
        &env.env_id,
        &obs,
        &host.to_available_vector(),
        "cgroup_v2",
        300,
    )
    .unwrap();
    assert_eq!(updated.resource_view.observed_used.cpu_cores.value, Some(3));

    let cleaned = cleanup_project_environment(conn, "os_alice", &env.env_id).unwrap();
    assert_eq!(cleaned.state, "cleaned_up");

    // 9. Expired orphaned environment gets reconciled cleanly
    let mut local_reqs = reqs.clone();
    local_reqs.runtime_kind = EnvironmentRuntimeKind::LocalProcess;
    let orphan = open_project_environment(
        conn,
        None,
        &OpenProjectEnvInput {
            caller_os_actor: "os_alice",
            cuprum_user_id: None,
            project_name_or_id: &proj.project_id,
            requirements: &local_reqs,
            host_capacity: &host,
            quota: &quota,
            queue_name: "local",
            walltime_secs: 60,
            approval_id: None,
            idempotency_key: None,
            expires_at: Some("2000-01-01T00:00:00Z"),
        },
    )
    .unwrap();
    assert!(!orphan.env_id.is_empty());
    assert_eq!(
        reconcile_orphaned_environments(conn, "os_alice").unwrap(),
        1
    );

    // 10. Graph provenance & audit events present
    let gstore = SqliteGraphContextStore::new(conn);
    let gstatus = gstore.status("os_alice", Some(&proj.project_id)).unwrap();
    assert!(gstatus.active_nodes >= 2);
    let audits = list_resource_audit_events(conn, Some(&proj.project_id), 20).unwrap();
    assert!(audits
        .iter()
        .any(|e| e.event_kind == "resize_rejected_immutable"));
    assert!(audits
        .iter()
        .any(|e| e.event_kind == "environment_cleaned_up"));

    let _ = fs::remove_dir_all(&tmp);
}
