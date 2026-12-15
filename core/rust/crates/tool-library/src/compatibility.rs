use crate::tool_metadata::CatalogToolRecord;
use environment_engine::{
    ArchitectureError, ArchitecturePreflightGate, ArchitectureReport, CanonicalArch,
    LinuxPlatformReport, PlatformSupportTier,
};
use serde::{Deserialize, Serialize};
use version_discovery_engine::parse_version;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostTargetSpec {
    #[serde(default = "default_unknown")]
    pub debian_release: String,
    #[serde(default = "default_unknown")]
    pub distro_id: String,
    #[serde(default = "default_unknown")]
    pub distro_family: String,
    #[serde(default = "default_unknown")]
    pub libc_kind: String,
    #[serde(default = "default_unknown")]
    pub package_manager: String,
    #[serde(default = "default_unknown")]
    pub init_system: String,
    #[serde(default = "default_tier")]
    pub support_tier: String,
    #[serde(default = "default_unknown")]
    pub host_os: String,
    #[serde(default = "default_unknown")]
    pub host_architecture: String,
    #[serde(default = "default_unknown")]
    pub process_architecture: String,
    #[serde(default = "default_unknown")]
    pub execution_environment: String,
    #[serde(default = "default_unknown")]
    pub execution_architecture: String,
    #[serde(default)]
    pub package_architecture: Option<String>,
    #[serde(default)]
    pub oci_target_architecture: Option<String>,
    #[serde(default = "default_false_flag")]
    pub user_namespaces_supported: bool,
    #[serde(default = "default_false_flag")]
    pub overlayfs_or_fuse_supported: bool,
    #[serde(default = "default_false_flag")]
    pub cgroups_v2_available: bool,
    #[serde(default = "default_false_flag")]
    pub network_namespace_supported: bool,
    #[serde(default = "default_false_flag")]
    pub gpu_present: bool,
    #[serde(default = "default_false_flag")]
    pub gui_display_available: bool,
    #[serde(default = "default_false_flag")]
    pub usb_bus_present: bool,
    #[serde(default = "default_unknown")]
    pub architecture: String,
    #[serde(default)]
    pub cpu_capabilities: Vec<String>,
    #[serde(default)]
    pub allow_emulation: bool,
}

fn default_unknown() -> String {
    "unknown".to_string()
}
fn default_tier() -> String {
    "tier3_unsupported_or_blocked".to_string()
}
fn default_false_flag() -> bool {
    false
}

/// Unprobed default host spec MUST NOT fabricate Debian/APT/systemd/Tier-1/capable defaults.
impl Default for HostTargetSpec {
    fn default() -> Self {
        Self {
            debian_release: "unknown".to_string(),
            distro_id: "unknown".to_string(),
            distro_family: "unknown".to_string(),
            libc_kind: "unknown".to_string(),
            package_manager: "unknown".to_string(),
            init_system: "unknown".to_string(),
            support_tier: "tier3_unsupported_or_blocked".to_string(),
            host_os: "unknown".to_string(),
            host_architecture: "unknown".to_string(),
            process_architecture: "unknown".to_string(),
            execution_environment: "unknown".to_string(),
            execution_architecture: "unknown".to_string(),
            package_architecture: None,
            oci_target_architecture: None,
            user_namespaces_supported: false,
            overlayfs_or_fuse_supported: false,
            cgroups_v2_available: false,
            network_namespace_supported: false,
            gpu_present: false,
            gui_display_available: false,
            usb_bus_present: false,
            architecture: "unknown".to_string(),
            cpu_capabilities: Vec::new(),
            allow_emulation: false,
        }
    }
}

