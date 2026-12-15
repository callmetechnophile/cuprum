use crate::tool_metadata::CatalogToolRecord;
use environment_engine::{
    ArchitectureError, ArchitecturePreflightGate, ArchitectureReport, CanonicalArch,
    LinuxPlatformReport, PlatformSupportTier,
};
use serde::{Deserialize, Serialize};
use version_discovery_engine::parse_version;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostTargetSpec {
    pub debian_release: String,
    #[serde(default = "default_distro_id")]
    pub distro_id: String,
    #[serde(default = "default_distro_family")]
    pub distro_family: String,
    #[serde(default = "default_libc")]
    pub libc_kind: String,
    #[serde(default = "default_pkg_mgr")]
    pub package_manager: String,
    #[serde(default = "default_init")]
    pub init_system: String,
    #[serde(default = "default_tier")]
    pub support_tier: String,
    #[serde(default = "default_true_flag")]
    pub user_namespaces_supported: bool,
    #[serde(default = "default_true_flag")]
    pub overlayfs_or_fuse_supported: bool,
    #[serde(default = "default_true_flag")]
    pub cgroups_v2_available: bool,
    #[serde(default = "default_true_flag")]
    pub network_namespace_supported: bool,
    #[serde(default = "default_true_flag")]
    pub gpu_present: bool,
    #[serde(default = "default_true_flag")]
    pub gui_display_available: bool,
    #[serde(default = "default_true_flag")]
    pub usb_bus_present: bool,
    pub architecture: String,
    #[serde(default)]
    pub cpu_capabilities: Vec<String>,
    #[serde(default)]
    pub allow_emulation: bool,
}

fn default_distro_id() -> String {
    "debian".to_string()
}
fn default_distro_family() -> String {
    "debian".to_string()
}
fn default_libc() -> String {
    "glibc".to_string()
}
fn default_pkg_mgr() -> String {
    "apt".to_string()
}
fn default_init() -> String {
    "systemd".to_string()
}
fn default_tier() -> String {
    "tier2_capability_compatible".to_string()
}
fn default_true_flag() -> bool {
    true
}

impl Default for HostTargetSpec {
    fn default() -> Self {
        let arch = CanonicalArch::parse(std::env::consts::ARCH);
        Self {
            debian_release: "debian-13-trixie".to_string(),
            distro_id: "debian".to_string(),
            distro_family: "debian".to_string(),
            libc_kind: "glibc".to_string(),
            package_manager: "apt".to_string(),
            init_system: "systemd".to_string(),
            support_tier: "tier1_tested".to_string(),
            user_namespaces_supported: true,
            overlayfs_or_fuse_supported: true,
            cgroups_v2_available: true,
            network_namespace_supported: true,
            gpu_present: true,
            gui_display_available: true,
            usb_bus_present: true,
            architecture: arch.canonical_id().to_string(),
            cpu_capabilities: Vec::new(),
            allow_emulation: false,
        }
    }
}

impl HostTargetSpec {
    pub fn new(debian_release: impl Into<String>, architecture: impl Into<String>) -> Self {
        let release = debian_release.into();
        let lower = release.to_ascii_lowercase();
        let (distro_id, distro_family, libc_kind, pkg_mgr) = if lower.contains("alpine") {
            ("alpine", "alpine", "musl", "apk")
        } else if lower.contains("fedora") {
            ("fedora", "fedora", "glibc", "dnf")
        } else if lower.contains("ubuntu") {
            ("ubuntu", "debian", "glibc", "apt")
        } else if lower.contains("arch") || lower.contains("manjaro") {
            ("arch", "arch", "glibc", "pacman")
        } else if lower.contains("suse") {
            ("opensuse", "suse", "glibc", "zypper")
        } else if lower.contains("rocky") || lower.contains("alma") || lower.contains("rhel") {
            ("rocky", "rhel", "glibc", "dnf")
        } else if lower.contains("gentoo") {
            ("gentoo", "gentoo", "glibc", "emerge")
        } else {
            ("debian", "debian", "glibc", "apt")
        };
        Self {
            debian_release: release,
            distro_id: distro_id.to_string(),
            distro_family: distro_family.to_string(),
            libc_kind: libc_kind.to_string(),
            package_manager: pkg_mgr.to_string(),
            init_system: "systemd".to_string(),
            support_tier: if distro_id == "debian" && lower.contains("13") {
                "tier1_tested".to_string()
            } else {
                "tier2_capability_compatible".to_string()
            },
            user_namespaces_supported: true,
            overlayfs_or_fuse_supported: true,
            cgroups_v2_available: true,
            network_namespace_supported: true,
            gpu_present: true,
            gui_display_available: true,
            usb_bus_present: true,
            architecture: architecture.into(),
            cpu_capabilities: Vec::new(),
            allow_emulation: false,
        }
    }

