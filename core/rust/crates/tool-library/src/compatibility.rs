use crate::tool_metadata::CatalogToolRecord;
use serde::{Deserialize, Serialize};
use version_discovery_engine::parse_version;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostTargetSpec {
    pub debian_release: String,
    pub architecture: String,
}

impl Default for HostTargetSpec {
    fn default() -> Self {
        let arch = match std::env::consts::ARCH {
            "x86_64" => "amd64",
            "aarch64" => "arm64",
            other => other,
        };
        Self {
            debian_release: "debian-13-trixie".to_string(),
            architecture: arch.to_string(),
        }
    }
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

    if !tool.compatibility.debian_versions.is_empty()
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

    if !tool.compatibility.architectures.is_empty()
        && !tool
            .compatibility
            .architectures
            .iter()
            .any(|a| a == &host.architecture || a == "noarch" || a == "any")
    {
        compatible = false;
        eligible = false;
        reasons.push(format!(
            "Host architecture `{}` not in supported architectures {:?}.",
            host.architecture, tool.compatibility.architectures
        ));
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
        || (lower.contains("debian") && (lower.contains("13") || lower.contains("trixie")))
    {
        return "debian-13-trixie".to_string();
    }
    if lower == "debian-12-bookworm"
        || (lower.contains("debian") && (lower.contains("12") || lower.contains("bookworm")))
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
