use hpc_contracts::{
    ClusterManifest, CpuArch, HostRole, HostSpec, IdentityProvider, IdentitySpec,
    NetworkPolicySpec, PackageSourcePolicy, QueueSpec, RuntimeSpec, SchedulerSpec, StorageDriver,
    StorageSpec, VnodeSpec, PROTOCOL_VERSION,
};
use hpc_control_plane::bootstrap::{
    apply_bootstrap_plan, generate_bootstrap_plan, rollback_bootstrap_cluster,
    run_bootstrap_preflight, uninstall_bootstrap_cluster, BootstrapApproval,
    BootstrapSmokeVerifier, ClusterQualificationStatus, DeploymentProfile, HostBootstrapSnapshot,
    ManifestSmokeVerifier, PlanActionKind, SmokeCheckOutcome,
};
use hpc_control_plane::ControlPlaneError;
use jiff::Timestamp;
use std::fs;
use std::path::Path;
use uuid::Uuid;

fn sample_multinode_manifest() -> (ClusterManifest, Vec<HostBootstrapSnapshot>) {
    let cluster_id = Uuid::new_v4();
    let ctrl_id = Uuid::new_v4();
    let login_id = Uuid::new_v4();
    let exec1_id = Uuid::new_v4();
    let exec2_id = Uuid::new_v4();

    let manifest = ClusterManifest {
        schema_version: PROTOCOL_VERSION.to_string(),
        cluster_id,
        cluster_name: "cuprum-h8-lab".to_string(),
        scheduler: SchedulerSpec {
            scheduler_type: "openpbs".to_string(),
            version: "23.06.06".to_string(),
            server_host: "pbs-ctrl".to_string(),
            authoritative: true,
        },
        hosts: vec![
            HostSpec {
                node_id: ctrl_id,
                hostname: "pbs-ctrl".to_string(),
                role: HostRole::Control,
                os_distro: "debian-13".to_string(),
                arch: CpuArch::Amd64,
                package_source_policy: PackageSourcePolicy::PinnedDistroOrVendor,
            },
            HostSpec {
                node_id: login_id,
                hostname: "login-01".to_string(),
                role: HostRole::Login,
                os_distro: "debian-13".to_string(),
                arch: CpuArch::Amd64,
                package_source_policy: PackageSourcePolicy::PinnedDistroOrVendor,
            },
            HostSpec {
                node_id: exec1_id,
                hostname: "exec-01".to_string(),
                role: HostRole::Execution,
                os_distro: "debian-13".to_string(),
                arch: CpuArch::Amd64,
                package_source_policy: PackageSourcePolicy::PinnedDistroOrVendor,
            },
            HostSpec {
                node_id: exec2_id,
                hostname: "exec-02".to_string(),
                role: HostRole::Execution,
                os_distro: "debian-13".to_string(),
                arch: CpuArch::Amd64,
                package_source_policy: PackageSourcePolicy::PinnedDistroOrVendor,
            },
        ],
        queues: vec![QueueSpec {
            name: "workq".to_string(),
            enabled: true,
            started: true,
            max_walltime_secs: 86_400,
        }],
        vnodes: vec![
            VnodeSpec {
                name: "exec-01".to_string(),
                node_id: exec1_id,
                cpus: 8,
                memory_mb: 16384,
                gpus: 0,
                gpu_labels: None,
            },
            VnodeSpec {
                name: "exec-02".to_string(),
                node_id: exec2_id,
                cpus: 8,
                memory_mb: 16384,
                gpus: 0,
                gpu_labels: None,
            },
        ],
        runtime: RuntimeSpec {
            engine: "rootless_podman".to_string(),
            min_podman_version: Some("4.9.0".to_string()),
            require_user_namespaces: true,
            allow_privileged: false,
            storage_driver: StorageDriver::Overlay,
        },
        storage: StorageSpec {
            controller_db_storage_type: "local_block".to_string(),
            shared_project_mount: "/shared/projects".to_string(),
            scratch_root: "/scratch/cuprum".to_string(),
        },
        network_policy: NetworkPolicySpec {
            default_container_network: "none".to_string(),
            agent_transport: "grpc_mtls".to_string(),
            allowed_agent_ports: vec![7443],
        },
        identity: IdentitySpec {
            submission_mode: "per_user".to_string(),
            identity_provider: IdentityProvider::SitePamNss,
            mtls_ca_fingerprint_sha256:
                "sha256:eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee"
                    .to_string(),
        },
    };

    let snapshots = ["pbs-ctrl", "login-01", "exec-01", "exec-02"]
        .iter()
        .map(|h| HostBootstrapSnapshot {
            hostname: (*h).to_string(),
            os_distro: "debian-13".to_string(),
            arch: CpuArch::Amd64,
            ssh_reachable: true,
            openpbs_package_available: true,
            rootless_podman_ready: true,
            user_namespaces_enabled: true,
            cgroups_v2_ready: true,
            controller_db_is_local: true,
            admin_owned_files: if *h == "pbs-ctrl" {
                vec!["etc/cuprum/admin-policy.conf".to_string()]
            } else {
                vec![]
            },
            requested_out_of_scope_features: vec![],
        })
        .collect();

    (manifest, snapshots)
}

