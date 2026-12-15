//! Distribution-agnostic Linux platform, libc, init system, package-manager,
//! kernel capability, and Tier 1/2/3 compatibility detection.

use crate::architecture::CanonicalArch;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinuxDistroFamily {
    DebianLike,
    RhelFedora,
    ArchLike,
    SuseLike,
    AlpineMusl,
    Gentoo,
    RaspberryPiOs,
    UnsupportedEmbedded,
    OtherLinux,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PackageManagerKind {
    Apt,
    Dnf,
    Pacman,
    Zypper,
    Apk,
    Emerge,
    Xbps,
    Nix,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InitSystemKind {
    Systemd,
    OpenRc,
    Runit,
    S6,
    SysVInit,
    ContainerPid1,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlatformSupportTier {
    /// Full native or container CI + runtime + hardware suite passed for this distro & arch.
    Tier1Tested,
    /// Kernel, libc, package manager, architecture, and container capabilities verified, not full CI tested.
    Tier2CapabilityCompatible,
    /// Missing mandatory kernel/runtime capabilities, unsupported arch, or excluded embedded OS.
    Tier3UnsupportedOrBlocked,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OsReleaseInfo {
    pub id: String,
    pub id_like: Vec<String>,
    pub name: String,
    pub pretty_name: String,
    pub version_id: Option<String>,
    pub version_codename: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LibcInfo {
    pub kind: String, // "glibc" | "musl" | "unknown"
    pub version: Option<String>,
    pub detection_method: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityState {
    Available,
    Unavailable,
    Unsupported,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CapabilityStatus {
    pub status: CapabilityState,
    pub detection_method: String,
    pub evidence: Option<String>,
    pub reason: Option<String>,
    pub remediable: bool,
}

impl CapabilityStatus {
    pub fn available(method: impl Into<String>, evidence: Option<String>) -> Self {
        Self {
            status: CapabilityState::Available,
            detection_method: method.into(),
            evidence,
            reason: None,
            remediable: false,
        }
    }
    pub fn unavailable(
        method: impl Into<String>,
        reason: impl Into<String>,
        remediable: bool,
        evidence: Option<String>,
    ) -> Self {
        Self {
            status: CapabilityState::Unavailable,
            detection_method: method.into(),
            evidence,
            reason: Some(reason.into()),
            remediable,
        }
    }
    pub fn unsupported(
        method: impl Into<String>,
        reason: impl Into<String>,
        evidence: Option<String>,
    ) -> Self {
        Self {
            status: CapabilityState::Unsupported,
            detection_method: method.into(),
            evidence,
            reason: Some(reason.into()),
            remediable: false,
        }
    }
    pub fn unknown(method: impl Into<String>, reason: impl Into<String>) -> Self {
        Self {
            status: CapabilityState::Unknown,
            detection_method: method.into(),
            evidence: None,
            reason: Some(reason.into()),
            remediable: true,
        }
    }
    pub fn is_available(&self) -> bool {
        self.status == CapabilityState::Available
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RuntimeCapabilities {
    pub user_namespaces: CapabilityStatus,
    pub mount_namespace: CapabilityStatus,
    pub pid_namespace: CapabilityStatus,
    pub ipc_namespace: CapabilityStatus,
    pub network_namespace: CapabilityStatus,
    pub uid_gid_mapping: CapabilityStatus,
    pub subuid: CapabilityStatus,
    pub subgid: CapabilityStatus,
    pub cgroups: CapabilityStatus,
    pub cgroup_delegation: CapabilityStatus,
    pub seccomp: CapabilityStatus,
    pub overlayfs: CapabilityStatus,
    pub fuse_overlayfs: CapabilityStatus,
    pub dev_fuse: CapabilityStatus,
    pub storage_filesystem: CapabilityStatus,
    pub lsm: CapabilityStatus,
    pub podman_functional: CapabilityStatus,
    pub buildah_functional: CapabilityStatus,
    pub skopeo_available: CapabilityStatus,
    pub gpu: CapabilityStatus,
    pub gui_display: CapabilityStatus,
    pub usb_hardware: CapabilityStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HostPlatform {
    pub host_os: String,
    pub execution_environment: String, // "native_linux" | "wsl2_linux" | "windows_host_without_wsl2"
    pub wsl2_distro_name: Option<String>,
    pub distro_id: String,
    pub distro_name: String,
    pub distro_pretty_name: String,
    pub distro_version: Option<String>,
    pub distro_family: LinuxDistroFamily,
    pub libc: LibcInfo,
    pub init_system: InitSystemKind,
    pub package_managers: Vec<PackageManagerKind>,
    pub primary_package_manager: PackageManagerKind,
    pub host_architecture: String,
    pub process_architecture: String,
    pub execution_architecture: String,
    pub package_architecture: Option<String>,
    pub support_tier: PlatformSupportTier,
    pub tier_label: String,
    pub tier_reason: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct KernelCapabilities {
    pub kernel_name: String,
    pub kernel_release: Option<String>,
    pub kernel_version: Option<String>,
    pub user_namespaces_enabled: Option<bool>,
    #[serde(default)]
    pub mount_namespace_supported: Option<bool>,
    #[serde(default)]
    pub pid_namespace_supported: Option<bool>,
    #[serde(default)]
    pub ipc_namespace_supported: Option<bool>,
    pub uid_gid_mapping_ok: bool,
    pub subuid_configured: bool,
    pub subgid_configured: bool,
    pub cgroup_version: Option<String>,
    pub cgroup_controllers: Vec<String>,
    #[serde(default)]
    pub cgroup_delegation_ok: bool,
    pub seccomp_supported: Option<bool>,
    #[serde(default)]
    pub seccomp_mode: Option<u8>,
    pub netns_supported: Option<bool>,
    pub overlayfs_supported: Option<bool>,
    pub fuse_overlayfs_available: bool,
    #[serde(default)]
    pub dev_fuse_accessible: bool,
    pub storage_fs_type: Option<String>,
    pub storage_fs_compatible: bool,
    pub lsm_mode: Option<String>,
    pub podman_available: bool,
    pub buildah_available: bool,
    pub skopeo_available: bool,
    pub rootless_podman_ok: bool,
    #[serde(default)]
    pub buildah_functional_ok: bool,
    pub gpu_present: bool,
    pub gui_display_available: bool,
    pub usb_bus_present: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LinuxPlatformReport {
    pub host_kind: String, // "native_linux" | "wsl2_linux" | "windows_host" | "other"
    pub is_wsl2: bool,
    pub wsl_distro_name: Option<String>,
    pub os_release: OsReleaseInfo,
    pub family: LinuxDistroFamily,
    pub architecture: String,
    pub package_architecture: Option<String>,
    pub libc: LibcInfo,
    pub init_system: InitSystemKind,
    pub package_manager: PackageManagerKind,
    #[serde(default)]
    pub package_managers: Vec<PackageManagerKind>,
    #[serde(default)]
    pub available_package_bins: Vec<String>,
    pub cpu_capabilities: Vec<String>,
    pub kernel: KernelCapabilities,
    pub capabilities: RuntimeCapabilities,
    pub tier: PlatformSupportTier,
    pub tier_label: String,
    pub supported_for_general_containers: bool,
    pub supported_for_hardware_workloads: bool,
    pub missing_capabilities: Vec<String>,
    pub remediation_hints: Vec<String>,
    pub tier_reason: String,
}

impl LinuxPlatformReport {
    pub fn to_host_platform(
        &self,
        host_os: &str,
        host_arch: &str,
        process_arch: &str,
    ) -> HostPlatform {
        let execution_environment = if self.host_kind == "windows_host" {
            "windows_host_without_wsl2".to_string()
        } else if self.is_wsl2 {
            "wsl2_linux".to_string()
        } else {
            "native_linux".to_string()
        };
        HostPlatform {
            host_os: host_os.to_string(),
            execution_environment,
            wsl2_distro_name: self.wsl_distro_name.clone(),
            distro_id: self.os_release.id.clone(),
            distro_name: self.os_release.name.clone(),
            distro_pretty_name: self.os_release.pretty_name.clone(),
            distro_version: self.os_release.version_id.clone(),
            distro_family: self.family,
            libc: self.libc.clone(),
            init_system: self.init_system,
            package_managers: if self.package_managers.is_empty() {
                vec![self.package_manager]
            } else {
                self.package_managers.clone()
            },
            primary_package_manager: self.package_manager,
            host_architecture: host_arch.to_string(),
            process_architecture: process_arch.to_string(),
            execution_architecture: self.architecture.clone(),
            package_architecture: self.package_architecture.clone(),
            support_tier: self.tier,
            tier_label: self.tier_label.clone(),
            tier_reason: self.tier_reason.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RawLinuxPlatformProbe {
    pub host_kind: String,
    pub is_wsl2: bool,
    pub wsl_distro_name: Option<String>,
    pub os_release_raw: String,
    pub android_or_chromeos_marker: Option<String>,
    pub machine_arch: String,
    pub package_arch: Option<String>,
    pub cpu_capabilities: Vec<String>,
    pub available_package_bins: Vec<String>,
    pub libc: LibcInfo,
    pub init_system: InitSystemKind,
    pub kernel: KernelCapabilities,
    /// Matrix tuples `(distro_id, version_prefix_or_star, canonical_arch)` that passed full integration tests.
    pub tier1_tested_matrix: Vec<(String, String, String)>,
}

pub fn default_tier1_tested_matrix() -> Vec<(String, String, String)> {
    vec![("debian".to_string(), "13".to_string(), "amd64".to_string())]
}

pub fn parse_os_release(raw: &str) -> OsReleaseInfo {
    let mut id = String::new();
    let mut id_like = Vec::new();
    let mut name = String::new();
    let mut pretty = String::new();
    let mut version_id = None;
    let mut codename = None;

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((k, v)) = trimmed.split_once('=') else {
            continue;
        };
        let val = v.trim().trim_matches('"').trim_matches('\'').to_string();
        match k.trim() {
            "ID" => id = val.to_ascii_lowercase(),
            "ID_LIKE" => {
                id_like = val
                    .split_whitespace()
                    .map(|s| s.trim().to_ascii_lowercase())
                    .filter(|s| !s.is_empty())
                    .collect();
            }
            "NAME" => name = val,
            "PRETTY_NAME" => pretty = val,
            "VERSION_ID" if !val.is_empty() => version_id = Some(val),
            "VERSION_CODENAME" if !val.is_empty() => codename = Some(val),
            _ => {}
        }
    }

    if id.is_empty() {
        id = "unknown".to_string();
    }
    if name.is_empty() {
        name = id.clone();
    }
    if pretty.is_empty() {
        pretty = name.clone();
    }

    OsReleaseInfo {
        id,
        id_like,
        name,
        pretty_name: pretty,
        version_id,
        version_codename: codename,
    }
}

pub fn classify_distro_family(
    os: &OsReleaseInfo,
    android_or_chromeos_marker: Option<&str>,
) -> LinuxDistroFamily {
    if android_or_chromeos_marker.is_some() {
        return LinuxDistroFamily::UnsupportedEmbedded;
    }
    let id = os.id.as_str();
    let pretty_low = os.pretty_name.to_ascii_lowercase();
    if matches!(
        id,
        "android" | "chromeos" | "chromiumos" | "buildroot" | "openwrt" | "yocto" | "poky"
    ) || pretty_low.contains("android")
        || pretty_low.contains("chromeos")
        || pretty_low.contains("chrome os")
    {
        return LinuxDistroFamily::UnsupportedEmbedded;
    }
    if id == "raspbian" || pretty_low.contains("raspberry pi") {
        return LinuxDistroFamily::RaspberryPiOs;
    }
    if matches!(
        id,
        "debian" | "ubuntu" | "linuxmint" | "pop" | "zorin" | "kali" | "devuan" | "neon"
    ) || os
        .id_like
        .iter()
        .any(|l| matches!(l.as_str(), "debian" | "ubuntu"))
    {
        return LinuxDistroFamily::DebianLike;
    }
    if matches!(
        id,
        "fedora" | "rhel" | "rocky" | "almalinux" | "centos" | "ol" | "nobara" | "eurolinux"
    ) || os
        .id_like
        .iter()
        .any(|l| matches!(l.as_str(), "fedora" | "rhel" | "centos"))
    {
        return LinuxDistroFamily::RhelFedora;
    }
    if matches!(id, "arch" | "manjaro" | "endeavouros" | "garuda" | "artix")
        || os
            .id_like
            .iter()
            .any(|l| matches!(l.as_str(), "arch" | "archlinux"))
    {
        return LinuxDistroFamily::ArchLike;
    }
    if id.starts_with("opensuse")
        || matches!(id, "sles" | "sled" | "suse")
        || os
            .id_like
            .iter()
            .any(|l| l.contains("suse") || l == "opensuse")
    {
        return LinuxDistroFamily::SuseLike;
    }
    if id == "alpine" || id == "postmarketos" || os.id_like.iter().any(|l| l == "alpine") {
        return LinuxDistroFamily::AlpineMusl;
    }
    if id == "gentoo" || os.id_like.iter().any(|l| l == "gentoo") {
        return LinuxDistroFamily::Gentoo;
    }
    LinuxDistroFamily::OtherLinux
}

/// Validates all compatible package managers from BOTH distribution family metadata AND executable availability.
pub fn select_verified_package_managers(
    family: LinuxDistroFamily,
    available_bins: &[String],
) -> Vec<PackageManagerKind> {
    let bins: HashSet<&str> = available_bins.iter().map(String::as_str).collect();
    let mut found = Vec::new();
    match family {
        LinuxDistroFamily::DebianLike | LinuxDistroFamily::RaspberryPiOs => {
            if bins.contains("apt-get") && bins.contains("dpkg-query") {
                found.push(PackageManagerKind::Apt);
            }
        }
        LinuxDistroFamily::RhelFedora => {
            if bins.contains("dnf")
                || bins.contains("dnf5")
                || bins.contains("microdnf")
                || bins.contains("yum")
            {
                found.push(PackageManagerKind::Dnf);
            }
        }
        LinuxDistroFamily::ArchLike => {
            if bins.contains("pacman") {
                found.push(PackageManagerKind::Pacman);
            }
        }
        LinuxDistroFamily::SuseLike => {
            if bins.contains("zypper") {
                found.push(PackageManagerKind::Zypper);
            }
        }
        LinuxDistroFamily::AlpineMusl => {
            if bins.contains("apk") {
                found.push(PackageManagerKind::Apk);
            }
        }
        LinuxDistroFamily::Gentoo => {
            if bins.contains("emerge") {
                found.push(PackageManagerKind::Emerge);
            }
        }
        LinuxDistroFamily::OtherLinux => {
            if bins.contains("xbps-install") && bins.contains("xbps-query") {
                found.push(PackageManagerKind::Xbps);
            } else if bins.contains("apt-get") && bins.contains("dpkg-query") {
                found.push(PackageManagerKind::Apt);
            } else if bins.contains("dnf") || bins.contains("dnf5") || bins.contains("microdnf") {
                found.push(PackageManagerKind::Dnf);
            } else if bins.contains("pacman") {
                found.push(PackageManagerKind::Pacman);
            } else if bins.contains("zypper") {
                found.push(PackageManagerKind::Zypper);
            } else if bins.contains("apk") {
                found.push(PackageManagerKind::Apk);
            }
        }
        LinuxDistroFamily::UnsupportedEmbedded => {}
    }
    if family != LinuxDistroFamily::UnsupportedEmbedded
        && (bins.contains("nix") || bins.contains("nix-env"))
        && !found.contains(&PackageManagerKind::Nix)
    {
        found.push(PackageManagerKind::Nix);
    }
    found
}

/// Validates primary package manager from BOTH distribution family metadata AND executable availability.
pub fn select_verified_package_manager(
    family: LinuxDistroFamily,
    available_bins: &[String],
) -> PackageManagerKind {
    select_verified_package_managers(family, available_bins)
        .into_iter()
        .next()
        .unwrap_or(PackageManagerKind::Unknown)
}

pub fn parse_ldd_version_output(text: &str) -> Option<LibcInfo> {
    let low = text.to_ascii_lowercase();
    if low.contains("musl") {
        let ver = text
            .lines()
            .find(|l| l.to_ascii_lowercase().contains("version"))
            .and_then(|l| l.split_whitespace().last())
            .map(ToString::to_string);
        return Some(LibcInfo {
            kind: "musl".to_string(),
            version: ver,
            detection_method: "ldd".to_string(),
        });
    }
    if low.contains("gnu libc") || low.contains("glibc") {
        let ver = text
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().last())
            .map(ToString::to_string);
        return Some(LibcInfo {
            kind: "glibc".to_string(),
            version: ver,
            detection_method: "ldd".to_string(),
        });
    }
    None
}

fn build_runtime_capabilities(raw: &RawLinuxPlatformProbe) -> RuntimeCapabilities {
    let k = &raw.kernel;
    let is_windows_no_guest = raw.host_kind == "windows_host";
    let method = if raw.is_wsl2 {
        "wsl2_guest_probe"
    } else if is_windows_no_guest {
        "windows_host_without_linux_guest"
    } else {
        "proc_sys_runtime_probe"
    };

    let bool_opt_status =
        |val: Option<bool>, cap_name: &str, remediable: bool, ev_true: &str| -> CapabilityStatus {
            if is_windows_no_guest {
                return CapabilityStatus::unknown(
                    method,
                    format!("{cap_name} requires an active Linux or WSL2 runtime"),
                );
            }
            match val {
                Some(true) => CapabilityStatus::available(method, Some(ev_true.to_string())),
                Some(false) => CapabilityStatus::unavailable(
                    method,
                    format!("{cap_name} disabled or unavailable"),
                    remediable,
                    None,
                ),
                None => CapabilityStatus::unknown(method, format!("{cap_name} probe inconclusive")),
            }
        };

    let user_namespaces = bool_opt_status(
        k.user_namespaces_enabled,
        "Linux user namespaces",
        true,
        "unprivileged userns allowed",
    );
    let mount_namespace = match k.mount_namespace_supported {
        Some(v) => bool_opt_status(Some(v), "Mount namespace", false, "/proc/self/ns/mnt"),
        None if k.user_namespaces_enabled == Some(true) && !is_windows_no_guest => {
            CapabilityStatus::unknown(method, "/proc/self/ns/mnt was not directly probed")
        }
        None => bool_opt_status(None, "Mount namespace", false, "/proc/self/ns/mnt"),
    };
    let pid_namespace = bool_opt_status(
        k.pid_namespace_supported,
        "PID namespace",
        false,
        "/proc/self/ns/pid",
    );
    let ipc_namespace = bool_opt_status(
        k.ipc_namespace_supported,
        "IPC namespace",
        false,
        "/proc/self/ns/ipc",
    );
    let network_namespace = bool_opt_status(
        k.netns_supported,
        "Network namespace",
        false,
        "/proc/self/ns/net",
    );

    let uid_gid_mapping = if is_windows_no_guest {
        CapabilityStatus::unknown(method, "No Linux guest active")
    } else if k.uid_gid_mapping_ok {
        CapabilityStatus::available(method, Some("valid /proc/self/{uid,gid}_map".into()))
    } else {
        CapabilityStatus::unavailable(
            method,
            "Invalid or missing /proc/self/uid_map or gid_map",
            true,
            None,
        )
    };

    let subuid = if is_windows_no_guest {
        CapabilityStatus::unknown(method, "No Linux guest active")
    } else if k.subuid_configured {
        CapabilityStatus::available(method, Some("/etc/subuid entry matches active user".into()))
    } else {
        CapabilityStatus::unavailable(
            method,
            "Missing active user range in /etc/subuid",
            true,
            None,
        )
    };
    let subgid = if is_windows_no_guest {
        CapabilityStatus::unknown(method, "No Linux guest active")
    } else if k.subgid_configured {
        CapabilityStatus::available(method, Some("/etc/subgid entry matches active user".into()))
    } else {
        CapabilityStatus::unavailable(
            method,
            "Missing active user range in /etc/subgid",
            true,
            None,
        )
    };

    let cgroups = if is_windows_no_guest {
        CapabilityStatus::unknown(method, "No Linux guest active")
    } else if let Some(ver) = &k.cgroup_version {
        CapabilityStatus::available(
            method,
            Some(format!(
                "cgroups {ver} ({})",
                k.cgroup_controllers.join(", ")
            )),
        )
    } else {
        CapabilityStatus::unavailable(method, "No cgroups filesystem mounted", true, None)
    };

    let cgroup_delegation = if is_windows_no_guest {
        CapabilityStatus::unknown(method, "No Linux guest active")
    } else if k.cgroup_delegation_ok {
        CapabilityStatus::available(
            method,
            Some("rootless user cgroup controllers delegated".into()),
        )
    } else if k.cgroup_version.is_some() {
        CapabilityStatus::unavailable(
            method,
            "User cgroup delegation absent (non-systemd or un-delegated slice)",
            true,
            k.cgroup_version.clone(),
        )
    } else {
        CapabilityStatus::unknown(
            method,
            "Cannot check cgroup delegation without cgroups mount",
        )
    };

    let seccomp = if is_windows_no_guest {
        CapabilityStatus::unknown(method, "No Linux guest active")
    } else {
        match k.seccomp_supported {
            Some(true) => CapabilityStatus::available(
                method,
                Some(format!(
                    "kernel seccomp enabled (process Seccomp mode={})",
                    k.seccomp_mode
                        .map(|m| m.to_string())
                        .unwrap_or_else(|| "verified".into())
                )),
            ),
            Some(false) => CapabilityStatus::unsupported(
                method,
                "Kernel seccomp disabled or unsupported",
                k.seccomp_mode.map(|m| format!("Seccomp={m}")),
            ),
            None => CapabilityStatus::unknown(method, "Seccomp capability inconclusive"),
        }
    };

    let overlayfs = bool_opt_status(
        k.overlayfs_supported,
        "Kernel overlayfs",
        true,
        "/proc/filesystems lists overlay",
    );
    let dev_fuse = if is_windows_no_guest {
        CapabilityStatus::unknown(method, "No Linux guest active")
    } else if k.dev_fuse_accessible {
        CapabilityStatus::available(method, Some("/dev/fuse accessible".into()))
    } else {
        CapabilityStatus::unavailable(
            method,
            "/dev/fuse unavailable or lacks rw permissions",
            true,
            None,
        )
    };
    let fuse_overlayfs = if is_windows_no_guest {
        CapabilityStatus::unknown(method, "No Linux guest active")
    } else if k.fuse_overlayfs_available && k.dev_fuse_accessible {
        CapabilityStatus::available(
            method,
            Some("fuse-overlayfs binary + /dev/fuse usable".into()),
        )
    } else if k.fuse_overlayfs_available {
        CapabilityStatus::unavailable(
            method,
            "fuse-overlayfs binary present but /dev/fuse inaccessible",
            true,
            None,
        )
    } else {
        CapabilityStatus::unavailable(method, "fuse-overlayfs binary not installed", true, None)
    };

    let storage_filesystem = if is_windows_no_guest {
        CapabilityStatus::unknown(method, "No Linux guest active")
    } else if k.storage_fs_compatible {
        CapabilityStatus::available(method, k.storage_fs_type.clone())
    } else {
        CapabilityStatus::unavailable(
            method,
            "Incompatible graphroot filesystem (e.g., drvfs/9p)",
            true,
            k.storage_fs_type.clone(),
        )
    };

    let lsm = if is_windows_no_guest {
        CapabilityStatus::unknown(method, "No Linux guest active")
    } else {
        match k.lsm_mode.as_deref() {
            Some(m) => CapabilityStatus::available(method, Some(m.to_string())),
            None => CapabilityStatus::unknown(method, "LSM status not detected"),
        }
    };

    let podman_functional = if is_windows_no_guest {
        CapabilityStatus::unknown(method, "Podman runs inside Linux/WSL2")
    } else if k.podman_available && k.rootless_podman_ok {
        CapabilityStatus::available(method, Some("podman unshare id succeeded".into()))
    } else if k.podman_available {
        CapabilityStatus::unavailable(
            method,
            "podman present but `podman unshare id` failed",
            true,
            None,
        )
    } else {
        CapabilityStatus::unavailable(method, "podman binary not installed", true, None)
    };

    let buildah_functional = if is_windows_no_guest {
        CapabilityStatus::unknown(method, "Buildah runs inside Linux/WSL2")
    } else if k.buildah_available && k.buildah_functional_ok {
        CapabilityStatus::available(method, Some("buildah unshare/info succeeded".into()))
    } else if k.buildah_available {
        CapabilityStatus::unavailable(
            method,
            "buildah binary present but functional unshare/info probe failed",
            true,
            None,
        )
    } else {
        CapabilityStatus::unavailable(method, "buildah binary not installed", true, None)
    };

    let skopeo_available = if is_windows_no_guest {
        CapabilityStatus::unknown(method, "Skopeo runs inside Linux/WSL2")
    } else if k.skopeo_available {
        CapabilityStatus::available(method, Some("skopeo present".into()))
    } else {
        CapabilityStatus::unavailable(method, "skopeo not installed", true, None)
    };

    let gpu = if k.gpu_present {
        CapabilityStatus::available(
            method,
            Some("/dev/nvidia0 or /dev/dri/renderD128 present".into()),
        )
    } else {
        CapabilityStatus::unavailable(method, "No GPU render device detected", false, None)
    };
    let gui_display = if k.gui_display_available {
        CapabilityStatus::available(
            method,
            Some("DISPLAY/WAYLAND_DISPLAY/WSLg socket present".into()),
        )
    } else {
        CapabilityStatus::unavailable(
            method,
            "No X11/Wayland/WSLg display socket detected",
            false,
            None,
        )
    };
    let usb_hardware = if k.usb_bus_present {
        CapabilityStatus::available(method, Some("/dev/bus/usb present".into()))
    } else {
        CapabilityStatus::unavailable(method, "/dev/bus/usb unavailable", false, None)
    };

    RuntimeCapabilities {
        user_namespaces,
        mount_namespace,
        pid_namespace,
        ipc_namespace,
        network_namespace,
        uid_gid_mapping,
        subuid,
        subgid,
        cgroups,
        cgroup_delegation,
        seccomp,
        overlayfs,
        fuse_overlayfs,
        dev_fuse,
        storage_filesystem,
        lsm,
        podman_functional,
        buildah_functional,
        skopeo_available,
        gpu,
        gui_display,
        usb_hardware,
    }
}

pub fn evaluate_linux_platform(raw: &RawLinuxPlatformProbe) -> LinuxPlatformReport {
    let os_release = parse_os_release(&raw.os_release_raw);
    let family = classify_distro_family(&os_release, raw.android_or_chromeos_marker.as_deref());
    let pkg_mgrs = select_verified_package_managers(family, &raw.available_package_bins);
    let pkg_mgr = pkg_mgrs
        .first()
        .copied()
        .unwrap_or(PackageManagerKind::Unknown);
    let arch = CanonicalArch::parse(&raw.machine_arch);
    let pkg_arch_canon = raw
        .package_arch
        .as_deref()
        .map(|p| CanonicalArch::parse(p).canonical_id().to_string());
    let capabilities = build_runtime_capabilities(raw);

    let mut missing = Vec::new();
    let mut hints = Vec::new();

    if family == LinuxDistroFamily::UnsupportedEmbedded {
        let marker = raw
            .android_or_chromeos_marker
            .as_deref()
            .unwrap_or(&os_release.pretty_name);
        missing.push(format!(
            "Unsupported embedded/mobile Linux environment detected ({marker})."
        ));
        hints.push(
            "Run Cuprum on a validated desktop/server Linux distribution or Windows 11 + WSL2."
                .to_string(),
        );
    }

    if !arch.is_supported() {
        missing.push(format!(
            "Unsupported CPU architecture `{}`.",
            raw.machine_arch
        ));
    }

    let k = &raw.kernel;
    if raw.host_kind != "windows_host" {
        if !k.podman_available {
            missing.push("podman CLI not installed or unavailable".to_string());
            hints.push(match pkg_mgr {
                PackageManagerKind::Apt => {
                    "Install Podman stack: sudo apt-get install -y podman buildah skopeo uidmap fuse-overlayfs".to_string()
                }
                PackageManagerKind::Dnf => {
                    "Install Podman stack: sudo dnf install -y podman buildah skopeo shadow-utils fuse-overlayfs".to_string()
                }
                PackageManagerKind::Pacman => {
                    "Install Podman stack: sudo pacman -S --needed podman buildah skopeo fuse-overlayfs shadow".to_string()
                }
                PackageManagerKind::Zypper => {
                    "Install Podman stack: sudo zypper install -y podman buildah skopeo fuse-overlayfs shadow".to_string()
                }
                PackageManagerKind::Apk => {
                    "Install Podman stack: sudo apk add podman buildah skopeo fuse-overlayfs shadow-uidmap".to_string()
                }
                PackageManagerKind::Emerge => {
                    "Install Podman stack via Portage: emerge app-containers/podman app-containers/buildah app-containers/skopeo".to_string()
                }
                PackageManagerKind::Xbps => {
                    "Install Podman stack: sudo xbps-install -Sy podman buildah skopeo fuse-overlayfs".to_string()
                }
                PackageManagerKind::Nix => {
                    "Install Podman stack via Nix profile (`podman`, `buildah`, `skopeo`).".to_string()
                }
                PackageManagerKind::Unknown => {
                    "Install rootless Podman, Buildah, Skopeo, uidmap, and fuse-overlayfs using the host distribution package manager.".to_string()
                }
            });
        }
        if !k.buildah_available {
            missing.push("buildah CLI not installed or unavailable".to_string());
        } else if !k.buildah_functional_ok {
            missing.push(
                "buildah functional runtime probe failed (`buildah unshare id` / `buildah info`)"
                    .to_string(),
            );
        }
        if k.user_namespaces_enabled == Some(false) {
            missing.push("Linux user namespaces disabled (unprivileged_userns_clone=0 or max_user_namespaces=0)".to_string());
            hints.push("Enable unprivileged user namespaces (sysctl kernel.unprivileged_userns_clone=1 / user.max_user_namespaces>0).".to_string());
        }
        if k.mount_namespace_supported == Some(false) {
            missing.push("Kernel mount namespaces unavailable".to_string());
        }
        if k.pid_namespace_supported == Some(false) {
            missing.push("Kernel PID namespaces unavailable".to_string());
        }
        if k.ipc_namespace_supported == Some(false) {
            missing.push("Kernel IPC namespaces unavailable".to_string());
        }
        if !k.uid_gid_mapping_ok {
            missing.push("Process lacks valid /proc/self/uid_map or gid_map".to_string());
        }
        if !k.subuid_configured || !k.subgid_configured {
            missing.push(
                "Missing /etc/subuid or /etc/subgid rootless UID/GID ranges for active user"
                    .to_string(),
            );
            hints.push(
                "Configure subordinate IDs with `usermod --add-subuids 100000-165535 --add-subgids 100000-165535 <user>`."
                    .to_string(),
            );
        }
        if k.cgroup_version.is_none() {
            missing.push("No cgroups filesystem mounted (/sys/fs/cgroup)".to_string());
        } else if k.cgroup_version.as_deref() == Some("v2") && !k.cgroup_delegation_ok {
            hints.push(
                "cgroups v2 rootless delegation absent; resource limits in rootless containers may use best-effort fallback."
                    .to_string(),
            );
        }
        if k.seccomp_supported == Some(false) {
            missing.push("Kernel seccomp filtering disabled".to_string());
        }
        if k.netns_supported == Some(false) {
            missing.push("Kernel network namespaces unavailable".to_string());
        }
        let fuse_usable = k.fuse_overlayfs_available && k.dev_fuse_accessible;
        if k.overlayfs_supported == Some(false) && !fuse_usable {
            missing.push(
                "Neither kernel overlayfs nor usable fuse-overlayfs (/dev/fuse) is available"
                    .to_string(),
            );
            hints.push(
                "Load `overlay` kernel module or install `fuse-overlayfs` with `/dev/fuse` access."
                    .to_string(),
            );
        }
        if !k.storage_fs_compatible {
            missing.push(format!(
                "Container graphroot filesystem `{}` does not safely support rootless overlay storage.",
                k.storage_fs_type.as_deref().unwrap_or("unknown")
            ));
            hints.push(
                "Place Podman graphroot on a native Linux filesystem (ext4/xfs/btrfs/tmpfs), not Windows drvfs/9p."
                    .to_string(),
            );
        }
        if let Some(lsm) = k.lsm_mode.as_deref() {
            if lsm == "selinux:enforcing" {
                hints.push("SELinux is enforcing; ensure container volumes use `:Z` relabeling or container-selinux policy.".to_string());
            } else if lsm == "apparmor" && k.podman_available && !k.rootless_podman_ok {
                hints.push("AppArmor enabled and rootless Podman failed; check `kernel.apparmor_restrict_unprivileged_userns` sysctl.".to_string());
            }
        }
        if k.podman_available && !k.rootless_podman_ok {
            missing.push("Rootless Podman execution failed (`podman unshare id`)".to_string());
        }
    } else if !k.podman_available {
        missing.push("No compatible WSL2 Linux runtime with rootless Podman detected".to_string());
        hints.push(
            "Run `installer/windows/Install-Cuprum.ps1` or install Podman/Buildah inside an active WSL2 Linux distribution."
                .to_string(),
        );
    }

    let general_ok = missing.is_empty() && family != LinuxDistroFamily::UnsupportedEmbedded;
    let hw_ok = general_ok && (k.usb_bus_present || k.gui_display_available || k.gpu_present);

    let ver_str = os_release.version_id.as_deref().unwrap_or("");
    let is_tier1 = general_ok
        && raw.tier1_tested_matrix.iter().any(|(did, dv, da)| {
            did == &os_release.id
                && (dv == "*" || ver_str == dv || ver_str.starts_with(&format!("{dv}.")))
                && da == arch.canonical_id()
        });

    let (tier, tier_label, tier_reason) = if !general_ok {
        (
            PlatformSupportTier::Tier3UnsupportedOrBlocked,
            "Tier 3 — Unsupported or blocked".to_string(),
            format!(
                "Blocked due to missing/unsupported capabilities: {}",
                missing.join("; ")
            ),
        )
    } else if is_tier1 {
        (
            PlatformSupportTier::Tier1Tested,
            "Tier 1 — Tested".to_string(),
            format!(
                "{} {} on {} passed full runtime, container, and test verification.",
                os_release.pretty_name,
                ver_str,
                arch.canonical_id()
            ),
        )
    } else {
        (
            PlatformSupportTier::Tier2CapabilityCompatible,
            "Tier 2 — Capability compatible".to_string(),
            format!(
                "{} ({}) on {} satisfies all required kernel, libc ({}), and rootless Podman/Buildah capabilities, though full native CI matrix has not yet executed on this distro.",
                os_release.pretty_name,
                pkg_mgr_label(pkg_mgr),
                arch.canonical_id(),
                raw.libc.kind
            ),
        )
    };

    LinuxPlatformReport {
        host_kind: raw.host_kind.clone(),
        is_wsl2: raw.is_wsl2,
        wsl_distro_name: raw.wsl_distro_name.clone(),
        os_release,
        family,
        architecture: arch.canonical_id().to_string(),
        package_architecture: pkg_arch_canon,
        libc: raw.libc.clone(),
        init_system: raw.init_system,
        package_manager: pkg_mgr,
        package_managers: pkg_mgrs,
        available_package_bins: raw.available_package_bins.clone(),
        cpu_capabilities: raw.cpu_capabilities.clone(),
        kernel: raw.kernel.clone(),
        capabilities,
        tier,
        tier_label,
        supported_for_general_containers: general_ok,
        supported_for_hardware_workloads: hw_ok,
        missing_capabilities: missing,
        remediation_hints: hints,
        tier_reason,
    }
}

pub fn pkg_mgr_label(pm: PackageManagerKind) -> &'static str {
    match pm {
        PackageManagerKind::Apt => "apt",
        PackageManagerKind::Dnf => "dnf",
        PackageManagerKind::Pacman => "pacman",
        PackageManagerKind::Zypper => "zypper",
        PackageManagerKind::Apk => "apk",
        PackageManagerKind::Emerge => "emerge",
        PackageManagerKind::Xbps => "xbps",
        PackageManagerKind::Nix => "nix",
        PackageManagerKind::Unknown => "unknown",
    }
}

fn bin_exists(name: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path_var).any(|dir| {
        let p = dir.join(name);
        p.is_file()
    })
}

fn validate_id_map_text(contents: &str) -> bool {
    contents.lines().any(|line| {
        let mut parts = line.split_whitespace();
        let (Some(a), Some(b), Some(len), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return false;
        };
        a.parse::<u64>().is_ok()
            && b.parse::<u64>().is_ok()
            && len.parse::<u64>().is_ok_and(|n| n > 0)
    })
}

fn match_subid_entry(contents: &str, username: &str, uid_str: &str) -> bool {
    contents.lines().map(str::trim).any(|l| {
        if l.is_empty() || l.starts_with('#') {
            return false;
        }
        let mut cols = l.split(':');
        let (Some(owner), Some(start), Some(count)) = (cols.next(), cols.next(), cols.next())
        else {
            return false;
        };
        let owner_matches = (!username.is_empty() && owner == username)
            || (!uid_str.is_empty() && owner == uid_str);
        owner_matches
            && start.trim().parse::<u64>().is_ok()
            && count.trim().parse::<u64>().is_ok_and(|c| c > 0)
    })
}

fn check_subid(path: &str) -> bool {
    let user = std::env::var("USER")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| super::probe_command_version("id", &["-un"]))
        .unwrap_or_default();
    let uid = super::probe_command_version("id", &["-u"]).unwrap_or_default();
    std::fs::read_to_string(path)
        .ok()
        .is_some_and(|s| match_subid_entry(&s, &user, &uid))
}

fn parse_seccomp_from_status(
    status_text: &str,
    podman_seccomp_enabled: Option<bool>,
) -> (Option<bool>, Option<u8>) {
    let mode = status_text.lines().find_map(|l| {
        l.strip_prefix("Seccomp:")
            .and_then(|rest| rest.trim().parse::<u8>().ok())
    });
    match (mode, podman_seccomp_enabled) {
        (None, _) => (Some(false), None),
        (Some(0), Some(false)) => (Some(false), Some(0)),
        (Some(m), _) => (Some(true), Some(m)),
    }
}

fn detect_ns_symlink(ns: &str) -> Option<bool> {
    let p = PathBuf::from(format!("/proc/self/ns/{ns}"));
    match std::fs::read_link(&p) {
        Ok(target) if !target.as_os_str().is_empty() => Some(true),
        Ok(_) => Some(false),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(false),
        Err(_) => None,
    }
}

fn detect_dev_fuse_local() -> bool {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/fuse")
        .is_ok()
}

fn detect_init_system_local() -> InitSystemKind {
    if Path::new("/run/systemd/system").exists() {
        return InitSystemKind::Systemd;
    }
    if Path::new("/run/openrc").exists() {
        return InitSystemKind::OpenRc;
    }
    if let Ok(comm) = std::fs::read_to_string("/proc/1/comm") {
        let c = comm.trim().to_ascii_lowercase();
        if c == "systemd" {
            return InitSystemKind::Systemd;
        }
        if c == "openrc-init" || c == "openrc" {
            return InitSystemKind::OpenRc;
        }
        if c == "runit" || c == "runit-init" {
            return InitSystemKind::Runit;
        }
        if c.starts_with("s6-") {
            return InitSystemKind::S6;
        }
        if c == "init" {
            return InitSystemKind::SysVInit;
        }
        if c == "catatonit" || c == "tini" || c == "podman" || c == "sh" || c == "bash" {
            return InitSystemKind::ContainerPid1;
        }
    }
    InitSystemKind::Unknown
}

pub(crate) fn detect_libc_local() -> LibcInfo {
    if let Some(out) = super::run_output_with_timeout("ldd", &["--version"], 3000) {
        let combined = format!(
            "{}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        if let Some(info) = parse_ldd_version_output(&combined) {
            return info;
        }
    }
    if let Some(ver) = super::probe_command_version("getconf", &["GNU_LIBC_VERSION"]) {
        return LibcInfo {
            kind: "glibc".to_string(),
            version: ver.split_whitespace().last().map(ToString::to_string),
            detection_method: "getconf:GNU_LIBC_VERSION".to_string(),
        };
    }
    if let Ok(entries) = std::fs::read_dir("/lib") {
        for ent in entries.flatten() {
            if let Some(name) = ent.file_name().to_str() {
                if name.starts_with("ld-musl-") {
                    return LibcInfo {
                        kind: "musl".to_string(),
                        version: None,
                        detection_method: format!("/lib/{name}"),
                    };
                }
            }
        }
    }
    LibcInfo {
        kind: "unknown".to_string(),
        version: None,
        detection_method: "unavailable".to_string(),
    }
}

fn detect_lsm_local() -> Option<String> {
    if let Ok(aa) = std::fs::read_to_string("/sys/module/apparmor/parameters/enabled") {
        if aa.trim().eq_ignore_ascii_case("Y") {
            return Some("apparmor".to_string());
        }
    }
    if let Some(out) = super::probe_command_version("getenforce", &[]) {
        return Some(format!("selinux:{}", out.trim().to_ascii_lowercase()));
    }
    if Path::new("/sys/fs/selinux").exists() {
        return Some("selinux".to_string());
    }
    Some("none".to_string())
}

fn detect_package_arch_local(family: LinuxDistroFamily, machine_arch: &str) -> Option<String> {
    match family {
        LinuxDistroFamily::DebianLike | LinuxDistroFamily::RaspberryPiOs => {
            super::probe_command_version("dpkg", &["--print-architecture"])
        }
        LinuxDistroFamily::RhelFedora | LinuxDistroFamily::SuseLike => {
            super::probe_command_version("rpm", &["--eval", "%{_arch}"])
        }
        LinuxDistroFamily::AlpineMusl => super::probe_command_version("apk", &["--print-arch"]),
        LinuxDistroFamily::ArchLike | LinuxDistroFamily::Gentoo => Some(machine_arch.to_string()),
        _ => super::probe_command_version("dpkg", &["--print-architecture"])
            .or_else(|| super::probe_command_version("rpm", &["--eval", "%{_arch}"])),
    }
}

/// Probes the live host or WSL2 guest across distribution, libc, init, package manager, and kernel capabilities.
pub fn discover_linux_platform(
    preferred_wsl_distro: Option<&str>,
    _podman_available_hint: bool,
    _buildah_available_hint: bool,
    _skopeo_available_hint: bool,
    cpu_caps: &[String],
) -> LinuxPlatformReport {
    if cfg!(windows) {
        if let Some(distro) = preferred_wsl_distro {
            if let Some(out) = super::run_output_with_timeout(
                "wsl.exe",
                &[
                    "-d",
                    distro,
                    "--",
                    "sh",
                    "-c",
                    concat!(
                        "cat /etc/os-release 2>/dev/null; echo '__CUPRUM_SEP__'; ",
                        "for b in apt-get dpkg-query apt-cache dnf dnf5 microdnf yum pacman zypper apk emerge equery qlist xbps-install xbps-query nix podman buildah skopeo fuse-overlayfs; do command -v \"$b\" >/dev/null 2>&1 && echo \"$b\"; done; ",
                        "echo '__CUPRUM_SEP__'; ",
                        "U_NAME=$(id -un 2>/dev/null); U_ID=$(id -u 2>/dev/null); ",
                        "SUBU=$(awk -F: -v u=\"$U_NAME\" -v i=\"$U_ID\" '($1==u || $1==i) && ($3+0)>0 {print \"1\"; exit}' /etc/subuid 2>/dev/null); ",
                        "SUBG=$(awk -F: -v u=\"$U_NAME\" -v i=\"$U_ID\" '($1==u || $1==i) && ($3+0)>0 {print \"1\"; exit}' /etc/subgid 2>/dev/null); ",
                        "UIDM=$(awk 'NF==3 && ($3+0)>0 {print \"1\"; exit}' /proc/self/uid_map 2>/dev/null); ",
                        "GIDM=$(awk 'NF==3 && ($3+0)>0 {print \"1\"; exit}' /proc/self/gid_map 2>/dev/null); ",
                        "UNS=$(cat /proc/sys/kernel/unprivileged_userns_clone 2>/dev/null || awk '{print ($1+0>0)?\"1\":\"0\"}' /proc/sys/user/max_user_namespaces 2>/dev/null); ",
                        "SECC=$(awk '/^Seccomp:/{print $2; exit}' /proc/self/status 2>/dev/null); ",
                        "CGC=$(cat /sys/fs/cgroup/cgroup.controllers 2>/dev/null); ",
                        "CGR=$(awk -F: '{print $3; exit}' /proc/self/cgroup 2>/dev/null); ",
                        "CGD=$(test -n \"$CGR\" && cat \"/sys/fs/cgroup${CGR}/cgroup.controllers\" 2>/dev/null); ",
                        "OV=$(grep -qw overlay /proc/filesystems 2>/dev/null && echo 1 || echo 0); ",
                        "FUSE=$(test -r /dev/fuse && test -w /dev/fuse && echo 1 || echo 0); ",
                        "FST=$(stat -f -c %T /var/tmp 2>/dev/null); ",
                        "LSM='none'; test \"$(cat /sys/module/apparmor/parameters/enabled 2>/dev/null)\" = 'Y' && LSM='apparmor'; ",
                        "if command -v getenforce >/dev/null 2>&1; then LSM=\"selinux:$(getenforce 2>/dev/null | tr 'A-Z' 'a-z')\"; elif test -d /sys/fs/selinux; then LSM='selinux'; fi; ",
                        "LDD=$(ldd --version 2>&1 | head -n 2 | tr '\\n' ' '); ",
                        "MUSL=$(ls /lib/ld-musl-* 2>/dev/null | head -n 1); ",
                        "PODU=$(podman unshare id >/dev/null 2>&1 && echo 1 || echo 0); ",
                        "BUIL=$(buildah unshare id >/dev/null 2>&1 && echo 1 || echo 0); ",
                        "GPU=$( (test -e /dev/nvidia0 || test -e /dev/dri/renderD128) && echo 1 || echo 0); ",
                        "GUI=$( (test -n \"$DISPLAY\" || test -n \"$WAYLAND_DISPLAY\" || test -S /mnt/wslg/.X11-unix/X0 || test -S /mnt/wslg/runtime-dir/wayland-0) && echo 1 || echo 0); ",
                        "USB=$(test -d /dev/bus/usb && echo 1 || echo 0); ",
                        "PARCH=$(dpkg --print-architecture 2>/dev/null || rpm --eval '%{_arch}' 2>/dev/null || apk --print-arch 2>/dev/null || uname -m); ",
                        "INIT=$(if test -d /run/systemd/system; then echo systemd; elif test -d /run/openrc; then echo openrc; else cat /proc/1/comm 2>/dev/null; fi); ",
                        "printf 'KNAME=%s\\nARCH=%s\\nKREL=%s\\nKVER=%s\\nPARCH=%s\\nINIT=%s\\nUSERNS=%s\\nUIDM=%s\\nGIDM=%s\\nSUBU=%s\\nSUBG=%s\\nCGVER=%s\\nCGCTRL=%s\\nCGDEL=%s\\nSECC=%s\\nNETNS=%s\\nMNTNS=%s\\nPIDNS=%s\\nIPCNS=%s\\nOV=%s\\nFUSE=%s\\nFST=%s\\nLSM=%s\\nLDD=%s\\nMUSL=%s\\nPODU=%s\\nBUIL=%s\\nGPU=%s\\nGUI=%s\\nUSB=%s\\n' ",
                        "\"$(uname -s)\" \"$(uname -m)\" \"$(uname -r)\" \"$(uname -v)\" \"$PARCH\" \"$INIT\" \"$UNS\" \"$UIDM\" \"$GIDM\" \"$SUBU\" \"$SUBG\" ",
                        "\"$(test -d /sys/fs/cgroup && (test -f /sys/fs/cgroup/cgroup.controllers && echo v2 || echo v1))\" ",
                        "\"$CGC\" \"$CGD\" \"$SECC\" \"$(readlink /proc/self/ns/net 2>/dev/null)\" \"$(readlink /proc/self/ns/mnt 2>/dev/null)\" \"$(readlink /proc/self/ns/pid 2>/dev/null)\" \"$(readlink /proc/self/ns/ipc 2>/dev/null)\" ",
                        "\"$OV\" \"$FUSE\" \"$FST\" \"$LSM\" \"$LDD\" \"$MUSL\" \"$PODU\" \"$BUIL\" \"$GPU\" \"$GUI\" \"$USB\""
                    ),
                ],
                15000,
            ) {
                if out.status.success() {
                    let text = String::from_utf8_lossy(&out.stdout);
                    let mut sections = text.split("__CUPRUM_SEP__");
                    let os_raw = sections.next().unwrap_or("").to_string();
                    let bins_raw = sections.next().unwrap_or("");
                    let meta_raw = sections.next().unwrap_or("");
                    let available_bins: Vec<String> = bins_raw
                        .lines()
                        .map(|l| l.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect();
                    let mut kv = std::collections::HashMap::<String, String>::new();
                    for line in meta_raw.lines() {
                        if let Some((k, v)) = line.split_once('=') {
                            kv.insert(k.trim().to_string(), v.trim().to_string());
                        }
                    }
                    if !kv.is_empty() {
                        let get_s = |k: &str| -> Option<String> {
                            kv.get(k).filter(|s| !s.is_empty()).cloned()
                        };
                        let m_arch = get_s("ARCH").unwrap_or_else(|| "unknown".to_string());
                        let p_arch = get_s("PARCH");
                        let init_k = match get_s("INIT").as_deref() {
                            Some("systemd") => InitSystemKind::Systemd,
                            Some("openrc") | Some("openrc-init") => InitSystemKind::OpenRc,
                            Some("runit") | Some("runit-init") => InitSystemKind::Runit,
                            Some("init") => InitSystemKind::SysVInit,
                            Some(c) if c.starts_with("s6-") => InitSystemKind::S6,
                            Some("catatonit" | "tini" | "podman" | "sh" | "bash") => {
                                InitSystemKind::ContainerPid1
                            }
                            _ => InitSystemKind::Unknown,
                        };
                        let ldd_out = get_s("LDD").unwrap_or_default();
                        let musl_lib = get_s("MUSL");
                        let libc = if let Some(parsed) = parse_ldd_version_output(&ldd_out) {
                            parsed
                        } else if let Some(lib_path) = musl_lib {
                            LibcInfo {
                                kind: "musl".to_string(),
                                version: None,
                                detection_method: lib_path,
                            }
                        } else {
                            LibcInfo {
                                kind: "unknown".to_string(),
                                version: None,
                                detection_method: "wsl_probe_inconclusive".to_string(),
                            }
                        };
                        let cg_ver = get_s("CGVER");
                        let cg_ctrls: Vec<String> = get_s("CGCTRL")
                            .map(|s| s.split_whitespace().map(ToString::to_string).collect())
                            .unwrap_or_default();
                        let cg_del_ok = get_s("CGDEL").is_some_and(|s| !s.is_empty());
                        let seccomp_mode = get_s("SECC").and_then(|v| v.parse::<u8>().ok());
                        let seccomp_sup = seccomp_mode.map(|_| true);
                        let fs_type = get_s("FST");
                        let has_pod = available_bins.iter().any(|b| b == "podman");
                        let has_bui = available_bins.iter().any(|b| b == "buildah");
                        let has_sko = available_bins.iter().any(|b| b == "skopeo");
                        let has_fo = available_bins.iter().any(|b| b == "fuse-overlayfs");

                        let raw = RawLinuxPlatformProbe {
                            host_kind: "wsl2_linux".to_string(),
                            is_wsl2: true,
                            wsl_distro_name: Some(distro.to_string()),
                            os_release_raw: os_raw,
                            android_or_chromeos_marker: None,
                            machine_arch: m_arch,
                            package_arch: p_arch,
                            cpu_capabilities: cpu_caps.to_vec(),
                            available_package_bins: available_bins,
                            libc,
                            init_system: init_k,
                            kernel: KernelCapabilities {
                                kernel_name: get_s("KNAME").unwrap_or_else(|| "Linux".to_string()),
                                kernel_release: get_s("KREL"),
                                kernel_version: get_s("KVER"),
                                user_namespaces_enabled: get_s("USERNS").map(|v| v != "0"),
                                mount_namespace_supported: Some(get_s("MNTNS").is_some()),
                                pid_namespace_supported: Some(get_s("PIDNS").is_some()),
                                ipc_namespace_supported: Some(get_s("IPCNS").is_some()),
                                uid_gid_mapping_ok: get_s("UIDM").as_deref() == Some("1")
                                    && get_s("GIDM").as_deref() == Some("1"),
                                subuid_configured: get_s("SUBU").as_deref() == Some("1"),
                                subgid_configured: get_s("SUBG").as_deref() == Some("1"),
                                cgroup_version: cg_ver,
                                cgroup_controllers: cg_ctrls,
                                cgroup_delegation_ok: cg_del_ok,
                                seccomp_supported: seccomp_sup,
                                seccomp_mode,
                                netns_supported: Some(get_s("NETNS").is_some()),
                                overlayfs_supported: get_s("OV").map(|v| v == "1"),
                                fuse_overlayfs_available: has_fo,
                                dev_fuse_accessible: get_s("FUSE").as_deref() == Some("1"),
                                storage_fs_type: fs_type.clone(),
                                storage_fs_compatible: fs_type
                                    .as_deref()
                                    .is_some_and(|t| !matches!(t, "9p" | "drvfs")),
                                lsm_mode: get_s("LSM"),
                                podman_available: has_pod,
                                buildah_available: has_bui,
                                skopeo_available: has_sko,
                                rootless_podman_ok: has_pod && get_s("PODU").as_deref() == Some("1"),
                                buildah_functional_ok: has_bui && get_s("BUIL").as_deref() == Some("1"),
                                gpu_present: get_s("GPU").as_deref() == Some("1"),
                                gui_display_available: get_s("GUI").as_deref() == Some("1"),
                                usb_bus_present: get_s("USB").as_deref() == Some("1"),
                            },
                            tier1_tested_matrix: default_tier1_tested_matrix(),
                        };
                        return evaluate_linux_platform(&raw);
                    }
                }
            }
        }
        return evaluate_linux_platform(&RawLinuxPlatformProbe {
            host_kind: "windows_host".to_string(),
            is_wsl2: false,
            wsl_distro_name: None,
            os_release_raw: String::new(),
            android_or_chromeos_marker: None,
            machine_arch: std::env::consts::ARCH.to_string(),
            package_arch: None,
            cpu_capabilities: cpu_caps.to_vec(),
            available_package_bins: Vec::new(),
            libc: LibcInfo {
                kind: "unknown".to_string(),
                version: None,
                detection_method: "windows_host".to_string(),
            },
            init_system: InitSystemKind::Unknown,
            kernel: KernelCapabilities {
                kernel_name: "Windows".to_string(),
                gui_display_available: false,
                ..KernelCapabilities::default()
            },
            tier1_tested_matrix: default_tier1_tested_matrix(),
        });
    }

    // Native Linux / in-WSL Linux probe
    let os_raw = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    let os_rel = parse_os_release(&os_raw);
    let android_marker =
        if Path::new("/system/build.prop").exists() || std::env::var_os("ANDROID_ROOT").is_some() {
            Some("android_environment".to_string())
        } else if Path::new("/etc/lsb-release")
            .exists()
            .then(|| std::fs::read_to_string("/etc/lsb-release").ok())
            .flatten()
            .is_some_and(|s| s.contains("CHROMEOS_RELEASE"))
        {
            Some("chromeos_environment".to_string())
        } else {
            None
        };

    let fam = classify_distro_family(&os_rel, android_marker.as_deref());
    let machine_arch = super::probe_command_version("uname", &["-m"])
        .unwrap_or_else(|| std::env::consts::ARCH.to_string());
    let pkg_arch = detect_package_arch_local(fam, &machine_arch);
    let mut bins = Vec::new();
    for b in [
        "apt-get",
        "dpkg-query",
        "apt-cache",
        "dnf",
        "dnf5",
        "microdnf",
        "yum",
        "pacman",
        "zypper",
        "apk",
        "emerge",
        "equery",
        "qlist",
        "xbps-install",
        "xbps-query",
        "nix",
    ] {
        if bin_exists(b) {
            bins.push(b.to_string());
        }
    }

    let userns_enabled =
        if let Ok(v) = std::fs::read_to_string("/proc/sys/kernel/unprivileged_userns_clone") {
            Some(v.trim() != "0")
        } else if let Ok(v) = std::fs::read_to_string("/proc/sys/user/max_user_namespaces") {
            Some(v.trim().parse::<u64>().unwrap_or(1) > 0)
        } else {
            detect_ns_symlink("user")
        };
    let uid_gid_ok = std::fs::read_to_string("/proc/self/uid_map")
        .ok()
        .is_some_and(|s| validate_id_map_text(&s))
        && std::fs::read_to_string("/proc/self/gid_map")
            .ok()
            .is_some_and(|s| validate_id_map_text(&s));
    let subu = check_subid("/etc/subuid");
    let subg = check_subid("/etc/subgid");

    let (cg_ver, cg_ctrls) =
        if let Ok(c) = std::fs::read_to_string("/sys/fs/cgroup/cgroup.controllers") {
            (
                Some("v2".to_string()),
                c.split_whitespace().map(ToString::to_string).collect(),
            )
        } else if Path::new("/sys/fs/cgroup/memory").exists() {
            (Some("v1".to_string()), vec!["memory".to_string()])
        } else {
            (None, Vec::new())
        };
    let cg_delegation_ok = cg_ver.as_deref() == Some("v2")
        && std::fs::read_to_string("/proc/self/cgroup")
            .ok()
            .and_then(|c| {
                c.lines().find_map(|l| {
                    let rel = l.split(':').nth(2)?;
                    let ctrl_path =
                        PathBuf::from(format!("/sys/fs/cgroup{rel}/cgroup.controllers"));
                    std::fs::read_to_string(ctrl_path).ok()
                })
            })
            .is_some_and(|ctrls| !ctrls.trim().is_empty());

    let pod_present = bin_exists("podman");
    let bui_present = bin_exists("buildah");
    let sko_present = bin_exists("skopeo");

    let podman_seccomp = if pod_present {
        super::run_output_with_timeout(
            "podman",
            &["info", "--format", "{{.Host.Security.SECCOMPEnabled}}"],
            5000,
        )
        .and_then(|o| {
            o.status.success().then(|| {
                String::from_utf8_lossy(&o.stdout)
                    .trim()
                    .eq_ignore_ascii_case("true")
            })
        })
    } else {
        None
    };

    let (seccomp, seccomp_mode) = std::fs::read_to_string("/proc/self/status")
        .ok()
        .map(|st| parse_seccomp_from_status(&st, podman_seccomp))
        .unwrap_or((None, None));
    let netns = detect_ns_symlink("net");
    let mntns = detect_ns_symlink("mnt");
    let pidns = detect_ns_symlink("pid");
    let ipcns = detect_ns_symlink("ipc");
    let overlay_fs = std::fs::read_to_string("/proc/filesystems")
        .ok()
        .map(|s| s.lines().any(|l| l.trim_end().ends_with("overlay")));
    let fuse_ov = bin_exists("fuse-overlayfs") || Path::new("/usr/bin/fuse-overlayfs").exists();
    let dev_fuse = detect_dev_fuse_local();
    let rootless_ok = pod_present
        && super::run_output_with_timeout("podman", &["unshare", "id"], 5000)
            .is_some_and(|o| o.status.success());
    let buildah_ok = bui_present
        && super::run_output_with_timeout("buildah", &["unshare", "id"], 5000)
            .is_some_and(|o| o.status.success());

    let fs_type = super::probe_command_version("stat", &["-f", "-c", "%T", "/var/tmp"]);
    let is_wsl2 = std::env::var_os("WSL_DISTRO_NAME").is_some()
        || std::fs::read_to_string("/proc/version")
            .ok()
            .is_some_and(|v| v.to_ascii_lowercase().contains("microsoft"));

    let raw = RawLinuxPlatformProbe {
        host_kind: if is_wsl2 {
            "wsl2_linux".to_string()
        } else {
            "native_linux".to_string()
        },
        is_wsl2,
        wsl_distro_name: std::env::var("WSL_DISTRO_NAME").ok(),
        os_release_raw: os_raw,
        android_or_chromeos_marker: android_marker,
        machine_arch,
        package_arch: pkg_arch,
        cpu_capabilities: cpu_caps.to_vec(),
        available_package_bins: bins,
        libc: detect_libc_local(),
        init_system: detect_init_system_local(),
        kernel: KernelCapabilities {
            kernel_name: super::probe_command_version("uname", &["-s"])
                .unwrap_or_else(|| "Linux".to_string()),
            kernel_release: super::probe_command_version("uname", &["-r"]),
            kernel_version: super::probe_command_version("uname", &["-v"]),
            user_namespaces_enabled: userns_enabled,
            mount_namespace_supported: mntns,
            pid_namespace_supported: pidns,
            ipc_namespace_supported: ipcns,
            uid_gid_mapping_ok: uid_gid_ok,
            subuid_configured: subu,
            subgid_configured: subg,
            cgroup_version: cg_ver,
            cgroup_controllers: cg_ctrls,
            cgroup_delegation_ok: cg_delegation_ok,
            seccomp_supported: seccomp,
            seccomp_mode,
            netns_supported: netns,
            overlayfs_supported: overlay_fs,
            fuse_overlayfs_available: fuse_ov,
            dev_fuse_accessible: dev_fuse,
            storage_fs_type: fs_type.clone(),
            storage_fs_compatible: fs_type
                .as_deref()
                .is_some_and(|t| !matches!(t, "9p" | "drvfs")),
            lsm_mode: detect_lsm_local(),
            podman_available: pod_present,
            buildah_available: bui_present,
            skopeo_available: sko_present,
            rootless_podman_ok: rootless_ok,
            buildah_functional_ok: buildah_ok,
            gpu_present: Path::new("/dev/nvidia0").exists()
                || Path::new("/dev/dri/renderD128").exists(),
            gui_display_available: std::env::var_os("DISPLAY").is_some()
                || std::env::var_os("WAYLAND_DISPLAY").is_some()
                || Path::new("/mnt/wslg/.X11-unix/X0").exists()
                || Path::new("/mnt/wslg/runtime-dir/wayland-0").exists(),
            usb_bus_present: Path::new("/dev/bus/usb").exists(),
        },
        tier1_tested_matrix: default_tier1_tested_matrix(),
    };
    evaluate_linux_platform(&raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok_kernel() -> KernelCapabilities {
        KernelCapabilities {
            kernel_name: "Linux".into(),
            kernel_release: Some("6.12.0".into()),
            kernel_version: None,
            user_namespaces_enabled: Some(true),
            mount_namespace_supported: Some(true),
            pid_namespace_supported: Some(true),
            ipc_namespace_supported: Some(true),
            uid_gid_mapping_ok: true,
            subuid_configured: true,
            subgid_configured: true,
            cgroup_version: Some("v2".into()),
            cgroup_controllers: vec!["cpu".into(), "memory".into()],
            cgroup_delegation_ok: true,
            seccomp_supported: Some(true),
            seccomp_mode: Some(0),
            netns_supported: Some(true),
            overlayfs_supported: Some(true),
            fuse_overlayfs_available: true,
            dev_fuse_accessible: true,
            storage_fs_type: Some("ext4".into()),
            storage_fs_compatible: true,
            lsm_mode: Some("none".into()),
            podman_available: true,
            buildah_available: true,
            skopeo_available: true,
            rootless_podman_ok: true,
            buildah_functional_ok: true,
            gpu_present: false,
            gui_display_available: false,
            usb_bus_present: false,
        }
    }

    #[test]
    fn classifies_all_supported_families_pm_and_rejects_embedded() {
        let cases = [
            (
                "ID=debian\nVERSION_ID=\"13\"\n",
                LinuxDistroFamily::DebianLike,
                &["apt-get", "dpkg-query"][..],
                PackageManagerKind::Apt,
            ),
            (
                "ID=ubuntu\nID_LIKE=debian\nVERSION_ID=\"24.04\"\n",
                LinuxDistroFamily::DebianLike,
                &["apt-get", "dpkg-query"],
                PackageManagerKind::Apt,
            ),
            (
                "ID=linuxmint\nID_LIKE=\"ubuntu debian\"\n",
                LinuxDistroFamily::DebianLike,
                &["apt-get", "dpkg-query"],
                PackageManagerKind::Apt,
            ),
            (
                "ID=fedora\nVERSION_ID=41\n",
                LinuxDistroFamily::RhelFedora,
                &["dnf"],
                PackageManagerKind::Dnf,
            ),
            (
                "ID=rocky\nID_LIKE=\"rhel centos fedora\"\nVERSION_ID=\"9.5\"\n",
                LinuxDistroFamily::RhelFedora,
                &["dnf", "apt-get"],
                PackageManagerKind::Dnf,
            ),
            (
                "ID=almalinux\nID_LIKE=\"rhel centos fedora\"\n",
                LinuxDistroFamily::RhelFedora,
                &["dnf"],
                PackageManagerKind::Dnf,
            ),
            (
                "ID=arch\n",
                LinuxDistroFamily::ArchLike,
                &["pacman"],
                PackageManagerKind::Pacman,
            ),
            (
                "ID=manjaro\nID_LIKE=arch\n",
                LinuxDistroFamily::ArchLike,
                &["pacman"],
                PackageManagerKind::Pacman,
            ),
            (
                "ID=\"opensuse-tumbleweed\"\nID_LIKE=\"opensuse suse\"\n",
                LinuxDistroFamily::SuseLike,
                &["zypper"],
                PackageManagerKind::Zypper,
            ),
            (
                "ID=alpine\nVERSION_ID=3.21.0\n",
                LinuxDistroFamily::AlpineMusl,
                &["apk"],
                PackageManagerKind::Apk,
            ),
            (
                "ID=gentoo\n",
                LinuxDistroFamily::Gentoo,
                &["emerge"],
                PackageManagerKind::Emerge,
            ),
            (
                "ID=raspbian\nID_LIKE=debian\n",
                LinuxDistroFamily::RaspberryPiOs,
                &["apt-get", "dpkg-query"],
                PackageManagerKind::Apt,
            ),
        ];

        for (raw_os, exp_fam, bins, exp_pm) in cases {
            let os = parse_os_release(raw_os);
            let fam = classify_distro_family(&os, None);
            assert_eq!(fam, exp_fam, "distro {}", os.id);
            let bin_vec: Vec<String> = bins.iter().map(|s| (*s).to_string()).collect();
            assert_eq!(select_verified_package_manager(fam, &bin_vec), exp_pm);
        }

        // Android / ChromeOS blocked as Tier 3
        let rep = evaluate_linux_platform(&RawLinuxPlatformProbe {
            host_kind: "native_linux".into(),
            is_wsl2: false,
            wsl_distro_name: None,
            os_release_raw: "ID=android\nPRETTY_NAME=\"Android 15\"\n".into(),
            android_or_chromeos_marker: Some("/system/build.prop".into()),
            machine_arch: "aarch64".into(),
            package_arch: None,
            cpu_capabilities: Vec::new(),
            available_package_bins: vec!["apt-get".into(), "dpkg-query".into()],
            libc: LibcInfo {
                kind: "bionic".into(),
                version: None,
                detection_method: "test".into(),
            },
            init_system: InitSystemKind::Unknown,
            kernel: ok_kernel(),
            tier1_tested_matrix: default_tier1_tested_matrix(),
        });
        assert_eq!(rep.tier, PlatformSupportTier::Tier3UnsupportedOrBlocked);
        assert_eq!(rep.package_manager, PackageManagerKind::Unknown);
    }

    #[test]
    fn evaluates_tiers_from_actual_kernel_capabilities_not_just_distro_name() {
        // Debian 13 amd64 with passing capabilities -> Tier 1
        let t1 = evaluate_linux_platform(&RawLinuxPlatformProbe {
            host_kind: "native_linux".into(),
            is_wsl2: false,
            wsl_distro_name: None,
            os_release_raw:
                "ID=debian\nVERSION_ID=\"13\"\nPRETTY_NAME=\"Debian GNU/Linux 13 (trixie)\"\n"
                    .into(),
            android_or_chromeos_marker: None,
            machine_arch: "x86_64".into(),
            package_arch: Some("amd64".into()),
            cpu_capabilities: vec!["avx2".into()],
            available_package_bins: vec!["apt-get".into(), "dpkg-query".into()],
            libc: LibcInfo {
                kind: "glibc".into(),
                version: Some("2.41".into()),
                detection_method: "ldd".into(),
            },
            init_system: InitSystemKind::Systemd,
            kernel: ok_kernel(),
            tier1_tested_matrix: default_tier1_tested_matrix(),
        });
        assert_eq!(t1.tier, PlatformSupportTier::Tier1Tested);

        // Fedora 41 with passing capabilities -> Tier 2 (honest capability-compatible, not Tier 1)
        let t2 = evaluate_linux_platform(&RawLinuxPlatformProbe {
            host_kind: "native_linux".into(),
            is_wsl2: false,
            wsl_distro_name: None,
            os_release_raw: "ID=fedora\nVERSION_ID=41\nPRETTY_NAME=\"Fedora Linux 41\"\n".into(),
            android_or_chromeos_marker: None,
            machine_arch: "x86_64".into(),
            package_arch: Some("x86_64".into()),
            cpu_capabilities: vec!["avx2".into()],
            available_package_bins: vec!["dnf".into()],
            libc: LibcInfo {
                kind: "glibc".into(),
                version: Some("2.40".into()),
                detection_method: "ldd".into(),
            },
            init_system: InitSystemKind::Systemd,
            kernel: ok_kernel(),
            tier1_tested_matrix: default_tier1_tested_matrix(),
        });
        assert_eq!(t2.tier, PlatformSupportTier::Tier2CapabilityCompatible);

        // Alpine without systemd -> still Tier 2 if OpenRC + kernel capabilities pass!
        let alpine_ok = evaluate_linux_platform(&RawLinuxPlatformProbe {
            host_kind: "native_linux".into(),
            is_wsl2: false,
            wsl_distro_name: None,
            os_release_raw: "ID=alpine\nVERSION_ID=3.21.0\nPRETTY_NAME=\"Alpine Linux 3.21\"\n"
                .into(),
            android_or_chromeos_marker: None,
            machine_arch: "aarch64".into(),
            package_arch: Some("aarch64".into()),
            cpu_capabilities: vec!["neon".into()],
            available_package_bins: vec!["apk".into()],
            libc: LibcInfo {
                kind: "musl".into(),
                version: Some("1.2.5".into()),
                detection_method: "ldd".into(),
            },
            init_system: InitSystemKind::OpenRc,
            kernel: ok_kernel(),
            tier1_tested_matrix: default_tier1_tested_matrix(),
        });
        assert_eq!(
            alpine_ok.tier,
            PlatformSupportTier::Tier2CapabilityCompatible
        );
        assert_eq!(alpine_ok.init_system, InitSystemKind::OpenRc);

        // Missing user namespaces or subuid blocks -> Tier 3
        let mut bad_k = ok_kernel();
        bad_k.user_namespaces_enabled = Some(false);
        let t3 = evaluate_linux_platform(&RawLinuxPlatformProbe {
            host_kind: "native_linux".into(),
            is_wsl2: false,
            wsl_distro_name: None,
            os_release_raw: "ID=debian\nVERSION_ID=\"13\"\n".into(),
            android_or_chromeos_marker: None,
            machine_arch: "x86_64".into(),
            package_arch: Some("amd64".into()),
            cpu_capabilities: Vec::new(),
            available_package_bins: vec!["apt-get".into(), "dpkg-query".into()],
            libc: LibcInfo {
                kind: "glibc".into(),
                version: Some("2.41".into()),
                detection_method: "ldd".into(),
            },
            init_system: InitSystemKind::Systemd,
            kernel: bad_k,
            tier1_tested_matrix: default_tier1_tested_matrix(),
        });
        assert_eq!(t3.tier, PlatformSupportTier::Tier3UnsupportedOrBlocked);
        assert!(t3
            .missing_capabilities
            .iter()
            .any(|m| m.contains("user namespaces")));
    }

    #[test]
    fn p0_runtime_capability_probes_validate_id_maps_subids_seccomp_fuse_and_lsm() {
        assert!(validate_id_map_text("0 1000 1\n1 100000 65536\n"));
        assert!(!validate_id_map_text("0 0 0\n"));
        assert!(!validate_id_map_text(""));

        let subid_text = "otheruser:100000:65536\ndevgenius:165536:65536\n";
        assert!(match_subid_entry(subid_text, "devgenius", "1000"));
        assert!(!match_subid_entry(subid_text, "missinguser", "1001"));
        assert!(!match_subid_entry(
            "devgenius:100000:0\n",
            "devgenius",
            "1000"
        ));

        assert_eq!(
            parse_seccomp_from_status("Name:\tsh\n", None),
            (Some(false), None)
        );
        assert_eq!(
            parse_seccomp_from_status("Seccomp:\t2\n", None),
            (Some(true), Some(2))
        );
        assert_eq!(
            parse_seccomp_from_status("Seccomp:\t0\n", Some(false)),
            (Some(false), Some(0))
        );
        assert_eq!(
            parse_seccomp_from_status("Seccomp:\t0\n", Some(true)),
            (Some(true), Some(0))
        );

        // SELinux enforcing emits volume relabeling remediation hint + HostPlatform conversion works
        let mut k = ok_kernel();
        k.lsm_mode = Some("selinux:enforcing".into());
        k.dev_fuse_accessible = false;
        let rep = evaluate_linux_platform(&RawLinuxPlatformProbe {
            host_kind: "native_linux".into(),
            is_wsl2: false,
            wsl_distro_name: None,
            os_release_raw: "ID=fedora\nVERSION_ID=41\n".into(),
            android_or_chromeos_marker: None,
            machine_arch: "x86_64".into(),
            package_arch: Some("x86_64".into()),
            cpu_capabilities: Vec::new(),
            available_package_bins: vec!["dnf5".into(), "dnf".into()],
            libc: LibcInfo {
                kind: "glibc".into(),
                version: Some("2.40".into()),
                detection_method: "ldd".into(),
            },
            init_system: InitSystemKind::Systemd,
            kernel: k,
            tier1_tested_matrix: default_tier1_tested_matrix(),
        });
        assert!(rep.remediation_hints.iter().any(|h| h.contains(":Z")));
        assert_eq!(
            rep.capabilities.dev_fuse.status,
            CapabilityState::Unavailable
        );
        assert_eq!(
            rep.capabilities.fuse_overlayfs.status,
            CapabilityState::Unavailable
        );
        let hp = rep.to_host_platform("linux", "amd64", "amd64");
        assert_eq!(hp.execution_environment, "native_linux");
        assert_eq!(hp.primary_package_manager, PackageManagerKind::Dnf);
    }
}
