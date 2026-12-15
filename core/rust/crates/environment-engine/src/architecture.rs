//! Stage 0: Authoritative multi-layer hardware, execution, and container architecture detection.

use serde::{Deserialize, Serialize};
use std::path::Path;
use thiserror::Error;

/// Canonical normalized system architecture identifiers used across Cuprum.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CanonicalArch {
    Amd64,
    Arm64,
    X86,
    Armhf,
    Armv6,
    Armel,
    Unknown(String),
}

impl CanonicalArch {
    /// Strict architecture alias normalization. Never conflates ARM variants or x86-64 vs x86-32.
    pub fn parse(raw: &str) -> Self {
        let norm = raw.trim().to_ascii_lowercase();
        match norm.as_str() {
            "amd64" | "x86_64" | "x86-64" | "x64" | "em64t" => Self::Amd64,
            "arm64" | "aarch64" | "arm64/v8" | "arm64v8" => Self::Arm64,
            "386" | "i386" | "i486" | "i586" | "i686" | "x86" | "ix86" | "ia32" => Self::X86,
            "armhf" | "armv7l" | "armv7" | "armv7hl" | "arm/v7" => Self::Armhf,
            "armv6" | "armv6l" | "arm/v6" => Self::Armv6,
            "armel" | "armv5tel" | "armv5tejl" | "armv5l" | "arm/v5" => Self::Armel,
            _ => Self::Unknown(raw.trim().to_string()),
        }
    }

    /// Parses OCI `linux/<arch>` platform notation strictly into `(os, CanonicalArch)`.
    pub fn parse_oci_platform(raw: &str) -> Option<(String, Self)> {
        let norm = raw.trim().to_ascii_lowercase();
        let parts: Vec<&str> = norm.split('/').filter(|s| !s.is_empty()).collect();
        match parts.as_slice() {
            [os, arch] => Some(((*os).to_string(), Self::parse(arch))),
            [os, arch, variant] => {
                let joined = format!("{arch}/{variant}");
                Some(((*os).to_string(), Self::parse(&joined)))
            }
            _ => None,
        }
    }

    pub fn canonical_id(&self) -> &str {
        match self {
            Self::Amd64 => "amd64",
            Self::Arm64 => "arm64",
            Self::X86 => "386",
            Self::Armhf => "armhf",
            Self::Armv6 => "armv6",
            Self::Armel => "armel",
            Self::Unknown(raw) => raw.as_str(),
        }
    }

    pub fn is_supported(&self) -> bool {
        !matches!(self, Self::Unknown(_))
    }

    pub fn debian_arch(&self) -> Option<&'static str> {
        match self {
            Self::Amd64 => Some("amd64"),
            Self::Arm64 => Some("arm64"),
            Self::X86 => Some("i386"),
            Self::Armhf => Some("armhf"),
            Self::Armv6 => Some("armhf"),
            Self::Armel => Some("armel"),
            Self::Unknown(_) => None,
        }
    }

    pub fn oci_platform(&self) -> Option<&'static str> {
        match self {
            Self::Amd64 => Some("linux/amd64"),
            Self::Arm64 => Some("linux/arm64"),
            Self::X86 => Some("linux/386"),
            Self::Armhf => Some("linux/arm/v7"),
            Self::Armv6 => Some("linux/arm/v6"),
            Self::Armel => Some("linux/arm/v5"),
            Self::Unknown(_) => None,
        }
    }

    pub fn default_target_triple_for_abi(&self, abi: &str) -> Option<&'static str> {
        let is_musl = abi.trim().eq_ignore_ascii_case("musl");
        match (self, is_musl) {
            (Self::Amd64, false) => Some("x86_64-unknown-linux-gnu"),
            (Self::Amd64, true) => Some("x86_64-unknown-linux-musl"),
            (Self::Arm64, false) => Some("aarch64-unknown-linux-gnu"),
            (Self::Arm64, true) => Some("aarch64-unknown-linux-musl"),
            (Self::X86, false) => Some("i686-unknown-linux-gnu"),
            (Self::X86, true) => Some("i686-unknown-linux-musl"),
            (Self::Armhf, false) => Some("armv7-unknown-linux-gnueabihf"),
            (Self::Armhf, true) => Some("armv7-unknown-linux-musleabihf"),
            (Self::Armv6, false) => Some("arm-unknown-linux-gnueabihf"),
            (Self::Armv6, true) => Some("arm-unknown-linux-musleabihf"),
            (Self::Armel, false) => Some("arm-unknown-linux-gnueabi"),
            (Self::Armel, true) => Some("arm-unknown-linux-musleabi"),
            (Self::Unknown(_), _) => None,
        }
    }

    pub fn default_target_triple(&self) -> Option<&'static str> {
        self.default_target_triple_for_abi("gnu")
    }

    pub fn expected_pointer_width_bits(&self) -> Option<u8> {
        match self {
            Self::Amd64 | Self::Arm64 => Some(64),
            Self::X86 | Self::Armhf | Self::Armv6 | Self::Armel => Some(32),
            Self::Unknown(_) => None,
        }
    }

    pub fn aliases(&self) -> &'static [&'static str] {
        match self {
            Self::Amd64 => &["amd64", "x86_64", "x86-64", "x64"],
            Self::Arm64 => &["arm64", "aarch64", "arm64/v8"],
            Self::X86 => &["386", "i386", "i686", "x86"],
            Self::Armhf => &["armhf", "armv7l", "armv7", "arm/v7"],
            Self::Armv6 => &["armv6", "armv6l", "arm/v6"],
            Self::Armel => &["armel", "armv5tejl", "armv5l", "arm/v5"],
            Self::Unknown(_) => &[],
        }
    }

    /// Checks whether a tool architecture entry matches this target (`noarch`/`all`/`any` permitted only for supported concrete targets).
    pub fn matches_tool_arch(&self, candidate: &str) -> bool {
        if !self.is_supported() {
            return false;
        }
        let lower = candidate.trim().to_ascii_lowercase();
        if matches!(lower.as_str(), "noarch" | "all" | "any") {
            return true;
        }
        let parsed = Self::parse(&lower);
        parsed.is_supported() && &parsed == self
    }
}

