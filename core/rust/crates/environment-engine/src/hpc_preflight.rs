//! H1: Read-only Linux host inventory & cluster readiness preflight.
//!
//! Strictly read-only: NEVER writes files, installs packages, mutates systemd
//! services, runs containers, or escalates privileges. Unknown and stale values
//! remain explicit (`ResourceQuality::Unknown` / `ResourceQuality::Stale` with
//! `value: None` when unknown) rather than being coerced to `0`.

use crate::architecture::{discover_architecture_report, CanonicalArch};
use crate::hardware::discover_hardware_inventory;
use crate::linux_platform::{
    default_tier1_tested_matrix, evaluate_linux_platform, parse_os_release, CapabilityState,
    InitSystemKind, KernelCapabilities, LibcInfo, LinuxDistroFamily, PlatformSupportTier,
    RawLinuxPlatformProbe,
};
use crate::{probe_filesystem_disk, run_output_with_timeout};
use hpc_contracts::{HostRole, MeasuredQuantity, ResourceQuality, PROTOCOL_VERSION};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::path::Path;
use uuid::Uuid;

/// Default staleness boundary (5 minutes) for preflight probe snapshots.
pub const DEFAULT_PREFLIGHT_MAX_AGE_SECS: i64 = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StorageClass {
    LocalBlock,
    NetworkFs,
    VirtualFs,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CgroupVersion {
    V2,
    V1,
    Hybrid,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreflightCheckStatus {
    Pass,
    Warn,
    Blocked,
    Fail,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverallPreflightStatus {
    Ready,
    Degraded,
    Blocked,
    Unsupported,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageProbeInput {
    pub path: String,
    pub storage_class: StorageClass,
    pub filesystem_type: Option<String>,
    pub total_bytes: Option<u64>,
    pub available_bytes: Option<u64>,
    pub readable: bool,
    pub writable_by_mode: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkInterfaceInventory {
    pub name: String,
    pub operstate: String,
    pub has_ipv4: bool,
    pub has_ipv6: bool,
}

/// Injectable read-only host probe snapshot for deterministic evaluation across distros & failures.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostPreflightProbeInput {
    pub captured_at: Timestamp,
    pub hostname: Option<String>,
    pub machine_id_sha256: Option<String>,
    pub boot_id: Option<Uuid>,
    pub os_release_raw: String,
    pub kernel_release: Option<String>,
    pub kernel_arch: String,
    pub userspace_arch: String,
    pub libc_kind: String,
    pub libc_version: Option<String>,
    pub init_system: String,
    pub available_package_bins: Vec<String>,
    pub is_wsl2: bool,
    pub logical_cpus: Option<u64>,
    pub physical_cores: Option<u64>,
    pub numa_nodes: Option<u64>,
    pub mem_total_bytes: Option<u64>,
    pub mem_available_bytes: Option<u64>,
    pub swap_total_bytes: Option<u64>,
    pub gpu_devices_detected: u32,
    pub storage_probes: Vec<StorageProbeInput>,
    pub hostname_resolvable: CapabilityState,
    pub interfaces: Vec<NetworkInterfaceInventory>,
    pub time_sync_service: String,
    pub time_synchronized: CapabilityState,
    pub time_sync_detail: Option<String>,
    pub cgroup_version: CgroupVersion,
    pub user_namespaces: CapabilityState,
    pub subuid_subgid: CapabilityState,
    pub lsm_mode: String,
    pub seccomp: CapabilityState,
    pub podman_installed: bool,
    pub podman_version: Option<String>,
    pub rootless_podman_capable: CapabilityState,
    pub podman_storage_driver: Option<String>,
    pub overlayfs: CapabilityState,
    pub fuse_overlayfs: CapabilityState,
    pub qsub_present: bool,
    pub qstat_present: bool,
    pub pbsnodes_present: bool,
    pub pbs_conf_present: bool,
    pub pbs_version: Option<String>,
    pub pbs_server: Option<String>,
    pub pbs_role_hints: Vec<String>,
    pub permission_errors: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostIdentitySection {
    pub hostname: Option<String>,
    pub machine_id_sha256: Option<String>,
    pub boot_id: Option<Uuid>,
    pub probe_permission_errors: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostPlatformSection {
    pub os_distro: String,
    pub os_version: Option<String>,
    pub distro_family: String,
    pub kernel_release: Option<String>,
    pub kernel_arch: String,
    pub userspace_arch: String,
    pub abi: String,
    pub libc_kind: String,
    pub libc_version: Option<String>,
    pub init_system: String,
    pub tier: PlatformSupportTier,
    pub is_wsl2: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComputeInventorySection {
    pub logical_cpus: MeasuredQuantity,
    pub physical_cores: MeasuredQuantity,
    pub numa_nodes: MeasuredQuantity,
    pub memory_total: MeasuredQuantity,
    pub memory_available: MeasuredQuantity,
    pub swap_total: MeasuredQuantity,
    pub gpu_devices_detected: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageInventoryEntry {
    pub path: String,
    pub storage_class: StorageClass,
    pub filesystem_type: Option<String>,
    pub total_bytes: MeasuredQuantity,
    pub available_bytes: MeasuredQuantity,
    pub readable: bool,
    pub writable_by_mode: Option<bool>,
    pub controller_db_eligible: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimeSyncStatus {
    pub service: String,
    pub synchronized: CapabilityState,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkInventorySection {
    pub hostname_resolvable: CapabilityState,
    pub interfaces: Vec<NetworkInterfaceInventory>,
    pub time_sync: TimeSyncStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecurityAndCgroupsSection {
    pub cgroup_version: CgroupVersion,
    pub user_namespaces: CapabilityState,
    pub subuid_subgid: CapabilityState,
    pub lsm_mode: String,
    pub seccomp: CapabilityState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PodmanPreflightSection {
    pub installed: bool,
    pub version: Option<String>,
    pub rootless_capable: CapabilityState,
    pub storage_driver: Option<String>,
    pub overlayfs: CapabilityState,
    pub fuse_overlayfs: CapabilityState,
    pub status: PreflightCheckStatus,
    pub diagnostics: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenPbsPreflightSection {
    pub qsub_present: bool,
    pub qstat_present: bool,
    pub pbsnodes_present: bool,
    pub pbs_conf_present: bool,
    pub pbs_version: Option<String>,
    pub pbs_server: Option<String>,
    pub role_hints: Vec<String>,
    pub status: PreflightCheckStatus,
    pub diagnostics: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreflightCheckItem {
    pub id: String,
    pub category: String,
    pub status: PreflightCheckStatus,
    pub quality: ResourceQuality,
    pub summary: String,
    pub remediation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreflightSummarySection {
    pub overall_status: OverallPreflightStatus,
    pub checks: Vec<PreflightCheckItem>,
}

/// Deterministic H1 inventory & preflight report matching `host-inventory.schema.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostInventoryReport {
    pub schema_version: String,
    pub read_only: bool,
    pub collected_at: Timestamp,
    pub target_role: HostRole,
    pub host_identity: HostIdentitySection,
    pub platform: HostPlatformSection,
    pub compute: ComputeInventorySection,
    pub storage: Vec<StorageInventoryEntry>,
    pub network: NetworkInventorySection,
    pub security_and_cgroups: SecurityAndCgroupsSection,
    pub podman: PodmanPreflightSection,
    pub openpbs: OpenPbsPreflightSection,
    pub preflight: PreflightSummarySection,
}

fn distro_family_id(f: LinuxDistroFamily) -> &'static str {
    match f {
        LinuxDistroFamily::DebianLike => "debian_like",
        LinuxDistroFamily::RhelFedora => "rhel_fedora",
        LinuxDistroFamily::ArchLike => "arch_like",
        LinuxDistroFamily::AlpineMusl => "alpine_musl",
        LinuxDistroFamily::Gentoo => "gentoo",
        LinuxDistroFamily::RaspberryPiOs => "raspberry_pi_os",
        LinuxDistroFamily::UnsupportedEmbedded => "unsupported_embedded",
        LinuxDistroFamily::OtherLinux => "other_linux",
    }
}

fn parse_init_system(raw: &str) -> InitSystemKind {
    match raw.trim().to_ascii_lowercase().as_str() {
        "systemd" => InitSystemKind::Systemd,
        "openrc" => InitSystemKind::OpenRc,
        "runit" => InitSystemKind::Runit,
        "s6" => InitSystemKind::S6,
        "sysvinit" => InitSystemKind::SysVInit,
        "container_pid1" => InitSystemKind::ContainerPid1,
        _ => InitSystemKind::Unknown,
    }
}

fn make_quantity(
    val: Option<u64>,
    unit: &str,
    captured_at: Timestamp,
    source: &str,
    stale: bool,
) -> MeasuredQuantity {
    match val {
        Some(v) => MeasuredQuantity {
            value: Some(v),
            quality: if stale {
                ResourceQuality::Stale
            } else {
                ResourceQuality::Measured
            },
            unit: unit.to_string(),
            measured_at: Some(captured_at),
            source: Some(source.to_string()),
        },
        None => MeasuredQuantity::unknown(unit),
    }
}

/// Classifies mount filesystem strings (`nfs`, `lustre`, `gpfs`, `ext4`, `xfs`, etc.).
#[must_use]
pub fn classify_filesystem_type(fstype: Option<&str>) -> StorageClass {
    let Some(raw) = fstype else {
        return StorageClass::Unknown;
    };
    let lower = raw.trim().to_ascii_lowercase();
    match lower.as_str() {
        "nfs" | "nfs4" | "lustre" | "gpfs" | "beegfs" | "cifs" | "smb3" | "ceph" | "glusterfs"
        | "9p" | "sshfs" => StorageClass::NetworkFs,
        "tmpfs" | "devtmpfs" | "proc" | "sysfs" | "cgroup2" | "overlay" | "fuse.overlayfs" => {
            StorageClass::VirtualFs
        }
        "ext4" | "ext3" | "xfs" | "btrfs" | "zfs" | "f2fs" => StorageClass::LocalBlock,
        _ => StorageClass::Unknown,
    }
}

/// Evaluates read-only preflight prerequisites from `HostPreflightProbeInput`.
#[must_use]
pub fn evaluate_host_preflight(
    input: &HostPreflightProbeInput,
    target_role: HostRole,
    now: Timestamp,
    max_age_secs: i64,
) -> HostInventoryReport {
    let age_secs = now.duration_since(input.captured_at).as_secs();
    let is_stale = age_secs > max_age_secs || age_secs < -60;
    let probe_quality = if is_stale {
        ResourceQuality::Stale
    } else {
        ResourceQuality::Measured
    };

    let storage_fs_type = input
        .storage_probes
        .first()
        .and_then(|sp| sp.filesystem_type.clone());
    let storage_fs_compatible = storage_fs_type
        .as_deref()
        .is_some_and(|t| !matches!(t, "9p" | "drvfs"));
    let cgroup_delegation_ok = input.cgroup_version == CgroupVersion::V2
        && input.rootless_podman_capable == CapabilityState::Available;

    let kernel = KernelCapabilities {
        kernel_name: "Linux".to_string(),
        kernel_release: input.kernel_release.clone(),
        user_namespaces_enabled: match input.user_namespaces {
            CapabilityState::Available => Some(true),
            CapabilityState::Unavailable | CapabilityState::Unsupported => Some(false),
            CapabilityState::Unknown => None,
        },
        uid_gid_mapping_ok: input.user_namespaces == CapabilityState::Available,
        subuid_configured: input.subuid_subgid == CapabilityState::Available,
        subgid_configured: input.subuid_subgid == CapabilityState::Available,
        cgroup_version: match input.cgroup_version {
            CgroupVersion::V2 => Some("v2".to_string()),
            CgroupVersion::V1 => Some("v1".to_string()),
            CgroupVersion::Hybrid => Some("hybrid".to_string()),
            CgroupVersion::Unknown => None,
        },
        cgroup_delegation_ok,
        seccomp_supported: match input.seccomp {
            CapabilityState::Available => Some(true),
            CapabilityState::Unavailable | CapabilityState::Unsupported => Some(false),
            CapabilityState::Unknown => None,
        },
        overlayfs_supported: match input.overlayfs {
            CapabilityState::Available => Some(true),
            CapabilityState::Unavailable | CapabilityState::Unsupported => Some(false),
            CapabilityState::Unknown => None,
        },
        fuse_overlayfs_available: input.fuse_overlayfs == CapabilityState::Available,
        dev_fuse_accessible: input.fuse_overlayfs == CapabilityState::Available,
        lsm_mode: Some(input.lsm_mode.clone()),
        podman_available: input.podman_installed,
        rootless_podman_ok: input.rootless_podman_capable == CapabilityState::Available,
        storage_fs_type,
        storage_fs_compatible,
        ..Default::default()
    };

    let platform_report = evaluate_linux_platform(&RawLinuxPlatformProbe {
        host_kind: if input.is_wsl2 {
            "wsl2_linux".into()
        } else {
            "native_linux".into()
        },
        is_wsl2: input.is_wsl2,
        wsl_distro_name: None,
        os_release_raw: input.os_release_raw.clone(),
        android_or_chromeos_marker: None,
        machine_arch: input.kernel_arch.clone(),
        package_arch: None,
        cpu_capabilities: Vec::new(),
        available_package_bins: input.available_package_bins.clone(),
        libc: LibcInfo {
            kind: input.libc_kind.clone(),
            version: input.libc_version.clone(),
            detection_method: "h1_probe".to_string(),
        },
        init_system: parse_init_system(&input.init_system),
        kernel,
        tier1_tested_matrix: default_tier1_tested_matrix(),
    });

    let os_parsed = parse_os_release(&input.os_release_raw);
    let kernel_arch = CanonicalArch::parse(&input.kernel_arch);
    let userspace_arch = CanonicalArch::parse(&input.userspace_arch);

    let os_distro = if os_parsed.id.is_empty() {
        "unknown".to_string()
    } else {
        os_parsed.id
    };

    let abi = match input.libc_kind.as_str() {
        "musl" => "musl".to_string(),
        "glibc" => "gnu".to_string(),
        _ => "unknown".to_string(),
    };

    let mut checks: Vec<PreflightCheckItem> = Vec::new();
    let mut blocked = false;
    let mut degraded = is_stale;
    let mut unsupported = false;

    if is_stale {
        checks.push(PreflightCheckItem {
            id: "probe_freshness".to_string(),
            category: "freshness".to_string(),
            status: PreflightCheckStatus::Warn,
            quality: ResourceQuality::Stale,
            summary: format!(
                "Host probe data is stale (age {}s exceeds {}s threshold)",
                age_secs, max_age_secs
            ),
            remediation: Some(
                "Re-run read-only host preflight to collect fresh measurements.".into(),
            ),
        });
    }

    if !input.permission_errors.is_empty() {
        blocked = true;
        checks.push(PreflightCheckItem {
            id: "probe_permissions".to_string(),
            category: "permissions".to_string(),
            status: PreflightCheckStatus::Blocked,
            quality: ResourceQuality::Unknown,
            summary: format!(
                "Read-only probe hit permission errors: {}",
                input.permission_errors.join("; ")
            ),
            remediation: Some(
                "Grant read permissions to required host status/cgroup/storage paths without using rootful fallback.".into(),
            ),
        });
    }

    // Architecture and platform support gate
    let arch_supported = matches!(userspace_arch, CanonicalArch::Amd64 | CanonicalArch::Arm64)
        && matches!(kernel_arch, CanonicalArch::Amd64 | CanonicalArch::Arm64);
    let core_h1_caps_ok = arch_supported
        && platform_report.family != LinuxDistroFamily::UnsupportedEmbedded
        && input.user_namespaces == CapabilityState::Available
        && input.subuid_subgid == CapabilityState::Available
        && input.cgroup_version == CgroupVersion::V2
        && input.podman_installed
        && input.rootless_podman_capable == CapabilityState::Available
        && storage_fs_compatible
        && input.permission_errors.is_empty();
    let ver_str = os_parsed.version_id.as_deref().unwrap_or("");
    let in_tier1_matrix = default_tier1_tested_matrix().iter().any(|(did, dv, da)| {
        did == &os_distro
            && (dv == "*" || ver_str == dv || ver_str.starts_with(&format!("{dv}.")))
            && da == userspace_arch.canonical_id()
    });
    let h1_tier = if !core_h1_caps_ok {
        PlatformSupportTier::Tier3UnsupportedOrBlocked
    } else if in_tier1_matrix {
        PlatformSupportTier::Tier1Tested
    } else {
        PlatformSupportTier::Tier2CapabilityCompatible
    };

    if !arch_supported {
        unsupported = true;
        checks.push(PreflightCheckItem {
            id: "host_architecture".to_string(),
            category: "platform".to_string(),
            status: PreflightCheckStatus::Fail,
            quality: probe_quality,
            summary: format!(
                "Unsupported architecture kernel={} userspace={}",
                kernel_arch.canonical_id(),
                userspace_arch.canonical_id()
            ),
            remediation: Some(
                "HPC control plane supports x86_64 (amd64) and ARM64 (arm64).".into(),
            ),
        });
    } else if platform_report.family == LinuxDistroFamily::UnsupportedEmbedded {
        unsupported = true;
        checks.push(PreflightCheckItem {
            id: "os_platform".to_string(),
            category: "platform".to_string(),
            status: PreflightCheckStatus::Fail,
            quality: probe_quality,
            summary: format!("Unsupported embedded Linux distribution `{os_distro}`"),
            remediation: Some("Run on a validated Linux distribution.".into()),
        });
    } else {
        let plat_status = if h1_tier == PlatformSupportTier::Tier3UnsupportedOrBlocked {
            degraded = true;
            PreflightCheckStatus::Warn
        } else {
            PreflightCheckStatus::Pass
        };
        let tier_str = match h1_tier {
            PlatformSupportTier::Tier1Tested => "tier1_tested",
            PlatformSupportTier::Tier2CapabilityCompatible => "tier2_capability_compatible",
            PlatformSupportTier::Tier3UnsupportedOrBlocked => "tier3_unsupported_or_blocked",
        };
        checks.push(PreflightCheckItem {
            id: "os_platform".to_string(),
            category: "platform".to_string(),
            status: plat_status,
            quality: probe_quality,
            summary: format!(
                "{os_distro} {} ({}, {} {}) evaluated as {tier_str}",
                os_parsed.version_id.as_deref().unwrap_or("unknown"),
                userspace_arch.canonical_id(),
                input.libc_kind,
                input.libc_version.as_deref().unwrap_or("unknown")
            ),
            remediation: if plat_status == PreflightCheckStatus::Warn {
                platform_report.remediation_hints.first().cloned()
            } else {
                None
            },
        });
    }

    // Memory / CPU unknown gate (never coerce unknown to 0)
    if input.logical_cpus.is_none() || input.mem_total_bytes.is_none() {
        blocked = true;
        checks.push(PreflightCheckItem {
            id: "compute_memory".to_string(),
            category: "compute".to_string(),
            status: PreflightCheckStatus::Blocked,
            quality: ResourceQuality::Unknown,
            summary: "CPU or memory capacity unreadable; values preserved as unknown".to_string(),
            remediation: Some("Verify read access to /proc/cpuinfo and /proc/meminfo.".into()),
        });
    } else {
        checks.push(PreflightCheckItem {
            id: "compute_memory".to_string(),
            category: "compute".to_string(),
            status: PreflightCheckStatus::Pass,
            quality: probe_quality,
            summary: format!(
                "{} logical CPUs, {} MiB total RAM detected",
                input.logical_cpus.unwrap_or(0),
                input.mem_total_bytes.unwrap_or(0) / (1024 * 1024)
            ),
            remediation: None,
        });
    }

    // Storage + ADR-011 non-NFS controller SQLite gate
    let storage: Vec<StorageInventoryEntry> = input
        .storage_probes
        .iter()
        .map(|sp| {
            let class = if sp.storage_class == StorageClass::Unknown {
                classify_filesystem_type(sp.filesystem_type.as_deref())
            } else {
                sp.storage_class
            };
            let db_ok = class == StorageClass::LocalBlock
                && sp.readable
                && sp.writable_by_mode.unwrap_or(false);
            StorageInventoryEntry {
                path: sp.path.clone(),
                storage_class: class,
                filesystem_type: sp.filesystem_type.clone(),
                total_bytes: make_quantity(
                    sp.total_bytes,
                    "bytes",
                    input.captured_at,
                    "statvfs",
                    is_stale,
                ),
                available_bytes: make_quantity(
                    sp.available_bytes,
                    "bytes",
                    input.captured_at,
                    "statvfs",
                    is_stale,
                ),
                readable: sp.readable,
                writable_by_mode: sp.writable_by_mode,
                controller_db_eligible: db_ok,
            }
        })
        .collect();

    if storage.is_empty() || storage.iter().any(|s| !s.readable) {
        blocked = true;
        checks.push(PreflightCheckItem {
            id: "storage".to_string(),
            category: "storage".to_string(),
            status: PreflightCheckStatus::Blocked,
            quality: ResourceQuality::Unknown,
            summary: "Target storage paths missing or unreadable".to_string(),
            remediation: Some(
                "Verify read access and capacity for Cuprum state/scratch paths.".into(),
            ),
        });
    } else if target_role == HostRole::Control && storage.iter().any(|s| !s.controller_db_eligible)
    {
        blocked = true;
        let bad_paths: Vec<String> = storage
            .iter()
            .filter(|s| !s.controller_db_eligible)
            .map(|s| {
                format!(
                    "{} ({})",
                    s.path,
                    s.filesystem_type.as_deref().unwrap_or("unknown")
                )
            })
            .collect();
        checks.push(PreflightCheckItem {
            id: "controller_db_storage".to_string(),
            category: "storage".to_string(),
            status: PreflightCheckStatus::Blocked,
            quality: probe_quality,
            summary: format!(
                "Controller database path is not local block storage (ADR-011): {}",
                bad_paths.join(", ")
            ),
            remediation: Some(
                "Place controller SQLite database on dedicated local block storage (NVMe/ext4/xfs), never NFS/Lustre/GPFS.".into(),
            ),
        });
    } else {
        checks.push(PreflightCheckItem {
            id: "storage".to_string(),
            category: "storage".to_string(),
            status: PreflightCheckStatus::Pass,
            quality: probe_quality,
            summary: format!("{} storage path(s) verified read-only", storage.len()),
            remediation: None,
        });
    }

    // Network & Time sync
    if input.hostname_resolvable != CapabilityState::Available
        || input.time_synchronized != CapabilityState::Available
    {
        degraded = true;
        checks.push(PreflightCheckItem {
            id: "network_timesync".to_string(),
            category: "network".to_string(),
            status: PreflightCheckStatus::Warn,
            quality: if input.time_synchronized == CapabilityState::Unknown {
                ResourceQuality::Unknown
            } else {
                probe_quality
            },
            summary: format!(
                "Network/time check incomplete (hostname_resolvable={:?}, time_sync={:?})",
                input.hostname_resolvable, input.time_synchronized
            ),
            remediation: Some(
                "Ensure cluster hostname resolution and chronyd/systemd-timesyncd synchronization before cluster activation.".into(),
            ),
        });
    } else {
        checks.push(PreflightCheckItem {
            id: "network_timesync".to_string(),
            category: "network".to_string(),
            status: PreflightCheckStatus::Pass,
            quality: probe_quality,
            summary: format!(
                "Hostname resolvable and time synchronized via {}",
                input.time_sync_service
            ),
            remediation: None,
        });
    }

    // Rootless Podman & cgroups gate (fail-closed, zero rootful/Docker fallback)
    let mut podman_diag = Vec::new();
    let podman_status = if !input.podman_installed {
        podman_diag.push("podman executable not found in PATH".to_string());
        if target_role == HostRole::Execution {
            blocked = true;
            PreflightCheckStatus::Blocked
        } else {
            degraded = true;
            PreflightCheckStatus::Warn
        }
    } else if input.user_namespaces != CapabilityState::Available {
        podman_diag.push("unprivileged user namespaces unavailable".to_string());
        blocked = true;
        PreflightCheckStatus::Blocked
    } else if input.rootless_podman_capable != CapabilityState::Available {
        podman_diag.push("rootless podman capability unverified or unavailable".to_string());
        if target_role == HostRole::Execution {
            blocked = true;
            PreflightCheckStatus::Blocked
        } else {
            degraded = true;
            PreflightCheckStatus::Warn
        }
    } else if input.cgroup_version == CgroupVersion::V1 {
        podman_diag.push("cgroups v1 detected; rootless Podman requires cgroups v2".to_string());
        blocked = true;
        PreflightCheckStatus::Blocked
    } else {
        if input.lsm_mode.starts_with("selinux:enforcing") {
            podman_diag.push(
                "SELinux enforcing detected; bind mounts require explicit `:Z` / `:z` policy"
                    .to_string(),
            );
        }
        PreflightCheckStatus::Pass
    };

    checks.push(PreflightCheckItem {
        id: "rootless_podman".to_string(),
        category: "runtime".to_string(),
        status: podman_status,
        quality: if input.rootless_podman_capable == CapabilityState::Unknown {
            ResourceQuality::Unknown
        } else {
            probe_quality
        },
        summary: if podman_status == PreflightCheckStatus::Pass {
            format!(
                "Rootless Podman {} ready (cgroup {:?}, driver {})",
                input.podman_version.as_deref().unwrap_or("unknown"),
                input.cgroup_version,
                input.podman_storage_driver.as_deref().unwrap_or("unknown")
            )
        } else {
            podman_diag.join("; ")
        },
        remediation: if podman_status == PreflightCheckStatus::Pass {
            podman_diag.first().cloned()
        } else {
            Some("Install and configure rootless Podman with user namespaces, subuid/subgid, and cgroups v2; rootful Docker/Podman fallbacks are prohibited.".into())
        },
    });

    // OpenPBS prerequisite gate (non-glibc or missing qsub/qstat blocks PBS readiness)
    let mut pbs_diag = Vec::new();
    let pbs_status = if input.libc_kind == "musl" {
        pbs_diag.push(
            "musl libc host cannot serve as a supported OpenPBS controller/execution node without glibc/vendor validation".to_string(),
        );
        unsupported = true;
        PreflightCheckStatus::Fail
    } else if !input.qsub_present || !input.qstat_present || !input.pbs_conf_present {
        if !input.qsub_present {
            pbs_diag.push("missing `qsub` command".to_string());
        }
        if !input.qstat_present {
            pbs_diag.push("missing `qstat` command".to_string());
        }
        if !input.pbs_conf_present {
            pbs_diag.push("missing `/etc/pbs.conf`".to_string());
        }
        blocked = true;
        PreflightCheckStatus::Blocked
    } else {
        PreflightCheckStatus::Pass
    };

    checks.push(PreflightCheckItem {
        id: "openpbs_prerequisites".to_string(),
        category: "scheduler".to_string(),
        status: pbs_status,
        quality: probe_quality,
        summary: if pbs_status == PreflightCheckStatus::Pass {
            format!(
                "OpenPBS {} prerequisites detected (server={})",
                input.pbs_version.as_deref().unwrap_or("unknown"),
                input.pbs_server.as_deref().unwrap_or("unknown")
            )
        } else {
            pbs_diag.join("; ")
        },
        remediation: if pbs_status == PreflightCheckStatus::Pass {
            None
        } else {
            Some(
                "Prepare OpenPBS client/server packages and `/etc/pbs.conf` on supported glibc hosts before cluster creation.".into(),
            )
        },
    });

    let overall_status = if unsupported {
        OverallPreflightStatus::Unsupported
    } else if blocked {
        OverallPreflightStatus::Blocked
    } else if degraded {
        OverallPreflightStatus::Degraded
    } else {
        OverallPreflightStatus::Ready
    };

    HostInventoryReport {
        schema_version: PROTOCOL_VERSION.to_string(),
        read_only: true,
        collected_at: input.captured_at,
        target_role,
        host_identity: HostIdentitySection {
            hostname: input.hostname.clone(),
            machine_id_sha256: input.machine_id_sha256.clone(),
            boot_id: input.boot_id,
            probe_permission_errors: input.permission_errors.clone(),
        },
        platform: HostPlatformSection {
            os_distro,
            os_version: os_parsed.version_id,
            distro_family: distro_family_id(platform_report.family).to_string(),
            kernel_release: input.kernel_release.clone(),
            kernel_arch: kernel_arch.canonical_id().to_string(),
            userspace_arch: userspace_arch.canonical_id().to_string(),
            abi,
            libc_kind: input.libc_kind.clone(),
            libc_version: input.libc_version.clone(),
            init_system: input.init_system.clone(),
            tier: h1_tier,
            is_wsl2: input.is_wsl2,
        },
        compute: ComputeInventorySection {
            logical_cpus: make_quantity(
                input.logical_cpus,
                "cores",
                input.captured_at,
                "os",
                is_stale,
            ),
            physical_cores: make_quantity(
                input.physical_cores,
                "cores",
                input.captured_at,
                "os",
                is_stale,
            ),
            numa_nodes: make_quantity(
                input.numa_nodes,
                "nodes",
                input.captured_at,
                "sysfs",
                is_stale,
            ),
            memory_total: make_quantity(
                input.mem_total_bytes,
                "bytes",
                input.captured_at,
                "/proc/meminfo",
                is_stale,
            ),
            memory_available: make_quantity(
                input.mem_available_bytes,
                "bytes",
                input.captured_at,
                "/proc/meminfo",
                is_stale,
            ),
            swap_total: make_quantity(
                input.swap_total_bytes,
                "bytes",
                input.captured_at,
                "/proc/meminfo",
                is_stale,
            ),
            gpu_devices_detected: input.gpu_devices_detected,
        },
        storage,
        network: NetworkInventorySection {
            hostname_resolvable: input.hostname_resolvable,
            interfaces: input.interfaces.clone(),
            time_sync: TimeSyncStatus {
                service: input.time_sync_service.clone(),
                synchronized: input.time_synchronized,
                detail: input.time_sync_detail.clone(),
            },
        },
        security_and_cgroups: SecurityAndCgroupsSection {
            cgroup_version: input.cgroup_version,
            user_namespaces: input.user_namespaces,
            subuid_subgid: input.subuid_subgid,
            lsm_mode: input.lsm_mode.clone(),
            seccomp: input.seccomp,
        },
        podman: PodmanPreflightSection {
            installed: input.podman_installed,
            version: input.podman_version.clone(),
            rootless_capable: input.rootless_podman_capable,
            storage_driver: input.podman_storage_driver.clone(),
            overlayfs: input.overlayfs,
            fuse_overlayfs: input.fuse_overlayfs,
            status: podman_status,
            diagnostics: podman_diag,
        },
        openpbs: OpenPbsPreflightSection {
            qsub_present: input.qsub_present,
            qstat_present: input.qstat_present,
            pbsnodes_present: input.pbsnodes_present,
            pbs_conf_present: input.pbs_conf_present,
            pbs_version: input.pbs_version.clone(),
            pbs_server: input.pbs_server.clone(),
            role_hints: input.pbs_role_hints.clone(),
            status: pbs_status,
            diagnostics: pbs_diag,
        },
        preflight: PreflightSummarySection {
            overall_status,
            checks,
        },
    }
}

fn read_trimmed_ro(path: &Path, permission_errors: &mut Vec<String>) -> Option<String> {
    match std::fs::read_to_string(path) {
        Ok(s) => Some(s.trim().to_string()),
        Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => {
            permission_errors.push(format!("permission denied reading {}", path.display()));
            None
        }
        Err(_) => None,
    }
}

fn parse_meminfo_bytes(raw: &str, key: &str) -> Option<u64> {
    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix(key) {
            let kb_str = rest.split_whitespace().next()?;
            let kb = kb_str.parse::<u64>().ok()?;
            return Some(kb.saturating_mul(1024));
        }
    }
    None
}

fn parse_physical_core_count(cpuinfo: &str) -> Option<u64> {
    let mut pairs = BTreeSet::new();
    let mut phys_id = String::new();
    let mut core_id = String::new();
    for line in cpuinfo.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            if !phys_id.is_empty() && !core_id.is_empty() {
                pairs.insert((phys_id.clone(), core_id.clone()));
            }
            phys_id.clear();
            core_id.clear();
            continue;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            let k = k.trim();
            let v = v.trim().to_string();
            if k == "physical id" {
                phys_id = v;
            } else if k == "core id" {
                core_id = v;
            }
        }
    }
    if !phys_id.is_empty() && !core_id.is_empty() {
        pairs.insert((phys_id, core_id));
    }
    if pairs.is_empty() {
        None
    } else {
        Some(pairs.len() as u64)
    }
}

fn parse_pbs_conf(raw: &str) -> (Option<String>, Vec<String>) {
    let mut server = None;
    let mut hints = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=') {
            let k = k.trim();
            let v = v.trim().trim_matches('"').trim_matches('\'');
            if k == "PBS_SERVER" && !v.is_empty() {
                server = Some(v.to_string());
            } else if k == "PBS_START_SERVER" && v == "1" {
                hints.push("server".to_string());
            } else if k == "PBS_START_MOM" && v == "1" {
                hints.push("mom".to_string());
            } else if k == "PBS_START_SCHED" && v == "1" {
                hints.push("scheduler".to_string());
            }
        }
    }
    (server, hints)
}

fn parse_mount_fstype_for_path(mounts_raw: &str, target_path: &Path) -> Option<String> {
    let target_str = target_path.to_string_lossy();
    let mut best: Option<(usize, String)> = None;
    for line in mounts_raw.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 3 {
            continue;
        }
        let mountpoint = cols[1];
        let fstype = cols[2];
        let matches = mountpoint == "/"
            || target_str == mountpoint
            || target_str.starts_with(&format!("{mountpoint}/"));
        if matches {
            let len = mountpoint.len();
            if best.as_ref().is_none_or(|(b_len, _)| len > *b_len) {
                best = Some((len, fstype.to_string()));
            }
        }
    }
    best.map(|(_, fs)| fs)
}

fn command_exists_in_path(bin: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path_var).any(|dir| {
        let p = dir.join(bin);
        p.is_file()
    })
}

fn probe_storage_paths_read_only(
    paths: &[&Path],
    mounts_raw: Option<&str>,
    permission_errors: &mut Vec<String>,
) -> Vec<StorageProbeInput> {
    paths
        .iter()
        .map(|&p| {
            let meta_err = std::fs::metadata(p).err();
            let readable = match std::fs::read_dir(p) {
                Ok(_) => true,
                Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => {
                    permission_errors.push(format!("permission denied reading {}", p.display()));
                    false
                }
                Err(_) => meta_err.is_none(),
            };
            let disk = probe_filesystem_disk(p);
            let fstype = mounts_raw.and_then(|m| parse_mount_fstype_for_path(m, p));
            let storage_class = classify_filesystem_type(fstype.as_deref());
            let writable_by_mode = if readable {
                Some(
                    std::fs::metadata(p)
                        .map(|m| !m.permissions().readonly())
                        .unwrap_or(false),
                )
            } else {
                None
            };
            StorageProbeInput {
                path: p.display().to_string(),
                storage_class,
                filesystem_type: fstype,
                total_bytes: disk.total_bytes,
                available_bytes: disk.available_bytes,
                readable,
                writable_by_mode,
            }
        })
        .collect()
}

/// Collects a strictly read-only H1 host inventory & preflight report from the local Linux host.
pub fn collect_host_preflight_read_only(
    target_role: HostRole,
    inspect_paths: Option<&[&Path]>,
) -> HostInventoryReport {
    let now = Timestamp::now();
    let mut permission_errors = Vec::new();

    let arch_report = discover_architecture_report(false);
    let linux_platform = crate::linux_platform::discover_linux_platform(
        None,
        false,
        false,
        false,
        &arch_report.cpu_capabilities,
    );
    let hw = discover_hardware_inventory();

    let hostname = read_trimmed_ro(Path::new("/etc/hostname"), &mut permission_errors)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            run_output_with_timeout("hostname", &[], 1500)
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .filter(|s| !s.is_empty())
        });

    let machine_id_sha256 = read_trimmed_ro(Path::new("/etc/machine-id"), &mut permission_errors)
        .map(|raw| {
            let mut h = Sha256::new();
            h.update(raw.as_bytes());
            hpc_contracts::format_sha256_digest(&h.finalize())
        });

    let boot_id = read_trimmed_ro(
        Path::new("/proc/sys/kernel/random/boot_id"),
        &mut permission_errors,
    )
    .and_then(|s| Uuid::parse_str(&s).ok());

    let os_release_raw =
        read_trimmed_ro(Path::new("/etc/os-release"), &mut permission_errors).unwrap_or_default();

    let meminfo_raw = read_trimmed_ro(Path::new("/proc/meminfo"), &mut permission_errors);
    let mem_total_bytes = meminfo_raw
        .as_deref()
        .and_then(|r| parse_meminfo_bytes(r, "MemTotal:"));
    let mem_available_bytes = meminfo_raw
        .as_deref()
        .and_then(|r| parse_meminfo_bytes(r, "MemAvailable:"));
    let swap_total_bytes = meminfo_raw
        .as_deref()
        .and_then(|r| parse_meminfo_bytes(r, "SwapTotal:"));

    let cpuinfo_raw = read_trimmed_ro(Path::new("/proc/cpuinfo"), &mut permission_errors);
    let logical_cpus = std::thread::available_parallelism()
        .ok()
        .map(|n| n.get() as u64);
    let physical_cores = cpuinfo_raw.as_deref().and_then(parse_physical_core_count);

    let numa_nodes = std::fs::read_dir("/sys/devices/system/node")
        .ok()
        .map(|rd| {
            rd.filter_map(Result::ok)
                .filter(|e| {
                    e.file_name()
                        .to_str()
                        .is_some_and(|n| n.starts_with("node"))
                })
                .count() as u64
        })
        .filter(|&c| c > 0);

    let mounts_raw = read_trimmed_ro(Path::new("/proc/mounts"), &mut permission_errors);
    let default_paths = [Path::new("/var/tmp"), Path::new("/")];
    let paths_to_probe = inspect_paths.unwrap_or(&default_paths);
    let storage_probes = probe_storage_paths_read_only(
        paths_to_probe,
        mounts_raw.as_deref(),
        &mut permission_errors,
    );

    let mut interfaces = Vec::new();
    if let Ok(rd) = std::fs::read_dir("/sys/class/net") {
        for entry in rd.filter_map(Result::ok) {
            let name = entry.file_name().to_string_lossy().to_string();
            let operstate = std::fs::read_to_string(entry.path().join("operstate"))
                .map(|s| s.trim().to_string())
                .unwrap_or_else(|_| "unknown".to_string());
            interfaces.push(NetworkInterfaceInventory {
                name,
                operstate,
                has_ipv4: true,
                has_ipv6: Path::new("/proc/net/if_inet6").exists(),
            });
        }
        interfaces.sort_by(|a, b| a.name.cmp(&b.name));
    }

    let hostname_resolvable = hostname.as_deref().map_or(CapabilityState::Unknown, |h| {
        if let Some(out) = run_output_with_timeout("getent", &["hosts", h], 1500) {
            if out.status.success() {
                CapabilityState::Available
            } else {
                CapabilityState::Unavailable
            }
        } else {
            CapabilityState::Unknown
        }
    });

    let (time_sync_service, time_synchronized, time_sync_detail) = if let Some(out) =
        run_output_with_timeout("timedatectl", &["show", "-p", "NTPSynchronized"], 1500)
    {
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
            let state = if text.ends_with("=yes") {
                CapabilityState::Available
            } else if text.ends_with("=no") {
                CapabilityState::Unavailable
            } else {
                CapabilityState::Unknown
            };
            ("systemd-timesyncd".to_string(), state, Some(text))
        } else {
            ("unknown".to_string(), CapabilityState::Unknown, None)
        }
    } else {
        ("unknown".to_string(), CapabilityState::Unknown, None)
    };

    let cgroup_version = match linux_platform.kernel.cgroup_version.as_deref() {
        Some("v2") => CgroupVersion::V2,
        Some("v1") => CgroupVersion::V1,
        Some("hybrid") => CgroupVersion::Hybrid,
        _ => CgroupVersion::Unknown,
    };

    let podman_installed = command_exists_in_path("podman");
    let podman_version = if podman_installed {
        run_output_with_timeout("podman", &["--version"], 2000)
            .filter(|o| o.status.success())
            .map(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .trim()
                    .trim_start_matches("podman version ")
                    .to_string()
            })
    } else {
        None
    };
    let podman_storage_driver = if podman_installed {
        run_output_with_timeout(
            "podman",
            &["info", "--format", "{{.Store.GraphDriverName}}"],
            2500,
        )
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
    } else {
        None
    };

    let qsub_present = command_exists_in_path("qsub");
    let qstat_present = command_exists_in_path("qstat");
    let pbsnodes_present = command_exists_in_path("pbsnodes");
    let pbs_conf_raw = read_trimmed_ro(Path::new("/etc/pbs.conf"), &mut permission_errors);
    let pbs_conf_present = pbs_conf_raw.is_some();
    let (pbs_server, pbs_role_hints) = pbs_conf_raw
        .as_deref()
        .map(parse_pbs_conf)
        .unwrap_or((None, Vec::new()));
    let pbs_version = if qstat_present {
        run_output_with_timeout("qstat", &["--version"], 2000)
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .filter(|s| !s.is_empty())
    } else {
        None
    };

    let input = HostPreflightProbeInput {
        captured_at: now,
        hostname,
        machine_id_sha256,
        boot_id,
        os_release_raw,
        kernel_release: linux_platform.kernel.kernel_release,
        kernel_arch: CanonicalArch::parse(&arch_report.execution.kernel_architecture)
            .canonical_id()
            .to_string(),
        userspace_arch: CanonicalArch::parse(&arch_report.execution.process_architecture)
            .canonical_id()
            .to_string(),
        libc_kind: linux_platform.libc.kind,
        libc_version: linux_platform.libc.version,
        init_system: format!("{:?}", linux_platform.init_system).to_ascii_lowercase(),
        available_package_bins: linux_platform.available_package_bins,
        is_wsl2: linux_platform.is_wsl2,
        logical_cpus,
        physical_cores,
        numa_nodes,
        mem_total_bytes,
        mem_available_bytes,
        swap_total_bytes,
        gpu_devices_detected: hw.gpus.len() as u32,
        storage_probes,
        hostname_resolvable,
        interfaces,
        time_sync_service,
        time_synchronized,
        time_sync_detail,
        cgroup_version,
        user_namespaces: linux_platform.capabilities.user_namespaces.status,
        subuid_subgid: if linux_platform.capabilities.subuid.is_available()
            && linux_platform.capabilities.subgid.is_available()
        {
            CapabilityState::Available
        } else {
            linux_platform.capabilities.subuid.status
        },
        lsm_mode: linux_platform
            .kernel
            .lsm_mode
            .unwrap_or_else(|| "unknown".to_string()),
        seccomp: linux_platform.capabilities.seccomp.status,
        podman_installed,
        podman_version,
        rootless_podman_capable: linux_platform.capabilities.podman_functional.status,
        podman_storage_driver,
        overlayfs: linux_platform.capabilities.overlayfs.status,
        fuse_overlayfs: linux_platform.capabilities.fuse_overlayfs.status,
        qsub_present,
        qstat_present,
        pbsnodes_present,
        pbs_conf_present,
        pbs_version,
        pbs_server,
        pbs_role_hints,
        permission_errors,
    };

    evaluate_host_preflight(&input, target_role, now, DEFAULT_PREFLIGHT_MAX_AGE_SECS)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIX_DEBIAN_AMD64: &str =
        include_str!("../../../../../tests/fixtures/hpc/h1/probe_debian13_amd64_ready.json");
    const FIX_DEBIAN_ARM64: &str =
        include_str!("../../../../../tests/fixtures/hpc/h1/probe_debian13_arm64_ready.json");
    const FIX_UBUNTU: &str =
        include_str!("../../../../../tests/fixtures/hpc/h1/probe_ubuntu2404_amd64_ready.json");
    const FIX_ROCKY: &str =
        include_str!("../../../../../tests/fixtures/hpc/h1/probe_rocky9_amd64_selinux_ready.json");
    const FIX_FEDORA: &str =
        include_str!("../../../../../tests/fixtures/hpc/h1/probe_fedora41_amd64_ready.json");
    const FIX_ARCH: &str =
        include_str!("../../../../../tests/fixtures/hpc/h1/probe_arch_amd64_ready.json");
    const FIX_ALPINE: &str =
        include_str!("../../../../../tests/fixtures/hpc/h1/probe_alpine321_musl_blocked.json");
    const FIX_MISSING_CMDS: &str =
        include_str!("../../../../../tests/fixtures/hpc/h1/probe_missing_commands_blocked.json");
    const FIX_EACCES: &str =
        include_str!("../../../../../tests/fixtures/hpc/h1/probe_permission_denied_unknown.json");
    const FIX_STALE: &str =
        include_str!("../../../../../tests/fixtures/hpc/h1/probe_stale_data_degraded.json");
    const FIX_NFS: &str = include_str!(
        "../../../../../tests/fixtures/hpc/h1/probe_nfs_controller_storage_blocked.json"
    );

    fn eval_now() -> Timestamp {
        "2026-12-21T12:01:00Z".parse().unwrap()
    }

    #[test]
    fn evaluates_supported_linux_and_arch_matrix_cleanly() {
        for (raw, role, expected_arch, expect_tier1) in [
            (FIX_DEBIAN_AMD64, HostRole::Control, "amd64", true),
            (FIX_DEBIAN_ARM64, HostRole::Execution, "arm64", false),
            (FIX_UBUNTU, HostRole::Execution, "amd64", false),
            (FIX_ROCKY, HostRole::Execution, "amd64", false),
            (FIX_FEDORA, HostRole::Execution, "amd64", false),
            (FIX_ARCH, HostRole::Execution, "amd64", false),
        ] {
            let input: HostPreflightProbeInput = serde_json::from_str(raw).unwrap();
            let rep =
                evaluate_host_preflight(&input, role, eval_now(), DEFAULT_PREFLIGHT_MAX_AGE_SECS);
            assert!(rep.read_only);
            assert_eq!(rep.platform.userspace_arch, expected_arch);
            assert_eq!(rep.preflight.overall_status, OverallPreflightStatus::Ready);
            if expect_tier1 {
                assert_eq!(rep.platform.tier, PlatformSupportTier::Tier1Tested);
            }
        }
    }

    #[test]
    fn selinux_enforcing_emits_volume_relabel_guidance() {
        let input: HostPreflightProbeInput = serde_json::from_str(FIX_ROCKY).unwrap();
        let rep = evaluate_host_preflight(
            &input,
            HostRole::Execution,
            eval_now(),
            DEFAULT_PREFLIGHT_MAX_AGE_SECS,
        );
        assert!(rep.podman.diagnostics.iter().any(|d| d.contains(":Z")));
    }

    #[test]
    fn alpine_musl_is_marked_unsupported_for_openpbs() {
        let input: HostPreflightProbeInput = serde_json::from_str(FIX_ALPINE).unwrap();
        let rep = evaluate_host_preflight(
            &input,
            HostRole::Execution,
            eval_now(),
            DEFAULT_PREFLIGHT_MAX_AGE_SECS,
        );
        assert_eq!(rep.platform.libc_kind, "musl");
        assert_eq!(
            rep.preflight.overall_status,
            OverallPreflightStatus::Unsupported
        );
        assert_eq!(rep.openpbs.status, PreflightCheckStatus::Fail);
    }

    #[test]
    fn missing_commands_block_without_fallback() {
        let input: HostPreflightProbeInput = serde_json::from_str(FIX_MISSING_CMDS).unwrap();
        let rep = evaluate_host_preflight(
            &input,
            HostRole::Execution,
            eval_now(),
            DEFAULT_PREFLIGHT_MAX_AGE_SECS,
        );
        assert_eq!(
            rep.preflight.overall_status,
            OverallPreflightStatus::Blocked
        );
        assert_eq!(rep.podman.status, PreflightCheckStatus::Blocked);
        assert_eq!(rep.openpbs.status, PreflightCheckStatus::Blocked);
    }

    #[test]
    fn permission_denied_preserves_unknown_without_zero_coercion() {
        let input: HostPreflightProbeInput = serde_json::from_str(FIX_EACCES).unwrap();
        let rep = evaluate_host_preflight(
            &input,
            HostRole::Control,
            eval_now(),
            DEFAULT_PREFLIGHT_MAX_AGE_SECS,
        );
        assert_eq!(
            rep.preflight.overall_status,
            OverallPreflightStatus::Blocked
        );
        assert_eq!(rep.compute.logical_cpus.quality, ResourceQuality::Unknown);
        assert_eq!(rep.compute.logical_cpus.value, None);
        assert_eq!(rep.compute.memory_total.quality, ResourceQuality::Unknown);
        assert_eq!(rep.compute.memory_total.value, None);
    }

    #[test]
    fn stale_probe_timestamp_marks_degraded_and_stale_quality() {
        let input: HostPreflightProbeInput = serde_json::from_str(FIX_STALE).unwrap();
        let rep = evaluate_host_preflight(
            &input,
            HostRole::Execution,
            eval_now(),
            DEFAULT_PREFLIGHT_MAX_AGE_SECS,
        );
        assert_eq!(
            rep.preflight.overall_status,
            OverallPreflightStatus::Degraded
        );
        assert_eq!(rep.compute.logical_cpus.quality, ResourceQuality::Stale);
        assert!(rep
            .preflight
            .checks
            .iter()
            .any(|c| c.id == "probe_freshness" && c.quality == ResourceQuality::Stale));
    }

    #[test]
    fn nfs_controller_db_storage_blocks_control_role() {
        let input: HostPreflightProbeInput = serde_json::from_str(FIX_NFS).unwrap();
        let rep = evaluate_host_preflight(
            &input,
            HostRole::Control,
            eval_now(),
            DEFAULT_PREFLIGHT_MAX_AGE_SECS,
        );
        assert_eq!(
            rep.preflight.overall_status,
            OverallPreflightStatus::Blocked
        );
        assert!(!rep.storage[0].controller_db_eligible);
        assert!(rep
            .preflight
            .checks
            .iter()
            .any(|c| c.id == "controller_db_storage" && c.status == PreflightCheckStatus::Blocked));
    }

    #[test]
    fn live_read_only_collection_never_mutates_directory() {
        let tmp = std::env::temp_dir().join(format!("cuprum-h1-ro-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let sentinel = tmp.join("sentinel.txt");
        std::fs::write(&sentinel, "immutable").unwrap();

        let paths = [tmp.as_path()];
        let rep = collect_host_preflight_read_only(HostRole::Execution, Some(&paths));
        assert!(rep.read_only);
        assert_eq!(rep.schema_version, PROTOCOL_VERSION);

        let entries: Vec<_> = std::fs::read_dir(&tmp)
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        assert_eq!(entries.len(), 1);
        assert_eq!(std::fs::read_to_string(&sentinel).unwrap(), "immutable");
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