#[test]
fn h8_profiles_and_multinode_install_upgrade_rollback_uninstall_preserve_admin_data() {
    let dir = std::env::temp_dir().join(format!("cuprum_h8_cluster_{}", Uuid::new_v4()));
    fs::create_dir_all(&dir).unwrap();

    // Seed administrator-owned policy and user project file before bootstrapping
    let admin_policy_path = dir.join("pbs-ctrl/etc/cuprum/admin-policy.conf");
    fs::create_dir_all(admin_policy_path.parent().unwrap()).unwrap();
    fs::write(&admin_policy_path, "site_max_walltime=72:00:00\n").unwrap();

    let project_file = dir.join("projects/rtl_demo.sv");
    fs::create_dir_all(project_file.parent().unwrap()).unwrap();
    fs::write(&project_file, "module top; endmodule\n").unwrap();

    let (manifest, snaps) = sample_multinode_manifest();
    let t0: Timestamp = "2026-12-21T16:30:00Z".parse().unwrap();

    assert_eq!(
        DeploymentProfile::parse("workstation").unwrap(),
        DeploymentProfile::Workstation
    );
    assert_eq!(
        DeploymentProfile::parse("hpc-controller").unwrap(),
        DeploymentProfile::HpcController
    );

    // 1. Plan v0.1.0 & check diff preserves admin policy
    let plan1 = generate_bootstrap_plan(&manifest, &snaps, &dir, "0.1.0").unwrap();
    assert!(plan1.preflight.passed);
    assert!(plan1
        .unified_diff
        .contains("PRESERVE_ADMIN_OWNED pbs-ctrl/etc/cuprum/admin-policy.conf"));
    assert!(plan1.actions.iter().any(|a| {
        a.relative_path == "pbs-ctrl/etc/cuprum/admin-policy.conf"
            && a.action == PlanActionKind::PreserveAdminOwned
    }));

    // 2. Reject unapproved or mismatched approval hash
    let bad_apr = BootstrapApproval {
        approved_by: "admin01".into(),
        approved_at: t0,
        plan_sha256: "sha256:0000".into(),
    };
    assert!(apply_bootstrap_plan(
        &manifest,
        &plan1,
        &bad_apr,
        &dir,
        &ManifestSmokeVerifier,
        t0,
    )
    .is_err());

    // 3. Approved apply qualifies cluster (OpenPBS + rootless Podman)
    let apr1 = BootstrapApproval {
        approved_by: "admin01".into(),
        approved_at: t0,
        plan_sha256: plan1.plan_sha256.clone(),
    };
    let state1 =
        apply_bootstrap_plan(&manifest, &plan1, &apr1, &dir, &ManifestSmokeVerifier, t0).unwrap();
    assert_eq!(state1.status, ClusterQualificationStatus::Qualified);
    assert!(state1.qualified);
    assert_eq!(state1.current_version, "0.1.0");
    assert_eq!(
        state1.smoke_outcome.as_ref().unwrap().assigned_vnodes,
        vec!["exec-01".to_string(), "exec-02".to_string()]
    );

    let ctrl_v1 = fs::read_to_string(dir.join("pbs-ctrl/etc/cuprum/controller.json")).unwrap();
    assert!(ctrl_v1.contains("\"version\": \"0.1.0\""));

    // 4. Upgrade to v0.2.0
    let t1: Timestamp = "2026-12-21T16:35:00Z".parse().unwrap();
    let plan2 = generate_bootstrap_plan(&manifest, &snaps, &dir, "0.2.0").unwrap();
    let apr2 = BootstrapApproval {
        approved_by: "admin01".into(),
        approved_at: t1,
        plan_sha256: plan2.plan_sha256.clone(),
    };
    let state2 =
        apply_bootstrap_plan(&manifest, &plan2, &apr2, &dir, &ManifestSmokeVerifier, t1).unwrap();
    assert_eq!(state2.current_version, "0.2.0");
    let ctrl_v2 = fs::read_to_string(dir.join("pbs-ctrl/etc/cuprum/controller.json")).unwrap();
    assert!(ctrl_v2.contains("\"version\": \"0.2.0\""));

    // 5. Rollback restores exact v0.1.0 files without deleting admin files or project data
    let t2: Timestamp = "2026-12-21T16:36:00Z".parse().unwrap();
    let rb = rollback_bootstrap_cluster(&dir, t2).unwrap();
    assert_eq!(rb.status, ClusterQualificationStatus::RolledBack);
    assert_eq!(rb.current_version, "0.1.0");
    assert_eq!(
        fs::read_to_string(dir.join("pbs-ctrl/etc/cuprum/controller.json")).unwrap(),
        ctrl_v1
    );
    assert_eq!(
        fs::read_to_string(&admin_policy_path).unwrap(),
        "site_max_walltime=72:00:00\n"
    );

    // 6. Data-preserving uninstall removes Cuprum-managed files, preserves admin policy & user projects
    let t3: Timestamp = "2026-12-21T16:37:00Z".parse().unwrap();
    let uninst = uninstall_bootstrap_cluster(&dir, t3).unwrap();
    assert_eq!(uninst.status, ClusterQualificationStatus::Uninstalled);
    assert!(!dir.join("pbs-ctrl/etc/cuprum/controller.json").exists());
    assert_eq!(
        fs::read_to_string(&admin_policy_path).unwrap(),
        "site_max_walltime=72:00:00\n"
    );
    assert_eq!(
        fs::read_to_string(&project_file).unwrap(),
        "module top; endmodule\n"
    );

    let _ = fs::remove_dir_all(&dir);
}