    pub fn from_architecture_report(report: &ArchitectureReport) -> Self {
        let os_id = report.execution.os.to_ascii_lowercase();
        let release = report
            .execution
            .release
            .as_deref()
            .map(|r| {
                if os_id == "debian" {
                    canonical_debian_release(r)
                } else {
                    format!("{os_id}-{r}")
                }
            })
            .unwrap_or_else(|| {
                if os_id == "debian" || os_id == "unknown" {
                    "debian-13-trixie".to_string()
                } else {
                    os_id.clone()
                }
            });
        let mut spec = Self::new(
            if os_id == "debian" || os_id == "unknown" {
                release
            } else {
                format!("{os_id} {release}")
            },
            report.canonical_target.clone(),
        );
        spec.cpu_capabilities = report.cpu_capabilities.clone();
        spec.allow_emulation = report.container.emulation_enabled;
        spec
    }

    pub fn from_platform_reports(
        arch_report: &ArchitectureReport,
        platform: &LinuxPlatformReport,
    ) -> Self {
        let distro_id = if platform.os_release.id.is_empty() {
            "debian".to_string()
        } else {
            platform.os_release.id.clone()
        };
        let release = if distro_id == "debian" {
            canonical_debian_release(
                platform
                    .os_release
                    .version_id
                    .as_deref()
                    .or(arch_report.execution.release.as_deref())
                    .unwrap_or("13"),
            )
        } else {
            platform.os_release.pretty_name.clone()
        };
        let tier = match platform.tier {
            PlatformSupportTier::Tier1Tested => "tier1_tested",
            PlatformSupportTier::Tier2CapabilityCompatible => "tier2_capability_compatible",
            PlatformSupportTier::Tier3UnsupportedOrBlocked => "tier3_unsupported_or_blocked",
        };
        Self {
            debian_release: release,
            distro_id,
            distro_family: format!("{:?}", platform.family).to_ascii_lowercase(),
            libc_kind: platform.libc.kind.clone(),
            package_manager: format!("{:?}", platform.package_manager).to_ascii_lowercase(),
            init_system: format!("{:?}", platform.init_system).to_ascii_lowercase(),
            support_tier: tier.to_string(),
            user_namespaces_supported: platform.capabilities.user_namespaces.is_available(),
            overlayfs_or_fuse_supported: platform.capabilities.overlayfs.is_available()
                || platform.capabilities.fuse_overlayfs.is_available(),
            cgroups_v2_available: platform.kernel.cgroup_version.as_deref() == Some("v2"),
            network_namespace_supported: platform.capabilities.network_namespace.is_available(),
            gpu_present: platform.capabilities.gpu.is_available(),
            gui_display_available: platform.capabilities.gui_display.is_available(),
            usb_bus_present: platform.capabilities.usb_hardware.is_available(),
            architecture: arch_report.canonical_target.clone(),
            cpu_capabilities: arch_report.cpu_capabilities.clone(),
            allow_emulation: arch_report.container.emulation_enabled,
        }
    }

    pub fn canonical_arch(&self) -> CanonicalArch {
        CanonicalArch::parse(&self.architecture)
    }
}