fn classify_release_label(raw: &str) -> (&'static str, &'static str, &'static str, &'static str) {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.contains("android") || lower.contains("chromeos") {
        (
            "unsupported_embedded",
            "unsupported_embedded",
            "unknown",
            "unknown",
        )
    } else if lower.contains("alpine") {
        ("alpine", "alpine", "musl", "apk")
    } else if lower.contains("fedora") {
        ("fedora", "fedora", "glibc", "dnf")
    } else if lower.contains("ubuntu") {
        ("ubuntu", "debian", "glibc", "apt")
    } else if lower.contains("arch") || lower.contains("manjaro") {
        ("arch", "arch", "glibc", "pacman")
    } else if lower.contains("suse") {
        ("opensuse", "suse", "glibc", "zypper")
    } else if lower.contains("rocky")
        || lower.contains("alma")
        || lower.contains("rhel")
        || lower.contains("centos")
    {
        ("rocky", "rhel", "glibc", "dnf")
    } else if lower.contains("gentoo") {
        ("gentoo", "gentoo", "glibc", "emerge")
    } else if lower.contains("void") {
        ("void", "void", "glibc", "xbps")
    } else if lower.contains("nixos") || lower.contains("nix") {
        ("nixos", "nix", "glibc", "nix")
    } else if lower.contains("debian")
        || lower.contains("raspbian")
        || lower.contains("mint")
        || lower.contains("pop")
        || lower.contains("trixie")
        || lower.contains("bookworm")
    {
        ("debian", "debian", "glibc", "apt")
    } else {
        ("unknown", "unknown", "unknown", "unknown")
    }
}

impl HostTargetSpec {
    /// Constructs a host descriptor from release label + architecture WITHOUT kernel capability probes.
    /// Leaves capabilities `false` and tier `tier3_unsupported_or_blocked` until verified by real probes.
    pub fn new(distro_release: impl Into<String>, architecture: impl Into<String>) -> Self {
        let release_raw = distro_release.into();
        let release = if release_raw.trim().is_empty() {
            "unknown".to_string()
        } else {
            release_raw
        };
        let arch_str = architecture.into();
        let (distro_id, distro_family, libc_kind, pkg_mgr) = classify_release_label(&release);
        Self {
            debian_release: release,
            distro_id: distro_id.to_string(),
            distro_family: distro_family.to_string(),
            libc_kind: libc_kind.to_string(),
            package_manager: pkg_mgr.to_string(),
            init_system: "unknown".to_string(),
            support_tier: "tier3_unsupported_or_blocked".to_string(),
            host_os: "linux".to_string(),
            host_architecture: arch_str.clone(),
            process_architecture: arch_str.clone(),
            execution_environment: if distro_id == "unknown" {
                "unknown".to_string()
            } else {
                "unprobed_linux".to_string()
            },
            execution_architecture: arch_str.clone(),
            package_architecture: None,
            oci_target_architecture: None,
            user_namespaces_supported: false,
            overlayfs_or_fuse_supported: false,
            cgroups_v2_available: false,
            network_namespace_supported: false,
            gpu_present: false,
            gui_display_available: false,
            usb_bus_present: false,
            architecture: arch_str,
            cpu_capabilities: Vec::new(),
            allow_emulation: false,
        }
    }

    /// Test-only helper modeling a fully probed, container-capable Linux host where no live kernel exists.
    /// Unrecognized or embedded distributions still remain Tier 3 with capabilities disabled.
    pub fn simulated_capable(
        distro_release: impl Into<String>,
        architecture: impl Into<String>,
    ) -> Self {
        let mut spec = Self::new(distro_release, architecture);
        if spec.distro_id == "unknown" || spec.distro_id == "unsupported_embedded" {
            return spec;
        }
        let lower = spec.debian_release.to_ascii_lowercase();
        let canon = CanonicalArch::parse(&spec.architecture);
        if !canon.is_supported() {
            return spec;
        }
        spec.init_system = if spec.distro_id == "alpine" || spec.distro_id == "gentoo" {
            "openrc".to_string()
        } else {
            "systemd".to_string()
        };
        spec.execution_environment = "native_linux".to_string();
        spec.support_tier = if spec.distro_id == "debian"
            && (lower.contains("13") || lower.contains("trixie"))
            && canon.canonical_id() == "amd64"
        {
            "tier1_tested".to_string()
        } else {
            "tier2_capability_compatible".to_string()
        };
        spec.user_namespaces_supported = true;
        spec.overlayfs_or_fuse_supported = true;
        spec.cgroups_v2_available = true;
        spec.network_namespace_supported = true;
        spec.gpu_present = true;
        spec.gui_display_available = true;
        spec.usb_bus_present = true;
        spec
    }

