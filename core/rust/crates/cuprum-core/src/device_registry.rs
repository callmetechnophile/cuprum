//! M4 — Hardware Inventory, Field-Level Telemetry Quality & Connected-Device Registry.
//!
//! Data quality & ACL guarantees (`docs/architecture/device-discovery-registry.md`):
//! - Never substitutes `0` for unavailable telemetry; every metric carries `ProbeStatus`
//!   (`available`, `unavailable`, `not_exposed`, `permission_denied`, `unknown`),
//!   `source`, `timestamp`, `confidence`, and `freshness_seconds`.
//! - Separates physical capacity from currently available resources.
//! - Distinguishes `local` host probes from `remote_authenticated` registered devices.
//! - Enforces M0/M1 caller and project ACLs before returning remote devices, deduplicates
//!   identities via stable fingerprints, expires stale records, and syncs to M2 context graph.

use crate::graph_context::{
    FactKind, GraphContextBackend, GraphEntityKind, SqliteGraphContextStore, UpsertGraphEdgeInput,
    UpsertGraphNodeInput,
};
use crate::projects::{get_project_for_actor, ProjectRecord};
use environment_engine::{
    discover_hardware_inventory, discover_host_diagnostics, probe_filesystem_disk,
};
use jiff::Timestamp;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::path::Path;
use thiserror::Error;
use uuid::Uuid;

pub const DEVICE_INVENTORY_SCHEMA_VERSION: u64 = 1;

