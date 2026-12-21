use cuprum_core::{
    create_project_for_actor, format_human_config, list_visible_devices, prune_stale_devices,
    sync_devices_to_graph, upsert_connected_device, CpuProbe, CuprumEngine, DeviceOrigin,
    DeviceProbeSource, DeviceRegistryError, GpuProbe, GraphContextBackend, GraphEntityKind,
    LinuxHostProbeSource, LocalSystemConfigReport, OsProbe, ProbeField, ProbeStatus, RamProbe,
    RuntimeProbe, SqliteGraphContextStore, StorageDeviceProbe, WorkspaceLayoutConfig,
    CURRENT_SCHEMA_VERSION, DEVICE_INVENTORY_SCHEMA_VERSION,
};
use std::fs;
use std::path::{Path, PathBuf};
use storage_manager::StorageUsage;

fn repo_registry_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../..")
        .join("registry/data/electronics-tools.json")
}

struct Arm64PartialMockProbe;

impl DeviceProbeSource for Arm64PartialMockProbe {
    fn probe_local_system(&self, _ws: &Path) -> LocalSystemConfigReport {
        let ts = "2026-12-22T00:00:00Z";
        LocalSystemConfigReport {
            schema_version: DEVICE_INVENTORY_SCHEMA_VERSION,
            collected_at: ts.into(),
            origin: "remote_authenticated".into(),
            hostname: "orin-nx-node".into(),
            os: OsProbe {
                distribution: "Debian GNU/Linux 13 (trixie)".into(),
                version_or_build: ProbeField::available("13".into(), "/etc/os-release", ts),
                kernel_release: ProbeField::available("6.8.0-arm64".into(), "uname", ts),
                architecture: "aarch64".into(),
                is_wsl2: false,
            },
            cpu: CpuProbe {
                model_name: ProbeField::available("ARM Cortex-A78AE".into(), "/proc/cpuinfo", ts),
                architecture: "aarch64".into(),
                physical_cores: ProbeField::missing(
                    ProbeStatus::NotExposed,
                    "/proc/cpuinfo",
                    ts,
                    "arm64 core_id omitted",
                ),
                logical_cores: ProbeField::available(8, "/proc/cpuinfo", ts),
                sockets: ProbeField::missing(
                    ProbeStatus::NotExposed,
                    "/proc/cpuinfo",
                    ts,
                    "socket topology omitted",
                ),
            },
            ram: RamProbe {
                physical_total_bytes: ProbeField::available(
                    16 * 1024 * 1024 * 1024,
                    "/proc/meminfo",
                    ts,
                ),
                currently_available_bytes: ProbeField::available(
                    10 * 1024 * 1024 * 1024,
                    "/proc/meminfo",
                    ts,
                ),
                technology: ProbeField::missing(
                    ProbeStatus::PermissionDenied,
                    "/sys/firmware/dmi",
                    ts,
                    "requires root",
                ),
                speed_mts: ProbeField::missing(
                    ProbeStatus::PermissionDenied,
                    "/sys/firmware/dmi",
                    ts,
                    "requires root",
                ),
            },
            storage: vec![StorageDeviceProbe {
                mount_point: "/".into(),
                device_name: "/dev/nvme0n1p1".into(),
                model: ProbeField::available("NVMe-256G".into(), "/sys/block", ts),
                media_type: ProbeField::available("ssd_or_nvme".into(), "/sys/block", ts),
                filesystem: "ext4".into(),
                physical_capacity_bytes: ProbeField::available(250_000_000_000, "statvfs", ts),
                available_bytes: ProbeField::available(140_000_000_000, "statvfs", ts),
            }],
            gpus: vec![GpuProbe {
                index: 0,
                vendor: "nvidia".into(),
                model_name: "Orin NX Integrated GPU".into(),
                vram_physical_total_mb: ProbeField::missing(
                    ProbeStatus::NotExposed,
                    "gpu_driver",
                    ts,
                    "unified memory architecture; no discrete VRAM",
                ),
                vram_currently_available_mb: ProbeField::missing(
                    ProbeStatus::Unavailable,
                    "gpu_driver",
                    ts,
                    "NVML unavailable",
                ),
                driver_version: ProbeField::missing(
                    ProbeStatus::Unavailable,
                    "gpu_driver",
                    ts,
                    "driver not loaded",
                ),
                cuda_version: ProbeField::missing(
                    ProbeStatus::Unavailable,
                    "cuda_driver",
                    ts,
                    "CUDA absent",
                ),
            }],
            runtime: RuntimeProbe {
                container_runtime: "podman".into(),
                available: true,
                version: ProbeField::available("5.4.0".into(), "podman --version", ts),
                capabilities: vec!["rootless_containers".into()],
            },
            network: Vec::new(),
        }
    }
}