    /// Derives host target metadata from an `ArchitectureReport` without fabricating Debian or kernel capabilities.
    pub fn from_architecture_report(report: &ArchitectureReport) -> Self {
        let os_id = report.execution.os.trim().to_ascii_lowercase();
        let release = if os_id.is_empty()
            || os_id == "unknown"
            || os_id == "linux-unavailable"
            || os_id == "debian-unavailable"
        {
            "unknown".to_string()
        } else {
            match report.execution.release.as_deref() {
                Some(r) if !r.trim().is_empty() => {
                    if os_id == "debian" {
                        canonical_debian_release(r)
                    } else {
                        format!("{os_id}-{r}")
                    }
                }
                _ => os_id.clone(),
            }
        };
        let mut spec = Self::new(release, report.canonical_target.clone());
        spec.host_os = report.host.os.clone();
        spec.host_architecture = report.host.architecture.clone();
        spec.process_architecture = report.host.process_architecture.clone();
        spec.execution_environment =
            if os_id == "linux-unavailable" || os_id == "debian-unavailable" {
                "windows_host_without_wsl2".to_string()
            } else if os_id.is_empty() || os_id == "unknown" {
                "unknown".to_string()
            } else {
                "unprobed_linux".to_string()
            };
        spec.execution_architecture = report.canonical_target.clone();
        spec.package_architecture = report.execution.package_architecture.clone();
        spec.oci_target_architecture = report
            .container
            .target_architecture
            .clone()
            .or_else(|| report.container.host_architecture.clone());
        spec.cpu_capabilities = report.cpu_capabilities.clone();
        spec.allow_emulation = report.container.emulation_enabled;
        spec
    }

    pub fn from_platform_reports(
        arch_report: &ArchitectureReport,
        platform: &LinuxPlatformReport,
    ) -> Self {
        let distro_id = if platform.os_release.id.trim().is_empty() {
            "unknown".to_string()
        } else {
            platform.os_release.id.clone()
        };
        let release = if distro_id == "debian" {
            match platform
                .os_release
                .version_id
                .as_deref()
                .or(arch_report.execution.release.as_deref())
            {
                Some(v) if !v.trim().is_empty() => canonical_debian_release(v),
                _ => "unknown".to_string(),
            }
        } else if platform.os_release.pretty_name.trim().is_empty() {
            "unknown".to_string()
        } else {
            platform.os_release.pretty_name.clone()
        };
        let tier = match platform.tier {
            PlatformSupportTier::Tier1Tested => "tier1_tested",
            PlatformSupportTier::Tier2CapabilityCompatible => "tier2_capability_compatible",
            PlatformSupportTier::Tier3UnsupportedOrBlocked => "tier3_unsupported_or_blocked",
        };
        let execution_environment = if platform.host_kind == "windows_host" {
            "windows_host_without_wsl2".to_string()
        } else if platform.is_wsl2 {
            "wsl2_linux".to_string()
        } else if distro_id == "unknown" {
            "unknown".to_string()
        } else {
            "native_linux".to_string()
        };
        let pkg_arch = arch_report
            .execution
            .package_architecture
            .clone()
            .or_else(|| platform.package_architecture.clone());
        let oci_arch = arch_report
            .container
            .target_architecture
            .clone()
            .or_else(|| arch_report.container.host_architecture.clone());
        Self {
            debian_release: release,
            distro_id,
            distro_family: format!("{:?}", platform.family).to_ascii_lowercase(),
            libc_kind: platform.libc.kind.clone(),
            package_manager: format!("{:?}", platform.package_manager).to_ascii_lowercase(),
            init_system: format!("{:?}", platform.init_system).to_ascii_lowercase(),
            support_tier: tier.to_string(),
            host_os: arch_report.host.os.clone(),
            host_architecture: arch_report.host.architecture.clone(),
            process_architecture: arch_report.host.process_architecture.clone(),
            execution_environment,
            execution_architecture: arch_report.canonical_target.clone(),
            package_architecture: pkg_arch,
            oci_target_architecture: oci_arch,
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

    if tool
        .proprietary_restrictions
        .as_ref()
        .is_some_and(|p| p.is_proprietary && !p.redistribution_allowed)
    {
        compatible = false;
        eligible = false;
        reasons.push(
            "Proprietary software cannot be redistributed inside automated Cuprum container images."
                .to_string(),
        );
    }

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