/// Inspects an ELF binary header in pure Rust to determine `(CanonicalArch, bit_width)`.
pub fn inspect_elf_header(bytes: &[u8]) -> Option<(CanonicalArch, u8)> {
    if bytes.len() < 52 || &bytes[0..4] != b"\x7fELF" {
        return None;
    }
    let ei_class = bytes[4];
    let ei_data = bytes[5];
    let bits = match ei_class {
        1 => 32u8,
        2 => 64u8,
        _ => return None,
    };
    let read_u16 = |off: usize| -> u16 {
        let b = [bytes[off], bytes[off + 1]];
        match ei_data {
            1 => u16::from_le_bytes(b),
            2 => u16::from_be_bytes(b),
            _ => 0,
        }
    };
    let read_u32 = |off: usize| -> u32 {
        let b = [bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]];
        match ei_data {
            1 => u32::from_le_bytes(b),
            2 => u32::from_be_bytes(b),
            _ => 0,
        }
    };
    let e_machine = read_u16(18);
    let arch = match e_machine {
        0x3E if bits == 64 => CanonicalArch::Amd64,
        0xB7 if bits == 64 => CanonicalArch::Arm64,
        0x03 if bits == 32 => CanonicalArch::X86,
        0x28 if bits == 32 => {
            let e_flags = read_u32(36);
            // EF_ARM_ABI_FLOAT_HARD = 0x0000_0400
            if (e_flags & 0x0400) != 0 {
                CanonicalArch::Armhf
            } else {
                CanonicalArch::Armel
            }
        }
        other => CanonicalArch::Unknown(format!("elf_machine_0x{other:04x}_{bits}bit")),
    };
    Some((arch, bits))
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HostArchitectureInfo {
    pub os: String,
    pub architecture: String,
    pub process_architecture: String,
    pub native_detection_method: String,
    pub emulated_process: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExecutionArchitectureInfo {
    pub os: String,
    pub release: Option<String>,
    pub kernel_architecture: String,
    pub package_architecture: Option<String>,
    pub pointer_width_bits: Option<u8>,
    pub process_architecture: String,
    pub abi: String,
    #[serde(default)]
    pub available: bool,
    #[serde(default)]
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ContainerArchitectureInfo {
    pub runtime: Option<String>,
    pub builder: Option<String>,
    pub host_architecture: Option<String>,
    pub target_architecture: Option<String>,
    pub target_platform: Option<String>,
    pub emulation_enabled: bool,
    pub verified: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ArchitectureReport {
    pub host: HostArchitectureInfo,
    pub execution: ExecutionArchitectureInfo,
    pub container: ContainerArchitectureInfo,
    pub cpu_capabilities: Vec<String>,
    pub supported_aliases: Vec<String>,
    pub compiler_target_triple: Option<String>,
    pub canonical_target: String,
    #[serde(default)]
    pub linux_execution_available: bool,
    #[serde(default)]
    pub linux_execution_status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linux_execution_reason: Option<String>,
    pub architecture_consistent: bool,
    pub blocking_reasons: Vec<String>,
    pub warnings: Vec<String>,
}

/// Raw probe measurements from host, execution guest/OS, and container stack.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RawArchitectureProbe {
    pub host_os: String,
    pub host_arch: String,
    pub host_process_arch: String,
    pub host_detection_method: String,
    pub exec_os: String,
    pub exec_release: Option<String>,
    pub exec_kernel_arch: Option<String>,
    pub exec_dpkg_arch: Option<String>,
    pub exec_long_bit: Option<u8>,
    pub exec_process_arch: Option<String>,
    pub exec_abi: String,
    pub cpu_capabilities: Vec<String>,
    pub compiler_target_triple: Option<String>,
    pub container_runtime: Option<String>,
    pub container_builder: Option<String>,
    pub container_host_arch: Option<String>,
    pub container_target_arch: Option<String>,
    pub container_emulation_enabled: bool,
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ArchitectureError {
    #[error("unknown or unsupported host architecture `{0}`")]
    UnknownHostArchitecture(String),
    #[error("Linux execution architecture could not be determined: {0}")]
    MissingExecutionArchitecture(String),
    #[error("host/process architecture mismatch detected (host=`{host}`, process=`{process}`)")]
    HostProcessMismatch { host: String, process: String },
    #[error("container runtime architecture `{container}` conflicts with target `{target}`")]
    ContainerRuntimeConflict { container: String, target: String },
    #[error("unrequested cross-architecture emulation detected ({detail})")]
    CrossArchitectureEmulationDenied { detail: String },
    #[error("container runtime platform verification failed: {0}")]
    ContainerPlatformUnverified(String),
    #[error("tool `{tool_id}` does not support target architecture `{target}` (supported: {supported:?})")]
    ToolArchitectureUnsupported {
        tool_id: String,
        target: String,
        supported: Vec<String>,
    },
    #[error(
        "dependency `{dependency}` for `{tool_id}` is incompatible with architecture `{target}`"
    )]
    DependencyArchitectureMismatch {
        tool_id: String,
        dependency: String,
        target: String,
    },
    #[error(
        "artifact for `{tool_id}` has mismatched architecture `{actual}` (expected `{expected}`)"
    )]
    ArtifactArchitectureMismatch {
        tool_id: String,
        expected: String,
        actual: String,
    },
    #[error("architecture preflight blocked: {reasons:?}")]
    PreflightBlocked { reasons: Vec<String> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContainerRequirement {
    Required,
    IfPresent,
    Skip,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecutionRequirement {
    Required,
    AllowHostOnlyFallback,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PreflightPolicy {
    pub container: ContainerRequirement,
    pub execution: ExecutionRequirement,
    pub allow_emulation: bool,
}

impl Default for PreflightPolicy {
    fn default() -> Self {
        Self {
            container: ContainerRequirement::IfPresent,
            execution: ExecutionRequirement::Required,
            allow_emulation: false,
        }
    }
}

/// Evaluates raw multi-layer measurements into a structured, fail-closed `ArchitectureReport`.
pub fn evaluate_architecture_probe(
    raw: &RawArchitectureProbe,
    allow_emulation: bool,
) -> ArchitectureReport {
    let mut blocking_reasons = Vec::new();
    let mut warnings = Vec::new();

    let host_canon = CanonicalArch::parse(&raw.host_arch);
    let host_proc_canon = CanonicalArch::parse(&raw.host_process_arch);
    let emulated_process = host_canon != host_proc_canon
        || !host_canon.is_supported()
        || !host_proc_canon.is_supported();

    if !host_canon.is_supported() {
        blocking_reasons.push(format!(
            "Unsupported or undetected host architecture: `{}`",
            raw.host_arch
        ));
    }
    if emulated_process && host_canon.is_supported() && host_proc_canon.is_supported() {
        let msg = format!(
            "Process architecture `{}` is emulated on `{}` physical host.",
            host_proc_canon.canonical_id(),
            host_canon.canonical_id()
        );
        warnings.push(msg);
    }

    // Determine authoritative execution target (prefer Linux kernel/package arch over Windows host).
    let kernel_canon = raw
        .exec_kernel_arch
        .as_deref()
        .map(CanonicalArch::parse)
        .unwrap_or_else(|| CanonicalArch::Unknown("missing".to_string()));
    let dpkg_canon = raw.exec_dpkg_arch.as_deref().map(CanonicalArch::parse);
    let exec_proc_canon = raw
        .exec_process_arch
        .as_deref()
        .map(CanonicalArch::parse)
        .unwrap_or_else(|| host_proc_canon.clone());

    let authoritative_canon = if kernel_canon.is_supported() {
        kernel_canon.clone()
    } else if let Some(dc) = dpkg_canon.as_ref().filter(|d| d.is_supported()) {
        dc.clone()
    } else {
        CanonicalArch::Unknown(
            raw.exec_kernel_arch
                .clone()
                .unwrap_or_else(|| "undetected".to_string()),
        )
    };

    if !kernel_canon.is_supported() {
        blocking_reasons.push(format!(
            "Linux execution kernel architecture undetected/unsupported: `{}`",
            kernel_canon.canonical_id()
        ));
    }
    if let Some(dc) = &dpkg_canon {
        if !dc.is_supported() {
            blocking_reasons.push(format!(
                "Unsupported Linux package architecture `{}`",
                dc.canonical_id()
            ));
        } else if kernel_canon.is_supported() && dc != &kernel_canon && !allow_emulation {
            blocking_reasons.push(format!(
                "Linux package architecture `{}` conflicts with kernel architecture `{}`.",
                dc.canonical_id(),
                kernel_canon.canonical_id()
            ));
        }
    }
    if let (Some(bits), Some(exp_bits)) = (
        raw.exec_long_bit,
        authoritative_canon.expected_pointer_width_bits(),
    ) {
        if bits != exp_bits {
            blocking_reasons.push(format!(
                "Execution pointer width mismatch: getconf LONG_BIT={} != expected {} for `{}`.",
                bits,
                exp_bits,
                authoritative_canon.canonical_id()
            ));
        }
    }

    if kernel_canon.is_supported()
        && exec_proc_canon.is_supported()
        && exec_proc_canon != kernel_canon
    {
        warnings.push(format!(
            "Execution process architecture `{}` differs from kernel architecture `{}`.",
            exec_proc_canon.canonical_id(),
            kernel_canon.canonical_id()
        ));
    }

    if host_canon.is_supported()
        && authoritative_canon.is_supported()
        && host_canon != authoritative_canon
    {
        warnings.push(format!(
            "Cross-layer host/guest delta: host `{}` running Linux execution guest `{}`.",
            host_canon.canonical_id(),
            authoritative_canon.canonical_id()
        ));
    }

    // Container runtime layer validation
    let cont_host_canon = raw.container_host_arch.as_deref().map(CanonicalArch::parse);
    let cont_target_canon = raw
        .container_target_arch
        .as_deref()
        .or(raw.container_host_arch.as_deref())
        .map(CanonicalArch::parse);

    if raw.container_emulation_enabled && !allow_emulation {
        blocking_reasons.push(
            "Cross-architecture container emulation is active without explicit opt-in.".to_string(),
        );
    }

    let mut container_verified = false;
    if let Some(ct) = &cont_target_canon {
        if !ct.is_supported() {
            blocking_reasons.push(format!(
                "Container target architecture `{}` is unsupported.",
                ct.canonical_id()
            ));
        } else if authoritative_canon.is_supported()
            && ct != &authoritative_canon
            && !allow_emulation
        {
            blocking_reasons.push(format!(
                "Container target architecture `{}` conflicts with Linux execution target `{}`.",
                ct.canonical_id(),
                authoritative_canon.canonical_id()
            ));
        } else {
            container_verified = !raw.container_emulation_enabled || allow_emulation;
        }
    }
    if let Some(ch) = &cont_host_canon {
        if ch.is_supported()
            && authoritative_canon.is_supported()
            && ch != &authoritative_canon
            && !allow_emulation
        {
            container_verified = false;
            blocking_reasons.push(format!(
                "Container runtime host architecture `{}` conflicts with Linux target `{}`.",
                ch.canonical_id(),
                authoritative_canon.canonical_id()
            ));
        }
    }

    let exec_os_lower = raw.exec_os.trim().to_ascii_lowercase();
    let explicit_exec_unavailable = exec_os_lower == "linux-unavailable"
        || exec_os_lower == "debian-unavailable"
        || (raw.host_os.eq_ignore_ascii_case("windows")
            && !kernel_canon.is_supported()
            && dpkg_canon.as_ref().is_none_or(|d| !d.is_supported()));
    let linux_execution_available =
        !explicit_exec_unavailable && authoritative_canon.is_supported();
    let (linux_execution_status, linux_execution_reason) = if explicit_exec_unavailable {
        (
            "unavailable".to_string(),
            Some(
                "Linux/WSL2 execution runtime is unavailable on this host (no active WSL2 Linux distribution detected)."
                    .to_string(),
            ),
        )
    } else if !authoritative_canon.is_supported() {
        (
            "unsupported".to_string(),
            Some(format!(
                "Linux execution architecture `{}` is unsupported or undetected.",
                authoritative_canon.canonical_id()
            )),
        )
    } else {
        ("available".to_string(), None)
    };

    let consistent = blocking_reasons.is_empty()
        && linux_execution_available
        && authoritative_canon.is_supported();

    ArchitectureReport {
        host: HostArchitectureInfo {
            os: raw.host_os.clone(),
            architecture: host_canon.canonical_id().to_string(),
            process_architecture: host_proc_canon.canonical_id().to_string(),
            native_detection_method: raw.host_detection_method.clone(),
            emulated_process,
        },
        execution: ExecutionArchitectureInfo {
            os: raw.exec_os.clone(),
            release: raw.exec_release.clone(),
            kernel_architecture: raw
                .exec_kernel_arch
                .as_deref()
                .map(|k| CanonicalArch::parse(k).canonical_id().to_string())
                .unwrap_or_else(|| "undetected".to_string()),
            package_architecture: dpkg_canon.map(|d| d.canonical_id().to_string()),
            pointer_width_bits: raw.exec_long_bit,
            process_architecture: exec_proc_canon.canonical_id().to_string(),
            abi: raw.exec_abi.clone(),
            available: linux_execution_available,
            status: linux_execution_status.clone(),
            unavailable_reason: linux_execution_reason.clone(),
        },
        container: ContainerArchitectureInfo {
            runtime: raw.container_runtime.clone(),
            builder: raw.container_builder.clone(),
            host_architecture: cont_host_canon.map(|c| c.canonical_id().to_string()),
            target_architecture: cont_target_canon
                .as_ref()
                .map(|c| c.canonical_id().to_string()),
            target_platform: cont_target_canon
                .as_ref()
                .and_then(|c| c.oci_platform().map(ToString::to_string)),
            emulation_enabled: raw.container_emulation_enabled,
            verified: container_verified,
        },
        cpu_capabilities: raw.cpu_capabilities.clone(),
        supported_aliases: authoritative_canon
            .aliases()
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
        compiler_target_triple: raw.compiler_target_triple.clone().or_else(|| {
            authoritative_canon
                .default_target_triple_for_abi(&raw.exec_abi)
                .map(ToString::to_string)
        }),
        canonical_target: authoritative_canon.canonical_id().to_string(),
        linux_execution_available,
        linux_execution_status,
        linux_execution_reason,
        architecture_consistent: consistent,
        blocking_reasons,
        warnings,
    }
}

/// Authoritative Stage 0 preflight gate consumed by all tool-management subsystems.
pub struct ArchitecturePreflightGate;

impl ArchitecturePreflightGate {
    /// Validates a probed `ArchitectureReport` against an operation's `PreflightPolicy`.
    pub fn validate(
        report: &ArchitectureReport,
        policy: PreflightPolicy,
    ) -> Result<CanonicalArch, ArchitectureError> {
        let host_arch = CanonicalArch::parse(&report.host.architecture);
        if !host_arch.is_supported() {
            return Err(ArchitectureError::UnknownHostArchitecture(
                report.host.architecture.clone(),
            ));
        }
        if report.host.emulated_process && !policy.allow_emulation {
            return Err(ArchitectureError::HostProcessMismatch {
                host: report.host.architecture.clone(),
                process: report.host.process_architecture.clone(),
            });
        }

        let target = CanonicalArch::parse(&report.canonical_target);
        if policy.execution == ExecutionRequirement::Required
            && (!target.is_supported() || !report.linux_execution_available)
        {
            return Err(ArchitectureError::MissingExecutionArchitecture(
                report
                    .linux_execution_reason
                    .clone()
                    .filter(|r| !r.is_empty())
                    .unwrap_or_else(|| report.blocking_reasons.join("; ")),
            ));
        }

        if report.container.emulation_enabled && !policy.allow_emulation {
            return Err(ArchitectureError::CrossArchitectureEmulationDenied {
                detail: "Container runtime emulation detected without explicit opt-in.".to_string(),
            });
        }

        if !report.blocking_reasons.is_empty() && policy.execution == ExecutionRequirement::Required
        {
            return Err(ArchitectureError::PreflightBlocked {
                reasons: report.blocking_reasons.clone(),
            });
        }

        match policy.container {
            ContainerRequirement::Required => {
                if !report.container.verified {
                    return Err(ArchitectureError::ContainerPlatformUnverified(
                        report
                            .container
                            .target_architecture
                            .clone()
                            .unwrap_or_else(|| "no container runtime detected".to_string()),
                    ));
                }
            }
            ContainerRequirement::IfPresent => {
                if let Some(ct) = &report.container.target_architecture {
                    let c_canon = CanonicalArch::parse(ct);
                    if !c_canon.is_supported()
                        || (target.is_supported() && c_canon != target && !policy.allow_emulation)
                    {
                        return Err(ArchitectureError::ContainerRuntimeConflict {
                            container: ct.clone(),
                            target: target.canonical_id().to_string(),
                        });
                    }
                }
            }
            ContainerRequirement::Skip => {}
        }

        if target.is_supported() {
            Ok(target)
        } else if policy.execution == ExecutionRequirement::AllowHostOnlyFallback {
            Ok(host_arch)
        } else {
            Err(ArchitectureError::MissingExecutionArchitecture(
                "No valid target architecture.".to_string(),
            ))
        }
    }

    pub fn check_tool_support(
        tool_id: &str,
        target: &CanonicalArch,
        supported_architectures: &[String],
    ) -> Result<(), ArchitectureError> {
        if !target.is_supported() {
            return Err(ArchitectureError::ToolArchitectureUnsupported {
                tool_id: tool_id.to_string(),
                target: target.canonical_id().to_string(),
                supported: supported_architectures.to_vec(),
            });
        }
        if supported_architectures.is_empty()
            || !supported_architectures
                .iter()
                .any(|a| target.matches_tool_arch(a))
        {
            return Err(ArchitectureError::ToolArchitectureUnsupported {
                tool_id: tool_id.to_string(),
                target: target.canonical_id().to_string(),
                supported: supported_architectures.to_vec(),
            });
        }
        Ok(())
    }

    pub fn check_image_platform(
        image_ref: &str,
        image_os: Option<&str>,
        image_arch: Option<&str>,
        expected: &CanonicalArch,
    ) -> Result<(), ArchitectureError> {
        let Some(os) = image_os.map(str::trim).filter(|s| !s.is_empty()) else {
            return Err(ArchitectureError::ContainerPlatformUnverified(format!(
                "Image `{image_ref}` is missing OS metadata."
            )));
        };
        if !os.eq_ignore_ascii_case("linux") {
            return Err(ArchitectureError::ContainerPlatformUnverified(format!(
                "Image `{image_ref}` has OS `{os}` (expected `linux`)."
            )));
        }
        let Some(arch_raw) = image_arch.map(str::trim).filter(|s| !s.is_empty()) else {
            return Err(ArchitectureError::ContainerPlatformUnverified(format!(
                "Image `{image_ref}` is missing Architecture metadata."
            )));
        };
        let parsed = CanonicalArch::parse(arch_raw);
        if !parsed.is_supported() || &parsed != expected {
            return Err(ArchitectureError::ContainerRuntimeConflict {
                container: arch_raw.to_string(),
                target: expected.canonical_id().to_string(),
            });
        }
        Ok(())
    }

    pub fn verify_elf_file_matches(
        tool_id: &str,
        binary_path: &Path,
        expected: &CanonicalArch,
    ) -> Result<CanonicalArch, ArchitectureError> {
        use std::io::Read;
        let mut f = std::fs::File::open(binary_path).map_err(|e| {
            ArchitectureError::ArtifactArchitectureMismatch {
                tool_id: tool_id.to_string(),
                expected: expected.canonical_id().to_string(),
                actual: format!("unreadable file: {e}"),
            }
        })?;
        let mut hdr = [0u8; 64];
        let n = f
            .read(&mut hdr)
            .map_err(|e| ArchitectureError::ArtifactArchitectureMismatch {
                tool_id: tool_id.to_string(),
                expected: expected.canonical_id().to_string(),
                actual: format!("read error: {e}"),
            })?;
        let Some((actual, bits)) = inspect_elf_header(&hdr[..n]) else {
            return Err(ArchitectureError::ArtifactArchitectureMismatch {
                tool_id: tool_id.to_string(),
                expected: expected.canonical_id().to_string(),
                actual: "not a valid ELF binary".to_string(),
            });
        };
        if !actual.is_supported()
            || &actual != expected
            || Some(bits) != expected.expected_pointer_width_bits()
        {
            return Err(ArchitectureError::ArtifactArchitectureMismatch {
                tool_id: tool_id.to_string(),
                expected: expected.canonical_id().to_string(),
                actual: actual.canonical_id().to_string(),
            });
        }
        Ok(actual)
    }
}

#[cfg(windows)]
fn detect_windows_host_and_process_arch() -> (String, String, String) {
    use windows_sys::Win32::System::SystemInformation::{
        GetNativeSystemInfo, PROCESSOR_ARCHITECTURE_AMD64, PROCESSOR_ARCHITECTURE_ARM64,
        PROCESSOR_ARCHITECTURE_INTEL, SYSTEM_INFO,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, IsWow64Process2};

    let process_arch = CanonicalArch::parse(std::env::consts::ARCH)
        .canonical_id()
        .to_string();

    let mut proc_machine: u16 = 0;
    let mut native_machine: u16 = 0;
    // SAFETY: `GetCurrentProcess()` returns the pseudo-handle; output pointers are valid stack locals.
    let wow_ok =
        unsafe { IsWow64Process2(GetCurrentProcess(), &mut proc_machine, &mut native_machine) };
    if wow_ok != 0 && native_machine != 0 {
        let map_machine = |m: u16| -> &'static str {
            match m {
                0x8664 => "amd64",
                0xAA64 => "arm64",
                0x014C => "386",
                0x01C4 => "armhf",
                _ => "unknown",
            }
        };
        let host = map_machine(native_machine);
        let proc_resolved = if proc_machine == 0 {
            // IsWow64Process2 sets proc_machine == 0 for native processes AND for x64 binaries running
            // under x64-on-ARM64 emulation; preserve compiled process_arch (`amd64` vs `arm64`) rather than
            // blindly overwriting with `host`.
            process_arch.as_str()
        } else {
            map_machine(proc_machine)
        };
        if host != "unknown" {
            return (
                host.to_string(),
                proc_resolved.to_string(),
                "win32:IsWow64Process2".to_string(),
            );
        }
    }

    let mut sys_info: SYSTEM_INFO = unsafe { std::mem::zeroed() };
    // SAFETY: `sys_info` is a stack-allocated SYSTEM_INFO struct.
    unsafe { GetNativeSystemInfo(&mut sys_info) };
    let arch_code = unsafe { sys_info.Anonymous.Anonymous.wProcessorArchitecture };
    let host = match arch_code {
        PROCESSOR_ARCHITECTURE_AMD64 => "amd64",
        PROCESSOR_ARCHITECTURE_ARM64 => "arm64",
        PROCESSOR_ARCHITECTURE_INTEL => "386",
        _ => "unknown",
    };
    (
        CanonicalArch::parse(host).canonical_id().to_string(),
        process_arch,
        "win32:GetNativeSystemInfo".to_string(),
    )
}

#[cfg(not(windows))]
fn detect_windows_host_and_process_arch() -> (String, String, String) {
    let uname =
        super::probe_command_version("uname", &["-m"]).unwrap_or_else(|| "unknown".to_string());
    let proc_arch = CanonicalArch::parse(std::env::consts::ARCH)
        .canonical_id()
        .to_string();
    (
        CanonicalArch::parse(&uname).canonical_id().to_string(),
        proc_arch,
        "linux:uname_m".to_string(),
    )
}

fn probe_rustc_host_triple() -> Option<String> {
    let out = super::run_output_with_timeout("rustc", &["-vV"], 5000)?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .find_map(|l| l.trim().strip_prefix("host:").map(|v| v.trim().to_string()))
        .filter(|s| !s.is_empty())
}

fn parse_podman_json_arch(bytes: &[u8]) -> (Option<String>, bool) {
    let Ok(val) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return (None, false);
    };
    let arch = val
        .get("host")
        .and_then(|h| h.get("arch"))
        .and_then(|v| v.as_str())
        .or_else(|| {
            val.get("Host")
                .and_then(|h| h.get("Arch"))
                .and_then(|v| v.as_str())
        })
        .map(ToString::to_string);
    let emulated = val
        .get("host")
        .and_then(|h| h.get("emulated"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    (arch, emulated)
}

fn extract_podman_arch() -> (Option<String>, bool) {
    let Some(out) = super::run_output_with_timeout("podman", &["info", "--format", "json"], 5000)
    else {
        return (None, false);
    };
    if !out.status.success() {
        return (None, false);
    }
    parse_podman_json_arch(&out.stdout)
}

fn extract_buildah_arch() -> Option<String> {
    let out = super::run_output_with_timeout("buildah", &["info", "--format", "json"], 5000)?;
    if !out.status.success() {
        return None;
    }
    let val = serde_json::from_slice::<serde_json::Value>(&out.stdout).ok()?;
    val.get("host")
        .and_then(|h| h.get("arch"))
        .and_then(|v| v.as_str())
        .or_else(|| {
            val.get("Host")
                .and_then(|h| h.get("Arch"))
                .and_then(|v| v.as_str())
        })
        .map(ToString::to_string)
}

/// Probes live multi-layer architecture without assumptions or cross-arch fallbacks.
pub fn probe_live_architecture() -> RawArchitectureProbe {
    let (host_arch, host_proc, host_method) = detect_windows_host_and_process_arch();

    if cfg!(windows) {
        let wsl_diag = super::inspect_wsl_state();
        let target_distro = wsl_diag.preferred_distro.clone();
        // Probe active WSL2 Linux guest independently via wsl.exe only when a compatible distro exists.
        let mut exec_os = "linux-unavailable".to_string();
        let mut exec_release = None;
        let mut exec_kernel_arch = None;
        let mut exec_pkg_arch = None;
        let mut exec_long_bit = None;
        let mut exec_process_arch = None;
        let mut exec_abi = "unknown".to_string();
        let cpu_caps = Vec::new();
        let mut compiler_triple = None;
        let mut c_host = None;
        let mut c_target = None;
        let mut c_runtime = None;
        let mut c_builder = None;
        let mut c_emulated = false;

        if let Some(distro) = target_distro.as_deref() {
            if let Some(out) = super::run_output_with_timeout(
                "wsl.exe",
                &[
                    "-d",
                    distro,
                    "--",
                    "sh",
                    "-c",
                    "OSID=$(awk -F= '$1==\"ID\"{gsub(/\"/,\"\",$2);print $2;exit}' /etc/os-release 2>/dev/null); OSVER=$(awk -F= '$1==\"VERSION_ID\"{gsub(/\"/,\"\",$2);print $2;exit}' /etc/os-release 2>/dev/null); PARCH=$(dpkg --print-architecture 2>/dev/null || rpm --eval '%{_arch}' 2>/dev/null || apk --print-arch 2>/dev/null || uname -m); LDD=$(ldd --version 2>&1 | head -n1); RUSTH=$(rustc -vV 2>/dev/null | awk '/^host:/{print $2;exit}'); PODA=$(podman info --format '{{.Host.Arch}}' 2>/dev/null); PODE=$(podman info --format '{{.Host.Emulated}}' 2>/dev/null); BUILDH=$(buildah info --format '{{.host.arch}}' 2>/dev/null); CCARCH=$(uname -m 2>/dev/null); printf 'O:%s\\nK:%s\\nD:%s\\nB:%s\\nR:%s\\nP:%s\\nE:%s\\nU:%s\\nC:%s\\nH:%s\\nL:%s\\nA:%s\\n' \"$OSID\" \"$CCARCH\" \"$PARCH\" \"$(getconf LONG_BIT 2>/dev/null)\" \"$OSVER\" \"$PODA\" \"$PODE\" \"$BUILDH\" \"$(gcc -dumpmachine 2>/dev/null || cc -dumpmachine 2>/dev/null)\" \"$RUSTH\" \"$LDD\" \"$(ls /lib/ld-musl-* 2>/dev/null | head -n1)\"",
                ],
                15000,
            ) {
                if out.status.success() {
                    exec_os = "linux".to_string();
                    exec_abi = "gnu".to_string();
                    for line in String::from_utf8_lossy(&out.stdout).lines() {
                        if let Some(v) = line.strip_prefix("O:").map(str::trim).filter(|s| !s.is_empty()) {
                            exec_os = v.to_ascii_lowercase();
                        } else if let Some(v) = line.strip_prefix("K:").map(str::trim).filter(|s| !s.is_empty()) {
                            exec_kernel_arch = Some(v.to_string());
                            exec_process_arch = Some(v.to_string());
                        } else if let Some(v) = line.strip_prefix("D:").map(str::trim).filter(|s| !s.is_empty()) {
                            exec_pkg_arch = Some(v.to_string());
                        } else if let Some(v) = line.strip_prefix("B:").map(str::trim) {
                            exec_long_bit = v.parse::<u8>().ok();
                        } else if let Some(v) = line.strip_prefix("R:").map(str::trim).filter(|s| !s.is_empty()) {
                            exec_release = Some(v.to_string());
                        } else if let Some(v) = line.strip_prefix("P:").map(str::trim).filter(|s| !s.is_empty()) {
                            c_runtime = Some("podman".to_string());
                            c_host = Some(v.to_string());
                        } else if let Some(v) = line.strip_prefix("E:").map(str::trim) {
                            c_emulated = v.eq_ignore_ascii_case("true");
                        } else if let Some(v) = line.strip_prefix("U:").map(str::trim).filter(|s| !s.is_empty()) {
                            c_builder = Some("buildah".to_string());
                            c_target = Some(v.to_string());
                        } else if let Some(v) = line.strip_prefix("C:").map(str::trim).filter(|s| !s.is_empty()) {
                            compiler_triple = Some(v.to_string());
                        } else if let Some(v) = line.strip_prefix("H:").map(str::trim).filter(|s| !s.is_empty()) {
                            if compiler_triple.is_none() {
                                compiler_triple = Some(v.to_string());
                            }
                        } else if let Some(v) = line.strip_prefix("L:").map(str::trim).filter(|s| !s.is_empty()) {
                            if v.to_ascii_lowercase().contains("musl") {
                                exec_abi = "musl".to_string();
                            }
                        } else if let Some(v) = line.strip_prefix("A:").map(str::trim).filter(|s| !s.is_empty()) {
                            if !v.is_empty() {
                                exec_abi = "musl".to_string();
                            }
                        }
                    }
                }
            }
        }

        return RawArchitectureProbe {
            host_os: "windows".to_string(),
            host_arch,
            host_process_arch: host_proc,
            host_detection_method: host_method,
            exec_os,
            exec_release,
            exec_kernel_arch,
            exec_dpkg_arch: exec_pkg_arch,
            exec_long_bit,
            exec_process_arch,
            exec_abi,
            cpu_capabilities: cpu_caps,
            compiler_target_triple: compiler_triple,
            container_runtime: c_runtime,
            container_builder: c_builder,
            container_host_arch: c_host,
            container_target_arch: c_target,
            container_emulation_enabled: c_emulated,
        };
    }

    // Native Linux / in-WSL Linux runtime detection (distribution-agnostic)
    let kernel_arch = super::probe_command_version("uname", &["-m"]);
    let os_raw = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    let os_rel = super::parse_os_release(&os_raw);
    let fam = super::classify_distro_family(&os_rel, None);
    let pkg_arch = match fam {
        super::LinuxDistroFamily::DebianLike | super::LinuxDistroFamily::RaspberryPiOs => {
            super::probe_command_version("dpkg", &["--print-architecture"])
        }
        super::LinuxDistroFamily::RhelFedora | super::LinuxDistroFamily::SuseLike => {
            super::probe_command_version("rpm", &["--eval", "%{_arch}"])
        }
        super::LinuxDistroFamily::AlpineMusl => {
            super::probe_command_version("apk", &["--print-arch"])
        }
        _ => super::probe_command_version("dpkg", &["--print-architecture"])
            .or_else(|| super::probe_command_version("rpm", &["--eval", "%{_arch}"]))
            .or_else(|| kernel_arch.clone()),
    };
    let long_bit =
        super::probe_command_version("getconf", &["LONG_BIT"]).and_then(|s| s.parse::<u8>().ok());
    let exec_release = os_rel.version_id.clone().or_else(|| {
        std::fs::read_to_string("/etc/debian_version")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    });
    let os_id = os_rel.id;
    let libc_detected = super::detect_libc_local();
    let exec_abi = if fam == super::LinuxDistroFamily::AlpineMusl || libc_detected.kind == "musl" {
        "musl".to_string()
    } else {
        "gnu".to_string()
    };

    let mut cpu_caps = Vec::new();
    if let Ok(cpuinfo) = std::fs::read_to_string("/proc/cpuinfo") {
        for line in cpuinfo.lines() {
            if let Some(rest) = line
                .strip_prefix("flags")
                .or_else(|| line.strip_prefix("Features"))
            {
                if let Some((_, val)) = rest.split_once(':') {
                    for flag in val.split_whitespace().take(32) {
                        cpu_caps.push(flag.to_string());
                    }
                    break;
                }
            }
        }
    }

    let compiler_triple = super::probe_command_version("gcc", &["-dumpmachine"])
        .or_else(|| super::probe_command_version("cc", &["-dumpmachine"]))
        .or_else(probe_rustc_host_triple);
    let (podman_arch, podman_emulated) = extract_podman_arch();
    let buildah_arch = extract_buildah_arch();

    RawArchitectureProbe {
        host_os: os_id.clone(),
        host_arch,
        host_process_arch: host_proc.clone(),
        host_detection_method: host_method,
        exec_os: os_id,
        exec_release,
        exec_kernel_arch: kernel_arch,
        exec_dpkg_arch: pkg_arch,
        exec_long_bit: long_bit,
        exec_process_arch: Some(host_proc),
        exec_abi,
        cpu_capabilities: cpu_caps,
        compiler_target_triple: compiler_triple,
        container_runtime: podman_arch.as_ref().map(|_| "podman".to_string()),
        container_builder: buildah_arch.as_ref().map(|_| "buildah".to_string()),
        container_host_arch: podman_arch,
        container_target_arch: buildah_arch,
        container_emulation_enabled: podman_emulated,
    }
}

pub fn discover_architecture_report(allow_emulation: bool) -> ArchitectureReport {
    let raw = probe_live_architecture();
    evaluate_architecture_probe(&raw, allow_emulation)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clean_probe(
        arch_kernel: &str,
        arch_deb: &str,
        bits: u8,
        triple: &str,
    ) -> RawArchitectureProbe {
        RawArchitectureProbe {
            host_os: "windows".to_string(),
            host_arch: arch_deb.to_string(),
            host_process_arch: arch_deb.to_string(),
            host_detection_method: "test_probe".to_string(),
            exec_os: "debian".to_string(),
            exec_release: Some("13".to_string()),
            exec_kernel_arch: Some(arch_kernel.to_string()),
            exec_dpkg_arch: Some(arch_deb.to_string()),
            exec_long_bit: Some(bits),
            exec_process_arch: Some(arch_kernel.to_string()),
            exec_abi: "gnu".to_string(),
            cpu_capabilities: vec!["neon".to_string()],
            compiler_target_triple: Some(triple.to_string()),
            container_runtime: Some("podman".to_string()),
            container_builder: Some("buildah".to_string()),
            container_host_arch: Some(arch_deb.to_string()),
            container_target_arch: Some(arch_deb.to_string()),
            container_emulation_enabled: false,
        }
    }

    #[test]
    fn canonical_normalization_separates_variants_and_rejects_unknown() {
        assert_eq!(CanonicalArch::parse("x86_64"), CanonicalArch::Amd64);
        assert_eq!(CanonicalArch::parse("amd64"), CanonicalArch::Amd64);
        assert_eq!(CanonicalArch::parse("aarch64"), CanonicalArch::Arm64);
        assert_eq!(CanonicalArch::parse("arm64"), CanonicalArch::Arm64);
        assert_eq!(CanonicalArch::parse("i686"), CanonicalArch::X86);
        assert_eq!(CanonicalArch::parse("i386"), CanonicalArch::X86);
        assert_eq!(CanonicalArch::parse("armv7l"), CanonicalArch::Armhf);
        assert_eq!(CanonicalArch::parse("armhf"), CanonicalArch::Armhf);
        assert_eq!(CanonicalArch::parse("armv5tel"), CanonicalArch::Armel);
        assert_eq!(CanonicalArch::parse("armel"), CanonicalArch::Armel);
        assert_eq!(CanonicalArch::parse("armv6l"), CanonicalArch::Armv6);
        assert_eq!(CanonicalArch::Armv6.oci_platform(), Some("linux/arm/v6"));
        assert_eq!(CanonicalArch::Armel.oci_platform(), Some("linux/arm/v5"));
        assert_eq!(
            CanonicalArch::Amd64.default_target_triple_for_abi("musl"),
            Some("x86_64-unknown-linux-musl")
        );
        assert_eq!(
            CanonicalArch::Armhf.default_target_triple_for_abi("musl"),
            Some("armv7-unknown-linux-musleabihf")
        );
        assert!(!CanonicalArch::parse("riscv64").is_supported());

        // Strict non-interchangeability across 32/64 and ARM ABI variants
        assert!(!CanonicalArch::Amd64.matches_tool_arch("i386"));
        assert!(!CanonicalArch::Arm64.matches_tool_arch("armhf"));
        assert!(!CanonicalArch::Armhf.matches_tool_arch("armel"));
        assert!(!CanonicalArch::Armhf.matches_tool_arch("armv6l"));
        assert!(!CanonicalArch::Armel.matches_tool_arch("armv6l"));
        assert!(CanonicalArch::Arm64.matches_tool_arch("noarch"));
        assert!(CanonicalArch::Amd64.matches_tool_arch("all"));
    }

    #[test]
    fn multi_layer_mismatches_trigger_fail_closed_gate() {
        // 1. Consistent ARM64 report passes
        let ok_probe = clean_probe("aarch64", "arm64", 64, "aarch64-linux-gnu");
        let ok_rep = evaluate_architecture_probe(&ok_probe, false);
        assert!(ok_rep.architecture_consistent);
        assert_eq!(ok_rep.canonical_target, "arm64");
        assert!(ArchitecturePreflightGate::validate(&ok_rep, PreflightPolicy::default()).is_ok());

        // 2. Host/process emulation mismatch (e.g. x86_64 emulated on ARM64 host)
        let mut emu_probe = clean_probe("aarch64", "arm64", 64, "aarch64-linux-gnu");
        emu_probe.host_process_arch = "amd64".to_string();
        let emu_rep = evaluate_architecture_probe(&emu_probe, false);
        assert!(emu_rep.host.emulated_process);
        assert!(ArchitecturePreflightGate::validate(&emu_rep, PreflightPolicy::default()).is_err());

        // 3. Debian kernel vs dpkg mismatch or bad bitness
        let mut deb_probe = clean_probe("aarch64", "amd64", 64, "aarch64-linux-gnu");
        deb_probe.exec_long_bit = Some(32);
        let deb_rep = evaluate_architecture_probe(&deb_probe, false);
        assert!(!deb_rep.architecture_consistent);
        assert!(ArchitecturePreflightGate::validate(&deb_rep, PreflightPolicy::default()).is_err());

        // 4. Container runtime arch conflict
        let mut ctr_probe = clean_probe("x86_64", "amd64", 64, "x86_64-linux-gnu");
        ctr_probe.container_host_arch = Some("arm64".to_string());
        let ctr_rep = evaluate_architecture_probe(&ctr_probe, false);
        assert!(!ctr_rep.architecture_consistent);
        assert!(ArchitecturePreflightGate::validate(
            &ctr_rep,
            PreflightPolicy {
                container: ContainerRequirement::Required,
                execution: ExecutionRequirement::Required,
                allow_emulation: false,
            },
        )
        .is_err());
    }

    #[test]
    fn elf_header_inspector_verifies_machine_and_arm_float_abi() {
        let mut elf_x64 = vec![0u8; 64];
        elf_x64[0..4].copy_from_slice(b"\x7fELF");
        elf_x64[4] = 2; // 64-bit
        elf_x64[5] = 1; // little endian
        elf_x64[18..20].copy_from_slice(&62u16.to_le_bytes()); // EM_X86_64
        assert_eq!(
            inspect_elf_header(&elf_x64),
            Some((CanonicalArch::Amd64, 64))
        );

        let mut elf_arm64 = elf_x64.clone();
        elf_arm64[18..20].copy_from_slice(&183u16.to_le_bytes()); // EM_AARCH64
        assert_eq!(
            inspect_elf_header(&elf_arm64),
            Some((CanonicalArch::Arm64, 64))
        );

        let mut elf_armhf = vec![0u8; 64];
        elf_armhf[0..4].copy_from_slice(b"\x7fELF");
        elf_armhf[4] = 1; // 32-bit
        elf_armhf[5] = 1;
        elf_armhf[18..20].copy_from_slice(&40u16.to_le_bytes()); // EM_ARM
        elf_armhf[36..40].copy_from_slice(&0x0000_0400u32.to_le_bytes()); // EF_ARM_ABI_FLOAT_HARD
        assert_eq!(
            inspect_elf_header(&elf_armhf),
            Some((CanonicalArch::Armhf, 32))
        );

        let mut elf_armel = elf_armhf.clone();
        elf_armel[36..40].copy_from_slice(&0x0000_0200u32.to_le_bytes()); // EF_ARM_ABI_FLOAT_SOFT
        assert_eq!(
            inspect_elf_header(&elf_armel),
            Some((CanonicalArch::Armel, 32))
        );

        let tmp_bin =
            std::env::temp_dir().join(format!("cuprum-elf-check-{}.bin", std::process::id()));
        std::fs::write(&tmp_bin, &elf_arm64).unwrap();
        assert!(ArchitecturePreflightGate::verify_elf_file_matches(
            "probe-bin",
            &tmp_bin,
            &CanonicalArch::Arm64
        )
        .is_ok());
        assert!(ArchitecturePreflightGate::verify_elf_file_matches(
            "probe-bin",
            &tmp_bin,
            &CanonicalArch::Amd64
        )
        .is_err());
        let _ = std::fs::remove_file(&tmp_bin);
    }

    #[test]
    fn p0_d_windows_and_linux_arch_reporting_contract_covers_all_eight_cases() {
        let host_only_policy = PreflightPolicy {
            container: ContainerRequirement::Skip,
            execution: ExecutionRequirement::AllowHostOnlyFallback,
            allow_emulation: false,
        };
        let strict_policy = PreflightPolicy::default();

        // 1. Windows x64 host + x64 process + WSL2 Debian amd64
        let c1 = evaluate_architecture_probe(
            &clean_probe("x86_64", "amd64", 64, "x86_64-linux-gnu"),
            false,
        );
        assert_eq!(c1.host.architecture, "amd64");
        assert_eq!(c1.host.process_architecture, "amd64");
        assert!(!c1.host.emulated_process);
        assert!(c1.linux_execution_available);
        assert_eq!(c1.linux_execution_status, "available");
        assert!(c1.execution.available);
        assert_eq!(c1.canonical_target, "amd64");
        assert!(c1.architecture_consistent);

        // 2. Windows ARM64 host + ARM64 process + WSL2 Debian arm64
        let c2 = evaluate_architecture_probe(
            &clean_probe("aarch64", "arm64", 64, "aarch64-linux-gnu"),
            false,
        );
        assert_eq!(c2.host.architecture, "arm64");
        assert!(!c2.host.emulated_process);
        assert!(c2.linux_execution_available);
        assert_eq!(c2.canonical_target, "arm64");

        // 3. Windows ARM64 host + emulated x64 process + WSL2 Debian arm64
        let mut c3_probe = clean_probe("aarch64", "arm64", 64, "aarch64-linux-gnu");
        c3_probe.host_process_arch = "amd64".into();
        let c3 = evaluate_architecture_probe(&c3_probe, false);
        assert_eq!(c3.host.architecture, "arm64");
        assert_eq!(c3.host.process_architecture, "amd64");
        assert!(c3.host.emulated_process);
        assert!(c3.linux_execution_available);
        assert!(ArchitecturePreflightGate::validate(&c3, strict_policy).is_err());

        // 4. Windows x64 host + WOW64 386 process + WSL2 Debian amd64
        let mut c4_probe = clean_probe("x86_64", "amd64", 64, "x86_64-linux-gnu");
        c4_probe.host_process_arch = "386".into();
        let c4 = evaluate_architecture_probe(&c4_probe, false);
        assert_eq!(c4.host.architecture, "amd64");
        assert_eq!(c4.host.process_architecture, "386");
        assert!(c4.host.emulated_process);
        assert!(c4.linux_execution_available);

        // 5. Windows x64 host + NO WSL2 guest -> host arch preserved, Linux execution cleanly unavailable
        let c5_probe = RawArchitectureProbe {
            host_os: "windows".into(),
            host_arch: "amd64".into(),
            host_process_arch: "amd64".into(),
            host_detection_method: "win32:IsWow64Process2".into(),
            exec_os: "linux-unavailable".into(),
            exec_release: None,
            exec_kernel_arch: None,
            exec_dpkg_arch: None,
            exec_long_bit: None,
            exec_process_arch: None,
            exec_abi: "unknown".into(),
            cpu_capabilities: vec![],
            compiler_target_triple: None,
            container_runtime: None,
            container_builder: None,
            container_host_arch: None,
            container_target_arch: None,
            container_emulation_enabled: false,
        };
        let c5 = evaluate_architecture_probe(&c5_probe, false);
        assert_eq!(c5.host.architecture, "amd64");
        assert_eq!(c5.host.process_architecture, "amd64");
        assert!(!c5.linux_execution_available);
        assert_eq!(c5.linux_execution_status, "unavailable");
        assert!(!c5.execution.available);
        assert_eq!(c5.execution.status, "unavailable");
        assert_eq!(c5.canonical_target, "undetected");
        assert!(!c5.architecture_consistent);
        assert!(ArchitecturePreflightGate::validate(&c5, strict_policy).is_err());
        assert_eq!(
            ArchitecturePreflightGate::validate(&c5, host_only_policy).unwrap(),
            CanonicalArch::Amd64
        );

        // 6. Windows ARM64 host + NO WSL2 guest -> host ARM64 preserved, Linux execution cleanly unavailable
        let mut c6_probe = c5_probe;
        c6_probe.host_arch = "arm64".into();
        c6_probe.host_process_arch = "arm64".into();
        let c6 = evaluate_architecture_probe(&c6_probe, false);
        assert_eq!(c6.host.architecture, "arm64");
        assert!(!c6.linux_execution_available);
        assert_eq!(c6.linux_execution_status, "unavailable");
        assert_eq!(c6.canonical_target, "undetected");
        assert_eq!(
            ArchitecturePreflightGate::validate(&c6, host_only_policy).unwrap(),
            CanonicalArch::Arm64
        );

        // 7. Native Linux x86_64
        let mut c7_probe = clean_probe("x86_64", "amd64", 64, "x86_64-linux-gnu");
        c7_probe.host_os = "debian".into();
        let c7 = evaluate_architecture_probe(&c7_probe, false);
        assert_eq!(c7.host.os, "debian");
        assert!(c7.linux_execution_available);
        assert_eq!(c7.canonical_target, "amd64");
        assert!(c7.architecture_consistent);

        // 8. Native Linux ARM64
        let mut c8_probe = clean_probe("aarch64", "arm64", 64, "aarch64-linux-gnu");
        c8_probe.host_os = "fedora".into();
        c8_probe.exec_os = "fedora".into();
        let c8 = evaluate_architecture_probe(&c8_probe, false);
        assert_eq!(c8.host.os, "fedora");
        assert!(c8.linux_execution_available);
        assert_eq!(c8.canonical_target, "arm64");
        assert!(c8.architecture_consistent);
    }
}