#[test]
fn m4_device_inventory_quality_dedup_expiry_acl_and_graph_sync() {
    let tmp = std::env::temp_dir().join(format!("cuprum_m4_dev_{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&tmp).unwrap();
    let reg_path = repo_registry_path();
    let reg_db = tmp.join("cuprum.sqlite");
    let layout = WorkspaceLayoutConfig::from_root(&tmp);

    let mut engine = CuprumEngine::open(&reg_path, Some(&reg_db), StorageUsage::default())
        .expect("open engine with v17 migrations");
    engine.layout = layout.clone();
    assert_eq!(
        engine.migration_report.current_version,
        CURRENT_SCHEMA_VERSION
    );
    assert!(engine.migration_report.applied_versions.contains(&17));

    // 1. Live local probe populates OS/CPU/RAM/Storage without inventing 0 for unprivileged DMI
    let local = LinuxHostProbeSource.probe_local_system(&tmp);
    assert_eq!(local.ram.technology.status, ProbeStatus::PermissionDenied);
    assert_eq!(local.ram.technology.value, None);
    assert_eq!(local.ram.speed_mts.value, None);
    let human = format_human_config(&local);
    assert!(human.contains("Origin: local"));

    // 2. Fixture probe validates missing VRAM telemetry & aarch64 variant (never substitutes 0)
    let arm_inv = Arm64PartialMockProbe.probe_local_system(&tmp);
    assert_eq!(arm_inv.os.architecture, "aarch64");
    assert_eq!(
        arm_inv.gpus[0].vram_physical_total_mb.status,
        ProbeStatus::NotExposed
    );
    assert_eq!(arm_inv.gpus[0].vram_physical_total_mb.value, None);
    assert_eq!(arm_inv.cpu.physical_cores.status, ProbeStatus::NotExposed);

    let conn = &engine.state_conn;
    let proj_a =
        create_project_for_actor(conn, &layout, "alice", "robotics-a", "A", None, None).unwrap();
    let proj_b =
        create_project_for_actor(conn, &layout, "bob", "robotics-b", "B", None, None).unwrap();

    // 3. Upsert same device twice -> fingerprint deduplication keeps 1 row
    let d1 = upsert_connected_device(
        conn,
        "alice",
        Some(&proj_a.project_id),
        DeviceOrigin::RemoteAuthenticated,
        arm_inv.clone(),
        Some("2099-01-01T00:00:00Z"),
    )
    .unwrap();
    let d2 = upsert_connected_device(
        conn,
        "alice",
        Some(&proj_a.project_id),
        DeviceOrigin::RemoteAuthenticated,
        arm_inv.clone(),
        Some("2099-01-01T00:00:00Z"),
    )
    .unwrap();
    assert_eq!(d1.device_id, d2.device_id);

    // 4. Stale expired device is excluded from listing and pruned cleanly
    let mut stale_inv = arm_inv.clone();
    stale_inv.hostname = "stale-board".into();
    upsert_connected_device(
        conn,
        "alice",
        Some(&proj_a.project_id),
        DeviceOrigin::RemoteAuthenticated,
        stale_inv,
        Some("2000-01-01T00:00:00Z"),
    )
    .unwrap();
    let visible = list_visible_devices(conn, "alice", Some(&proj_a.project_id)).unwrap();
    assert_eq!(visible.len(), 1);
    let pruned = prune_stale_devices(conn, "alice").unwrap();
    assert_eq!(pruned, 1);

    // 5. Cross-project/cross-actor ACL isolation
    let err_acl = list_visible_devices(conn, "alice", Some(&proj_b.project_id)).unwrap_err();
    assert!(matches!(err_acl, DeviceRegistryError::AccessDenied(_)));

    // 6. Sync visible devices into M2 context graph
    let synced = sync_devices_to_graph(conn, "alice", &proj_a.project_id).unwrap();
    assert_eq!(synced, 1);
    let gstore = SqliteGraphContextStore::new(conn);
    let dev_nodes = gstore
        .query_nodes(
            "alice",
            Some(&proj_a.project_id),
            Some(GraphEntityKind::Device),
            Some("orin-nx-node"),
            false,
            10,
        )
        .unwrap();
    assert_eq!(dev_nodes.len(), 1);

    let _ = fs::remove_dir_all(&tmp);
}