struct FailingSmokeVerifier;

impl BootstrapSmokeVerifier for FailingSmokeVerifier {
    fn verify_cluster_smoke(
        &self,
        _manifest: &ClusterManifest,
        _target_root: &Path,
    ) -> Result<SmokeCheckOutcome, ControlPlaneError> {
        Err(ControlPlaneError::Auth(
            "simulated OpenPBS smoke job failed".into(),
        ))
    }
}

#[test]
fn h8_rejects_out_of_scope_automation_rootless_missing_and_failed_smoke() {
    let (manifest, mut snaps) = sample_multinode_manifest();

    // 1. Out-of-scope PXE / BMC / switch automation strictly rejected
    snaps[0]
        .requested_out_of_scope_features
        .push("bare_metal_imaging".to_string());
    assert!(run_bootstrap_preflight(&manifest, &snaps).is_err());

    // 2. Execution node missing rootless Podman fails preflight (never falls back to rootful)
    snaps[0].requested_out_of_scope_features.clear();
    snaps[2].rootless_podman_ready = false;
    let pre = run_bootstrap_preflight(&manifest, &snaps).unwrap();
    assert!(!pre.passed);
    assert!(pre
        .diagnostics
        .iter()
        .any(|d| d.contains("rootless Podman")));

    // 3. Smoke failure leaves cluster Failed/unqualified cleanly
    snaps[2].rootless_podman_ready = true;
    let dir = std::env::temp_dir().join(format!("cuprum_h8_smoke_fail_{}", Uuid::new_v4()));
    fs::create_dir_all(&dir).unwrap();
    let plan = generate_bootstrap_plan(&manifest, &snaps, &dir, "0.1.0").unwrap();
    let apr = BootstrapApproval {
        approved_by: "admin01".into(),
        approved_at: "2026-12-21T16:40:00Z".parse().unwrap(),
        plan_sha256: plan.plan_sha256.clone(),
    };
    assert!(apply_bootstrap_plan(
        &manifest,
        &plan,
        &apr,
        &dir,
        &FailingSmokeVerifier,
        "2026-12-21T16:40:00Z".parse().unwrap(),
    )
    .is_err());
    let _ = fs::remove_dir_all(&dir);
}