pub fn assess_host_binary_libc_compatibility(
    binary_required_libc: &str,
    target_libc: &str,
) -> Result<(), String> {
    let req = binary_required_libc.trim().to_ascii_lowercase();
    let target = target_libc.trim().to_ascii_lowercase();
    if req.is_empty() || req == "any" || req == "static" || req == "noarch" || req == target {
        return Ok(());
    }
    if req == "glibc" && target == "musl" {
        return Err(
            "glibc-linked binary cannot run directly in a musl userspace without a glibc container/compatibility runtime."
                .to_string(),
        );
    }
    if req == "musl" && target == "glibc" {
        return Err(
            "dynamically linked musl binary requires musl loader unless statically linked or running in an Alpine/musl container."
                .to_string(),
        );
    }
    Err(format!(
        "libc mismatch: binary requires `{req}` but execution target provides `{target}`."
    ))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseAssetMetadata {
    pub filename: String,
    pub download_url: String,
    pub os: Option<String>,
    pub architecture: Option<String>,
    pub sha256: Option<String>,
}

/// Strictly matches upstream release assets using explicit structured OS + architecture metadata
/// (never relies solely on filename substrings).
pub fn select_release_asset_for_arch<'a>(
    tool_id: &str,
    assets: &'a [ReleaseAssetMetadata],
    target: &CanonicalArch,
) -> Result<&'a ReleaseAssetMetadata, ArchitectureError> {
    if !target.is_supported() {
        return Err(ArchitectureError::ArtifactArchitectureMismatch {
            tool_id: tool_id.to_string(),
            expected: target.canonical_id().to_string(),
            actual: "unknown_target".to_string(),
        });
    }
    let mut matched: Option<&'a ReleaseAssetMetadata> = None;
    let mut wrong_arches = Vec::new();
    for asset in assets {
        let os_ok = asset
            .os
            .as_deref()
            .map(|o| o.trim().eq_ignore_ascii_case("linux"))
            .unwrap_or(false);
        if !os_ok {
            continue;
        }
        let Some(arch_meta) = asset
            .architecture
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        else {
            // Never select ambiguous assets that lack explicit architecture metadata
            continue;
        };
        let parsed = CanonicalArch::parse(arch_meta);
        if parsed.is_supported() && &parsed == target {
            matched = Some(asset);
            break;
        }
        wrong_arches.push(arch_meta.to_string());
    }
    matched.ok_or_else(|| ArchitectureError::ArtifactArchitectureMismatch {
        tool_id: tool_id.to_string(),
        expected: target.canonical_id().to_string(),
        actual: if wrong_arches.is_empty() {
            "missing_compatible_asset_metadata".to_string()
        } else {
            wrong_arches.join(",")
        },
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompatibilityAssessment {
    pub compatible: bool,
    pub eligible_for_automated_update: bool,
    pub breaking_change_suspected: bool,
    pub reasons: Vec<String>,
}

pub fn assess_tool_compatibility(
    tool: &CatalogToolRecord,
    host: &HostTargetSpec,
    installed_version: Option<&str>,
    target_version: Option<&str>,
) -> CompatibilityAssessment {
    let mut reasons = Vec::new();
    let mut compatible = true;
    let mut eligible = true;

    if tool.verification_status == "unsupported" || tool.verification_status == "deprecated" {
        compatible = false;
        eligible = false;
        reasons.push(format!(
            "Tool verification status is `{}`.",
            tool.verification_status
        ));
    } else if tool.verification_status == "requires_validation"
        || tool.verification_status == "pending"
    {
        eligible = false;
        reasons.push(format!(
            "Tool source requires manual validation (`{}`); excluded from unattended batch updates.",
            tool.verification_status
        ));
    }

    if host.support_tier == "tier3_unsupported_or_blocked" {
        compatible = false;
        eligible = false;
        reasons.push(format!(
            "Host Linux platform `{}` is Tier 3 (unsupported/blocked for automated containerized execution).",
            host.distro_id
        ));
    }

    if let Some(preqs) = &tool.platform_requirements {
        for cap in &preqs.required_kernel_capabilities {
            match cap.to_ascii_lowercase().as_str() {
                "user_namespaces" if !host.user_namespaces_supported => {
                    compatible = false;
                    eligible = false;
                    reasons.push(format!(
                        "Host `{}` lacks user namespaces required by rootless container runtime for `{}`.",
                        host.distro_id, tool.id
                    ));
                }
                "overlayfs" | "fuse_overlayfs" if !host.overlayfs_or_fuse_supported => {
                    compatible = false;
                    eligible = false;
                    reasons.push(format!(
                        "Host `{}` lacks overlayfs or usable fuse-overlayfs required by `{}`.",
                        host.distro_id, tool.id
                    ));
                }
                "cgroups" | "cgroups_v2" if !host.cgroups_v2_available => {
                    reasons.push(format!(
                        "Host `{}` lacks cgroups v2 support requested by `{}`.",
                        host.distro_id, tool.id
                    ));
                }
                "network" | "netns" if !host.network_namespace_supported => {
                    compatible = false;
                    eligible = false;
                    reasons.push(format!(
                        "Host `{}` lacks network namespace support required by `{}`.",
                        host.distro_id, tool.id
                    ));
                }
                "gpu" if !host.gpu_present => {
                    compatible = false;
                    eligible = false;
                    reasons.push(format!(
                        "Host `{}` lacks GPU/render device required by `{}`.",
                        host.distro_id, tool.id
                    ));
                }
                "gui" if !host.gui_display_available => {
                    compatible = false;
                    eligible = false;
                    reasons.push(format!(
                        "Host `{}` lacks X11/Wayland/WSLg display required by `{}`.",
                        host.distro_id, tool.id
                    ));
                }
                "usb" | "hardware_access" if !host.usb_bus_present => {
                    compatible = false;
                    eligible = false;
                    reasons.push(format!(
                        "Host `{}` lacks /dev/bus/usb hardware bus access required by `{}`.",
                        host.distro_id, tool.id
                    ));
                }
                _ => {}
            }
        }

        let is_containerized = tool.installation.container_image.is_some()
            && tool.installation.method.as_deref() != Some("vendor_installer");
        if !is_containerized {
            if let Some(req_libc) = preqs.required_libc.as_deref() {
                if let Err(msg) = assess_host_binary_libc_compatibility(req_libc, &host.libc_kind) {
                    compatible = false;
                    eligible = false;
                    reasons.push(msg);
                }
            }
        }
    }

    let host_is_debian = host.distro_id.eq_ignore_ascii_case("debian")
        || host
            .debian_release
            .to_ascii_lowercase()
            .starts_with("debian");
    let container_is_debian = tool
        .platform_requirements
        .as_ref()
        .and_then(|p| p.container_base_distro.as_deref())
        .map(|d| d.eq_ignore_ascii_case("debian"))
        .unwrap_or(true);

    if host_is_debian
        && container_is_debian
        && !tool.compatibility.debian_versions.is_empty()
        && !tool
            .compatibility
            .debian_versions
            .iter()
            .any(|d| debian_release_matches(&host.debian_release, d))
    {
        compatible = false;
        eligible = false;
        reasons.push(format!(
            "Host Debian release `{}` not in supported list {:?}.",
            host.debian_release, tool.compatibility.debian_versions
        ));
    }

    let target_arch = host.canonical_arch();
    if let Err(err) = ArchitecturePreflightGate::check_tool_support(
        &tool.id,
        &target_arch,
        &tool.compatibility.architectures,
    ) {
        compatible = false;
        eligible = false;
        reasons.push(err.to_string());
    }

    let breaking_change_suspected = detect_breaking_major_bump(installed_version, target_version);
    if breaking_change_suspected {
        reasons.push(format!(
            "Major version change detected ({} -> {}); verify project compatibility before running workloads.",
            installed_version.unwrap_or("none"),
            target_version.unwrap_or("unknown")
        ));
    }

    CompatibilityAssessment {
        compatible,
        eligible_for_automated_update: eligible,
        breaking_change_suspected,
        reasons,
    }
}

fn canonical_debian_release(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    if lower == "any" {
        return "any".to_string();
    }
    if lower == "debian-13-trixie"
        || lower == "13"
        || lower.starts_with("13.")
        || lower.contains("trixie")
        || (lower.contains("debian") && lower.contains("13"))
    {
        return "debian-13-trixie".to_string();
    }
    if lower == "debian-12-bookworm"
        || lower == "12"
        || lower.starts_with("12.")
        || lower.contains("bookworm")
        || (lower.contains("debian") && lower.contains("12"))
    {
        return "debian-12-bookworm".to_string();
    }
    lower
}

fn debian_release_matches(host_raw: &str, supported_raw: &str) -> bool {
    let sup = canonical_debian_release(supported_raw);
    sup == "any" || canonical_debian_release(host_raw) == sup
}

fn detect_breaking_major_bump(installed: Option<&str>, target: Option<&str>) -> bool {
    let (Some(inst), Some(cand)) = (installed, target) else {
        return false;
    };
    let (Some(pa), Some(pb)) = (parse_version(inst), parse_version(cand)) else {
        return false;
    };
    if let (Some(ma), Some(mb)) = (pa.components.first(), pb.components.first()) {
        *ma > 0 && *mb > *ma
    } else {
        false
    }
}