#[derive(Debug, Error)]
pub enum DeviceRegistryError {
    #[error("SQLite error in device registry: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("JSON error in device registry: {0}")]
    Json(#[from] serde_json::Error),
    #[error("access denied or project unavailable: {0}")]
    AccessDenied(String),
    #[error("invalid device input: {0}")]
    InvalidInput(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProbeStatus {
    Available,
    Unavailable,
    NotExposed,
    PermissionDenied,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProbeField<T> {
    pub status: ProbeStatus,
    pub value: Option<T>,
    pub source: String,
    pub timestamp: String,
    pub confidence: f64,
    pub freshness_seconds: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl<T> ProbeField<T> {
    #[must_use]
    pub fn available(value: T, source: impl Into<String>, timestamp: impl Into<String>) -> Self {
        Self {
            status: ProbeStatus::Available,
            value: Some(value),
            source: source.into(),
            timestamp: timestamp.into(),
            confidence: 1.0,
            freshness_seconds: 0,
            note: None,
        }
    }

    #[must_use]
    pub fn missing(
        status: ProbeStatus,
        source: impl Into<String>,
        timestamp: impl Into<String>,
        note: impl Into<String>,
    ) -> Self {
        Self {
            status,
            value: None,
            source: source.into(),
            timestamp: timestamp.into(),
            confidence: 0.0,
            freshness_seconds: 0,
            note: Some(note.into()),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StorageDeviceProbe {
    pub mount_point: String,
    pub device_name: String,
    pub model: ProbeField<String>,
    pub media_type: ProbeField<String>,
    pub filesystem: String,
    pub physical_capacity_bytes: ProbeField<u64>,
    pub available_bytes: ProbeField<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RamProbe {
    pub physical_total_bytes: ProbeField<u64>,
    pub currently_available_bytes: ProbeField<u64>,
    pub technology: ProbeField<String>,
    pub speed_mts: ProbeField<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GpuProbe {
    pub index: usize,
    pub vendor: String,
    pub model_name: String,
    pub vram_physical_total_mb: ProbeField<u64>,
    pub vram_currently_available_mb: ProbeField<u64>,
    pub driver_version: ProbeField<String>,
    pub cuda_version: ProbeField<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CpuProbe {
    pub model_name: ProbeField<String>,
    pub architecture: String,
    pub physical_cores: ProbeField<u32>,
    pub logical_cores: ProbeField<u32>,
    pub sockets: ProbeField<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OsProbe {
    pub distribution: String,
    pub version_or_build: ProbeField<String>,
    pub kernel_release: ProbeField<String>,
    pub architecture: String,
    pub is_wsl2: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeProbe {
    pub container_runtime: String,
    pub available: bool,
    pub version: ProbeField<String>,
    pub capabilities: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkInterfaceProbe {
    pub name: String,
    pub link_state: ProbeField<String>,
    pub address_family: ProbeField<String>,
    pub capabilities: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalSystemConfigReport {
    pub schema_version: u64,
    pub collected_at: String,
    pub origin: String,
    pub hostname: String,
    pub os: OsProbe,
    pub cpu: CpuProbe,
    pub ram: RamProbe,
    pub storage: Vec<StorageDeviceProbe>,
    pub gpus: Vec<GpuProbe>,
    pub runtime: RuntimeProbe,
    pub network: Vec<NetworkInterfaceProbe>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceOrigin {
    Local,
    RemoteAuthenticated,
}

impl DeviceOrigin {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::RemoteAuthenticated => "remote_authenticated",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, DeviceRegistryError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "local" => Ok(Self::Local),
            "remote_authenticated" | "remote" => Ok(Self::RemoteAuthenticated),
            other => Err(DeviceRegistryError::InvalidInput(format!(
                "unsupported device origin `{other}`"
            ))),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectedDeviceRecord {
    pub device_id: String,
    pub owner_user_id: String,
    pub project_scope: String,
    pub project_id: Option<String>,
    pub origin: DeviceOrigin,
    pub device_fingerprint: String,
    pub hostname: String,
    pub architecture: String,
    pub os_name: String,
    pub status: String,
    pub inventory: LocalSystemConfigReport,
    pub last_seen_at: String,
    pub expires_at: Option<String>,
}

pub trait DeviceProbeSource {
    fn probe_local_system(&self, workspace_root: &Path) -> LocalSystemConfigReport;
}

#[derive(Debug, Default)]
pub struct LinuxHostProbeSource;

fn read_sysfs_string(path: &Path, now: &str) -> ProbeField<String> {
    match std::fs::read_to_string(path) {
        Ok(raw) => {
            let trimmed = raw.trim().to_string();
            if trimmed.is_empty() {
                ProbeField::missing(
                    ProbeStatus::NotExposed,
                    path.to_string_lossy(),
                    now,
                    "empty sysfs attribute",
                )
            } else {
                ProbeField::available(trimmed, path.to_string_lossy(), now)
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => ProbeField::missing(
            ProbeStatus::PermissionDenied,
            path.to_string_lossy(),
            now,
            "permission denied without elevated privileges",
        ),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => ProbeField::missing(
            ProbeStatus::NotExposed,
            path.to_string_lossy(),
            now,
            "sysfs/DMI path not exposed by host or container",
        ),
        Err(e) => ProbeField::missing(
            ProbeStatus::Unknown,
            path.to_string_lossy(),
            now,
            format!("read failed: {e}"),
        ),
    }
}

fn probe_meminfo_bytes(now: &str) -> (ProbeField<u64>, ProbeField<u64>) {
    let Ok(raw) = std::fs::read_to_string("/proc/meminfo") else {
        return (
            ProbeField::missing(ProbeStatus::Unavailable, "/proc/meminfo", now, "unreadable"),
            ProbeField::missing(ProbeStatus::Unavailable, "/proc/meminfo", now, "unreadable"),
        );
    };
    let mut total = None;
    let mut avail = None;
    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            if let Some(kb) = rest
                .split_whitespace()
                .next()
                .and_then(|s| s.parse::<u64>().ok())
            {
                total = Some(kb * 1024);
            }
        } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
            if let Some(kb) = rest
                .split_whitespace()
                .next()
                .and_then(|s| s.parse::<u64>().ok())
            {
                avail = Some(kb * 1024);
            }
        }
    }
    let f_total = total.map_or_else(
        || {
            ProbeField::missing(
                ProbeStatus::Unknown,
                "/proc/meminfo",
                now,
                "MemTotal absent",
            )
        },
        |v| ProbeField::available(v, "/proc/meminfo", now),
    );
    let f_avail = avail.map_or_else(
        || {
            ProbeField::missing(
                ProbeStatus::NotExposed,
                "/proc/meminfo",
                now,
                "MemAvailable not exposed",
            )
        },
        |v| ProbeField::available(v, "/proc/meminfo", now),
    );
    (f_total, f_avail)
}

fn probe_cpu_info(arch: &str, now: &str) -> CpuProbe {
    let raw = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    let mut model: Option<String> = None;
    let mut logical = 0u32;
    let mut phys_ids: HashSet<String> = HashSet::new();
    let mut core_pairs: HashSet<(String, String)> = HashSet::new();
    let mut cur_phys = "0".to_string();

    for line in raw.lines() {
        if line.starts_with("processor") {
            logical += 1;
        } else if let Some((_, val)) = line.split_once(':') {
            let key = line.split(':').next().unwrap_or("").trim();
            let v = val.trim();
            if (key == "model name" || key == "Hardware" || key == "Processor") && model.is_none() {
                if !v.is_empty() {
                    model = Some(v.to_string());
                }
            } else if key == "physical id" {
                cur_phys = v.to_string();
                phys_ids.insert(cur_phys.clone());
            } else if key == "core id" {
                core_pairs.insert((cur_phys.clone(), v.to_string()));
            }
        }
    }

    let model_name = model.map_or_else(
        || {
            ProbeField::missing(
                ProbeStatus::NotExposed,
                "/proc/cpuinfo",
                now,
                "CPU model string not exposed",
            )
        },
        |m| ProbeField::available(m, "/proc/cpuinfo", now),
    );
    let logical_cores = if logical > 0 {
        ProbeField::available(logical, "/proc/cpuinfo", now)
    } else {
        ProbeField::missing(
            ProbeStatus::Unknown,
            "/proc/cpuinfo",
            now,
            "no cores listed",
        )
    };
    let physical_cores = if !core_pairs.is_empty() {
        ProbeField::available(core_pairs.len() as u32, "/proc/cpuinfo", now)
    } else {
        ProbeField::missing(
            ProbeStatus::NotExposed,
            "/proc/cpuinfo",
            now,
            "physical core topology not exposed",
        )
    };
    let sockets = if !phys_ids.is_empty() {
        ProbeField::available(phys_ids.len() as u32, "/proc/cpuinfo", now)
    } else {
        ProbeField::missing(
            ProbeStatus::NotExposed,
            "/proc/cpuinfo",
            now,
            "socket topology not exposed",
        )
    };

    CpuProbe {
        model_name,
        architecture: arch.to_string(),
        physical_cores,
        logical_cores,
        sockets,
    }
}

fn probe_storage(workspace_root: &Path, now: &str) -> Vec<StorageDeviceProbe> {
    let mut out = Vec::new();
    let mounts = std::fs::read_to_string("/proc/mounts").unwrap_or_default();
    let mut seen_mounts = HashSet::new();

    for line in mounts.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 3 {
            continue;
        }
        let dev = parts[0];
        let mnt = parts[1];
        let fs_type = parts[2];
        if !(dev.starts_with('/') || fs_type == "9p" || fs_type == "drvfs") {
            continue;
        }
        if mnt.starts_with("/proc") || mnt.starts_with("/sys") || mnt.starts_with("/dev") {
            continue;
        }
        if !seen_mounts.insert(mnt.to_string()) {
            continue;
        }
        let disk = probe_filesystem_disk(Path::new(mnt));
        let (phys, avail) = match (disk.total_bytes, disk.available_bytes) {
            (Some(t), Some(a)) => (
                ProbeField::available(t, "statvfs", now),
                ProbeField::available(a, "statvfs", now),
            ),
            _ => (
                ProbeField::missing(
                    ProbeStatus::PermissionDenied,
                    "statvfs",
                    now,
                    "statvfs failed",
                ),
                ProbeField::missing(
                    ProbeStatus::PermissionDenied,
                    "statvfs",
                    now,
                    "statvfs failed",
                ),
            ),
        };
        let block_base = Path::new(dev)
            .file_name()
            .map(|n| {
                n.to_string_lossy()
                    .trim_end_matches(char::is_numeric)
                    .to_string()
            })
            .unwrap_or_default();
        let model_path = Path::new("/sys/block")
            .join(&block_base)
            .join("device/model");
        let rot_path = Path::new("/sys/block")
            .join(&block_base)
            .join("queue/rotational");
        let model = if block_base.is_empty() {
            ProbeField::missing(ProbeStatus::NotExposed, "/sys/block", now, "virtual mount")
        } else {
            read_sysfs_string(&model_path, now)
        };
        let media_type = match std::fs::read_to_string(&rot_path) {
            Ok(r) if r.trim() == "0" => {
                ProbeField::available("ssd_or_nvme".into(), "/sys/block", now)
            }
            Ok(r) if r.trim() == "1" => ProbeField::available("hdd".into(), "/sys/block", now),
            _ => ProbeField::missing(
                ProbeStatus::NotExposed,
                "/sys/block",
                now,
                "rotational flag absent",
            ),
        };

        out.push(StorageDeviceProbe {
            mount_point: mnt.to_string(),
            device_name: dev.to_string(),
            model,
            media_type,
            filesystem: fs_type.to_string(),
            physical_capacity_bytes: phys,
            available_bytes: avail,
        });
        if out.len() >= 16 {
            break;
        }
    }

    if out.is_empty() {
        let disk = probe_filesystem_disk(workspace_root);
        out.push(StorageDeviceProbe {
            mount_point: workspace_root.to_string_lossy().to_string(),
            device_name: "workspace".into(),
            model: ProbeField::missing(ProbeStatus::NotExposed, "statvfs", now, "virtual mount"),
            media_type: ProbeField::missing(ProbeStatus::NotExposed, "statvfs", now, "unknown"),
            filesystem: "unknown".into(),
            physical_capacity_bytes: disk.total_bytes.map_or_else(
                || ProbeField::missing(ProbeStatus::Unavailable, "statvfs", now, "unavailable"),
                |v| ProbeField::available(v, "statvfs", now),
            ),
            available_bytes: disk.available_bytes.map_or_else(
                || ProbeField::missing(ProbeStatus::Unavailable, "statvfs", now, "unavailable"),
                |v| ProbeField::available(v, "statvfs", now),
            ),
        });
    }
    out
}

fn probe_network_interfaces(now: &str) -> Vec<NetworkInterfaceProbe> {
    let mut out = Vec::new();
    let net_dir = Path::new("/sys/class/net");
    let Ok(entries) = std::fs::read_dir(net_dir) else {
        return out;
    };
    for ent in entries.flatten() {
        let name = ent.file_name().to_string_lossy().to_string();
        let state = read_sysfs_string(&ent.path().join("operstate"), now);
        let addr_family = if name == "lo" {
            ProbeField::available("loopback".into(), "/sys/class/net", now)
        } else {
            ProbeField::missing(
                ProbeStatus::NotExposed,
                "/sys/class/net",
                now,
                "omits raw interface MAC/external IPs for privacy",
            )
        };
        let mut caps = Vec::new();
        if ent.path().join("wireless").exists() {
            caps.push("wireless".into());
        } else if name != "lo" {
            caps.push("ethernet_or_virtual".into());
        }
        out.push(NetworkInterfaceProbe {
            name,
            link_state: state,
            address_family: addr_family,
            capabilities: caps,
        });
        if out.len() >= 16 {
            break;
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

impl DeviceProbeSource for LinuxHostProbeSource {
    fn probe_local_system(&self, workspace_root: &Path) -> LocalSystemConfigReport {
        let now = Timestamp::now().to_string();
        let diag = discover_host_diagnostics(Some(workspace_root));
        let hw = discover_hardware_inventory();

        let hostname = std::fs::read_to_string("/proc/sys/kernel/hostname")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "localhost".into());
        let kernel = read_sysfs_string(Path::new("/proc/sys/kernel/osrelease"), &now);

        let os = OsProbe {
            distribution: diag.linux_platform.os_release.pretty_name.clone(),
            version_or_build: diag
                .linux_platform
                .os_release
                .version_id
                .clone()
                .map_or_else(
                    || {
                        ProbeField::missing(
                            ProbeStatus::NotExposed,
                            "/etc/os-release",
                            &now,
                            "VERSION_ID omitted",
                        )
                    },
                    |v| ProbeField::available(v, "/etc/os-release", &now),
                ),
            kernel_release: kernel,
            architecture: diag.architecture.clone(),
            is_wsl2: diag.is_wsl2,
        };

        let cpu = probe_cpu_info(&diag.architecture, &now);
        let (ram_total, ram_avail) = probe_meminfo_bytes(&now);
        let ram = RamProbe {
            physical_total_bytes: ram_total,
            currently_available_bytes: ram_avail,
            technology: ProbeField::missing(
                ProbeStatus::PermissionDenied,
                "/sys/firmware/dmi",
                &now,
                "SMBIOS/DMI memory type requires privileged SMBIOS access",
            ),
            speed_mts: ProbeField::missing(
                ProbeStatus::PermissionDenied,
                "/sys/firmware/dmi",
                &now,
                "memory clock speed requires privileged SMBIOS access",
            ),
        };

        let gpus = hw
            .gpus
            .into_iter()
            .map(|g| GpuProbe {
                index: g.index,
                vendor: g.vendor,
                model_name: g.name,
                vram_physical_total_mb: g.vram_total_mb.map_or_else(
                    || {
                        ProbeField::missing(
                            ProbeStatus::NotExposed,
                            "gpu_driver",
                            &now,
                            "driver did not expose physical VRAM",
                        )
                    },
                    |mb| ProbeField::available(mb, "gpu_driver", &now),
                ),
                // Never report fabricated 0 for live free VRAM without live driver query
                vram_currently_available_mb: ProbeField::missing(
                    ProbeStatus::NotExposed,
                    "gpu_driver",
                    &now,
                    "live free VRAM telemetry not queried without active CUDA/NVML runtime",
                ),
                driver_version: g.driver_version.map_or_else(
                    || {
                        ProbeField::missing(
                            ProbeStatus::NotExposed,
                            "gpu_driver",
                            &now,
                            "driver version absent",
                        )
                    },
                    |d| ProbeField::available(d, "gpu_driver", &now),
                ),
                cuda_version: g.cuda_version.map_or_else(
                    || {
                        ProbeField::missing(
                            ProbeStatus::Unavailable,
                            "cuda_driver",
                            &now,
                            "CUDA not detected",
                        )
                    },
                    |c| ProbeField::available(c, "cuda_driver", &now),
                ),
            })
            .collect();

        let mut rt_caps = Vec::new();
        if diag.podman_available {
            rt_caps.push("rootless_containers".into());
        }
        if diag.buildah_available {
            rt_caps.push("buildah_oci_build".into());
        }
        if diag.skopeo_available {
            rt_caps.push("skopeo_inspect".into());
        }
        if hw.compute_runtimes.cuda {
            rt_caps.push("cuda".into());
        }
        if hw.compute_runtimes.vulkan {
            rt_caps.push("vulkan".into());
        }
        let runtime = RuntimeProbe {
            container_runtime: "podman".into(),
            available: diag.podman_available,
            version: diag.podman_version.clone().map_or_else(
                || {
                    ProbeField::missing(
                        ProbeStatus::Unavailable,
                        "podman --version",
                        &now,
                        "podman not installed",
                    )
                },
                |v| ProbeField::available(v, "podman --version", &now),
            ),
            capabilities: rt_caps,
        };

        LocalSystemConfigReport {
            schema_version: DEVICE_INVENTORY_SCHEMA_VERSION,
            collected_at: now.clone(),
            origin: DeviceOrigin::Local.as_str().into(),
            hostname,
            os,
            cpu,
            ram,
            storage: probe_storage(workspace_root, &now),
            gpus,
            runtime,
            network: probe_network_interfaces(&now),
        }
    }
}

#[must_use]
pub fn format_human_config(report: &LocalSystemConfigReport) -> String {
    let fmt_u64 = |f: &ProbeField<u64>| match (&f.status, f.value) {
        (ProbeStatus::Available, Some(v)) => format!("{v}"),
        (st, _) => format!("<{st:?}>"),
    };
    let mut lines = vec![
        format!(
            "Host: {} | OS: {} ({}) | Origin: {}",
            report.hostname, report.os.distribution, report.os.architecture, report.origin
        ),
        format!(
            "CPU: {} | Logical cores: {} | Physical cores: {}",
            report
                .cpu
                .model_name
                .value
                .as_deref()
                .unwrap_or("<not_exposed>"),
            fmt_u64(&ProbeField {
                status: report.cpu.logical_cores.status,
                value: report.cpu.logical_cores.value.map(u64::from),
                source: report.cpu.logical_cores.source.clone(),
                timestamp: report.cpu.logical_cores.timestamp.clone(),
                confidence: report.cpu.logical_cores.confidence,
                freshness_seconds: report.cpu.logical_cores.freshness_seconds,
                note: report.cpu.logical_cores.note.clone(),
            }),
            fmt_u64(&ProbeField {
                status: report.cpu.physical_cores.status,
                value: report.cpu.physical_cores.value.map(u64::from),
                source: report.cpu.physical_cores.source.clone(),
                timestamp: report.cpu.physical_cores.timestamp.clone(),
                confidence: report.cpu.physical_cores.confidence,
                freshness_seconds: report.cpu.physical_cores.freshness_seconds,
                note: report.cpu.physical_cores.note.clone(),
            }),
        ),
        format!(
            "RAM Physical Bytes: {} | Available Bytes: {} | Tech: {:?}",
            fmt_u64(&report.ram.physical_total_bytes),
            fmt_u64(&report.ram.currently_available_bytes),
            report.ram.technology.status
        ),
        format!(
            "Runtime: {} (available={}, caps={})",
            report.runtime.container_runtime,
            report.runtime.available,
            report.runtime.capabilities.join(",")
        ),
        format!("GPUs detected: {}", report.gpus.len()),
        format!("Storage mounts probed: {}", report.storage.len()),
        format!("Network interfaces probed: {}", report.network.len()),
    ];
    for g in &report.gpus {
        lines.push(format!(
            "  GPU[{}]: {} {} | VRAM total={} avail={}",
            g.index,
            g.vendor,
            g.model_name,
            fmt_u64(&g.vram_physical_total_mb),
            fmt_u64(&g.vram_currently_available_mb),
        ));
    }
    lines.join("\n")
}

fn resolve_optional_proj(
    conn: &Connection,
    actor: &str,
    project_name_or_id: Option<&str>,
) -> Result<Option<ProjectRecord>, DeviceRegistryError> {
    let Some(target) = project_name_or_id else {
        return Ok(None);
    };
    let rec = get_project_for_actor(conn, actor, target)
        .map_err(|e| DeviceRegistryError::AccessDenied(e.to_string()))?
        .ok_or_else(|| {
            DeviceRegistryError::AccessDenied(format!("project `{target}` not accessible"))
        })?;
    Ok(Some(rec))
}

fn compute_device_fingerprint(
    origin: DeviceOrigin,
    hostname: &str,
    arch: &str,
    os_name: &str,
) -> String {
    let mut h = Sha256::new();
    h.update(origin.as_str().as_bytes());
    h.update(b":");
    h.update(hostname.to_ascii_lowercase().as_bytes());
    h.update(b":");
    h.update(arch.as_bytes());
    h.update(b":");
    h.update(os_name.as_bytes());
    format!(
        "devfp_{}",
        &hpc_contracts::encode_lower_hex(&h.finalize())[..24]
    )
}

/// Upserts a local or authenticated remote device with fingerprint deduplication and expiry.
pub fn upsert_connected_device(
    conn: &Connection,
    actor: &str,
    project_name_or_id: Option<&str>,
    origin: DeviceOrigin,
    mut inventory: LocalSystemConfigReport,
    expires_at: Option<&str>,
) -> Result<ConnectedDeviceRecord, DeviceRegistryError> {
    if actor.trim().is_empty() || inventory.hostname.trim().is_empty() {
        return Err(DeviceRegistryError::InvalidInput(
            "actor and hostname cannot be empty".into(),
        ));
    }
    let proj_opt = resolve_optional_proj(conn, actor, project_name_or_id)?;
    let (project_scope, project_id) = match proj_opt {
        Some(p) => (p.project_id.clone(), Some(p.project_id)),
        None => ("global".to_string(), None),
    };
    inventory.origin = origin.as_str().into();

    let fp = compute_device_fingerprint(
        origin,
        &inventory.hostname,
        &inventory.os.architecture,
        &inventory.os.distribution,
    );
    let now = Timestamp::now().to_string();
    let inv_json = serde_json::to_string(&inventory)?;
    let new_id = format!("dev_{}", Uuid::new_v4().simple());

    conn.execute(
        "INSERT INTO connected_devices (
            device_id, owner_user_id, project_scope, project_id, origin, device_fingerprint,
            hostname, architecture, os_name, status, inventory_json, last_seen_at,
            expires_at, created_at, updated_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'online', ?10, ?11, ?12, ?11, ?11)
         ON CONFLICT(owner_user_id, project_scope, device_fingerprint) DO UPDATE SET
            status = 'online',
            inventory_json = excluded.inventory_json,
            last_seen_at = excluded.last_seen_at,
            expires_at = excluded.expires_at,
            updated_at = excluded.updated_at",
        params![
            new_id,
            actor,
            project_scope,
            project_id,
            origin.as_str(),
            fp,
            inventory.hostname,
            inventory.os.architecture,
            inventory.os.distribution,
            inv_json,
            now,
            expires_at,
        ],
    )?;

    let row = conn.query_row(
        "SELECT device_id, owner_user_id, project_scope, project_id, origin, device_fingerprint,
                hostname, architecture, os_name, status, inventory_json, last_seen_at, expires_at
         FROM connected_devices
         WHERE owner_user_id = ?1 AND project_scope = ?2 AND device_fingerprint = ?3",
        params![actor, project_scope, fp],
        |r| {
            let orig_s: String = r.get(4)?;
            let inv_s: String = r.get(10)?;
            let inv: LocalSystemConfigReport =
                serde_json::from_str(&inv_s).unwrap_or_else(|_| inventory.clone());
            Ok(ConnectedDeviceRecord {
                device_id: r.get(0)?,
                owner_user_id: r.get(1)?,
                project_scope: r.get(2)?,
                project_id: r.get(3)?,
                origin: DeviceOrigin::parse(&orig_s).unwrap_or(DeviceOrigin::Local),
                device_fingerprint: r.get(5)?,
                hostname: r.get(6)?,
                architecture: r.get(7)?,
                os_name: r.get(8)?,
                status: r.get(9)?,
                inventory: inv,
                last_seen_at: r.get(11)?,
                expires_at: r.get(12)?,
            })
        },
    )?;

    conn.execute(
        "INSERT INTO device_inventory_snapshots (snapshot_id, device_id, schema_version, snapshot_json, collected_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            format!("dsnap_{}", Uuid::new_v4().simple()),
            row.device_id,
            i64::try_from(DEVICE_INVENTORY_SCHEMA_VERSION).unwrap_or(1),
            inv_json,
            now,
        ],
    )?;

    Ok(row)
}

/// Lists non-expired local + ACL-permitted project remote devices visible to caller.
pub fn list_visible_devices(
    conn: &Connection,
    actor: &str,
    project_name_or_id: Option<&str>,
) -> Result<Vec<ConnectedDeviceRecord>, DeviceRegistryError> {
    let proj_opt = resolve_optional_proj(conn, actor, project_name_or_id)?;
    let now = Timestamp::now().to_string();
    let proj_scope = proj_opt.as_ref().map(|p| p.project_id.clone());

    let mut stmt = conn.prepare(
        "SELECT device_id, owner_user_id, project_scope, project_id, origin, device_fingerprint,
                hostname, architecture, os_name, status, inventory_json, last_seen_at, expires_at
         FROM connected_devices
         WHERE owner_user_id = ?1
           AND (expires_at IS NULL OR expires_at > ?2)
           AND (project_scope = 'global' OR (?3 IS NOT NULL AND project_scope = ?3))
         ORDER BY origin ASC, last_seen_at DESC",
    )?;
    let rows = stmt
        .query_map(params![actor, now, proj_scope], |r| {
            let orig_s: String = r.get(4)?;
            let inv_s: String = r.get(10)?;
            let inv: LocalSystemConfigReport = serde_json::from_str(&inv_s).map_err(|e| {
                rusqlite::Error::FromSqlConversionFailure(
                    10,
                    rusqlite::types::Type::Text,
                    Box::new(e),
                )
            })?;
            Ok(ConnectedDeviceRecord {
                device_id: r.get(0)?,
                owner_user_id: r.get(1)?,
                project_scope: r.get(2)?,
                project_id: r.get(3)?,
                origin: DeviceOrigin::parse(&orig_s).unwrap_or(DeviceOrigin::Local),
                device_fingerprint: r.get(5)?,
                hostname: r.get(6)?,
                architecture: r.get(7)?,
                os_name: r.get(8)?,
                status: r.get(9)?,
                inventory: inv,
                last_seen_at: r.get(11)?,
                expires_at: r.get(12)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub fn prune_stale_devices(conn: &Connection, actor: &str) -> Result<u64, DeviceRegistryError> {
    let now = Timestamp::now().to_string();
    let removed = conn.execute(
        "DELETE FROM connected_devices WHERE owner_user_id = ?1 AND expires_at IS NOT NULL AND expires_at <= ?2",
        params![actor, now],
    )?;
    Ok(u64::try_from(removed).unwrap_or(0))
}

/// Synchronizes visible devices into M2 `SqliteGraphContextStore` (`Device` & `Host` nodes).
pub fn sync_devices_to_graph(
    conn: &Connection,
    actor: &str,
    project_name_or_id: &str,
) -> Result<u64, DeviceRegistryError> {
    let proj = get_project_for_actor(conn, actor, project_name_or_id)
        .map_err(|e| DeviceRegistryError::AccessDenied(e.to_string()))?
        .ok_or_else(|| {
            DeviceRegistryError::AccessDenied(format!(
                "project `{project_name_or_id}` inaccessible"
            ))
        })?;
    let devices = list_visible_devices(conn, actor, Some(&proj.project_id))?;
    let gstore = SqliteGraphContextStore::new(conn);
    let (pnode, _) = gstore
        .upsert_node(
            actor,
            &proj.project_id,
            &UpsertGraphNodeInput {
                entity_kind: GraphEntityKind::Project,
                external_key: &proj.project_id,
                label: &proj.name,
                fact_kind: FactKind::Observed,
                provenance_source: "sqlite:projects",
                provenance_record_id: &proj.project_id,
                confidence: 1.0,
                properties: serde_json::json!({}),
                expires_at: None,
            },
        )
        .map_err(|e| DeviceRegistryError::AccessDenied(e.to_string()))?;

    let mut synced = 0u64;
    for dev in devices {
        let (dnode, _) = gstore
            .upsert_node(
                actor,
                &proj.project_id,
                &UpsertGraphNodeInput {
                    entity_kind: GraphEntityKind::Device,
                    external_key: &dev.device_fingerprint,
                    label: &format!("{} ({})", dev.hostname, dev.architecture),
                    fact_kind: FactKind::Observed,
                    provenance_source: dev.origin.as_str(),
                    provenance_record_id: &dev.device_id,
                    confidence: 1.0,
                    properties: serde_json::json!({
                        "origin": dev.origin.as_str(),
                        "os": dev.os_name,
                        "gpu_count": dev.inventory.gpus.len(),
                    }),
                    expires_at: dev.expires_at.as_deref(),
                },
            )
            .map_err(|e| DeviceRegistryError::AccessDenied(e.to_string()))?;
        let _ = gstore.upsert_edge(
            actor,
            &proj.project_id,
            &UpsertGraphEdgeInput {
                from_node_id: &pnode.node_id,
                to_node_id: &dnode.node_id,
                rel_type: "targets_device",
                edge_version: 1,
                fact_kind: FactKind::Observed,
                provenance_source: "device_registry",
                provenance_record_id: &dev.device_id,
                confidence: 1.0,
                properties: serde_json::json!({}),
                expires_at: dev.expires_at.as_deref(),
            },
        );
        synced += 1;
    }
    Ok(synced)
}
