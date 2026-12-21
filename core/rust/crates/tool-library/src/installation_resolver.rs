use crate::catalog::{CatalogError, ToolCatalog};
use crate::compatibility::{assess_tool_compatibility, HostTargetSpec};
use crate::dependency_resolver::{
    resolve_tool_dependencies, resolve_tool_dependencies_for_arch, DependencyError,
};
use crate::registry::{
    delete_installed_tool, get_installed_tool, latest_rollback_candidate,
    list_all_installed_tool_records, record_update_history, upsert_installed_tool,
    InstalledToolRow, LibraryRegistryError, ToolUpdateHistoryRow,
};
use crate::tool_metadata::{CatalogToolRecord, ToolEditionOption};
pub use container_manager::{acquire_image_op_lock, acquire_image_op_lock_in, ImageOpLockGuard};
use container_manager::{
    validate_portable_containerfile, verify_containerfile_matches_schema, ContainerError,
    ContainerManager, LocalImageInfo, StagedBuildSpec,
};
use environment_engine::{discover_architecture_report, ArchitecturePreflightGate, CanonicalArch};
use jiff::Timestamp;
use registry_engine::RegistryStore;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;
use thiserror::Error;
use uuid::Uuid;
use version_discovery_engine::{
    compare_versions, get_version_state, parse_version, VersionComparison,
};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerificationAxes {
    pub source: String,
    pub install: String,
    pub version: String,
    pub runtime: String,
    #[serde(default)]
    pub architecture: String,
    pub hardware: String,
    pub license: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probe_command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probe_exit_code: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probe_output_excerpt: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeasuredVersionEvaluation {
    pub installed_version: Option<String>,
    pub install_axis: String,
    pub runtime_axis: String,
    pub version_axis: String,
    pub update_state: String,
    pub excerpt: Option<String>,
}

fn sanitize_version_candidate(raw_tok: &str, allow_integer_single: bool) -> Option<String> {
    let clean = raw_tok
        .split(|c: char| {
            c.is_whitespace()
                || matches!(
                    c,
                    ',' | ';' | '(' | ')' | '[' | ']' | '<' | '>' | '\'' | '"'
                )
        })
        .next()
        .unwrap_or("")
        .trim_matches(|c: char| matches!(c, ':' | '.' | '-' | '_'));
    let stripped = clean
        .strip_prefix('v')
        .or_else(|| clean.strip_prefix('V'))
        .unwrap_or(clean);
    if stripped.is_empty() || !stripped.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        return None;
    }
    if !allow_integer_single && !stripped.contains('.') {
        return None;
    }
    if parse_version(stripped).is_some() {
        Some(stripped.to_string())
    } else {
        None
    }
}

/// Extracts version using tool-specific extraction rules (e.g., `prefix:ngspice-`, `kv:version=`)
/// when declared, falling back strictly to measured probe banner tokens (never catalog versions).
pub fn extract_version_from_tool_probe(tool: &CatalogToolRecord, output: &str) -> Option<String> {
    if let Some(rule) = tool.version.version_extraction_rule.as_deref() {
        let lower_rule = rule.trim().to_ascii_lowercase();
        if let Some(prefix_raw) = rule
            .trim()
            .strip_prefix("prefix:")
            .or_else(|| rule.trim().strip_prefix("kv:"))
        {
            let needle = prefix_raw.to_ascii_lowercase();
            for line in output.lines() {
                let low = line.to_ascii_lowercase();
                if let Some(pos) = low.find(&needle) {
                    let rest = &line[pos + prefix_raw.len()..];
                    let trimmed = rest
                        .trim_start_matches(|c: char| c.is_whitespace() || c == '=' || c == ':');
                    if let Some(tok) = sanitize_version_candidate(trimmed, true) {
                        return Some(tok);
                    }
                }
            }
            // Explicit rule configured but output failed to match it cleanly
            return None;
        } else if lower_rule == "allow_single_after_tool_name" {
            let name_needle = tool.name.to_ascii_lowercase();
            let id_needle = tool.id.to_ascii_lowercase();
            for line in output.lines() {
                let low = line.to_ascii_lowercase();
                for needle in [&name_needle, &id_needle] {
                    if let Some(pos) = low.find(needle.as_str()) {
                        let rest = &line[pos + needle.len()..];
                        let trimmed = rest.trim_start_matches(|c: char| {
                            c.is_whitespace() || matches!(c, '-' | '_' | ':' | '/')
                        });
                        if let Some(tok) = sanitize_version_candidate(trimmed, true) {
                            return Some(tok);
                        }
                    }
                }
            }
        }
    }
    extract_version_from_probe_output(output)
}

pub fn extract_version_from_probe_output(output: &str) -> Option<String> {
    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        for tok in trimmed.split(|c: char| {
            c.is_whitespace()
                || matches!(
                    c,
                    ',' | ';' | '(' | ')' | '[' | ']' | '<' | '>' | '\'' | '"'
                )
        }) {
            if let Some(v) = sanitize_version_candidate(tok, false) {
                return Some(v);
            }
        }
    }
    None
}

/// Evaluates measured verification probe output strictly:
/// - Never falls back to requested `target_version` or catalog `latest_available_version`
/// - Fails when exit code != 0
/// - Fails when an explicit `requested_version` cannot be confirmed or mismatches measured output
/// - Preserves `version_unverified` with `installed_version: None` when an unpinned probe exits 0
///   but emits empty or unparseable output.
pub fn evaluate_probe_version_outcome(
    tool: &CatalogToolRecord,
    verify_cmd: Option<&str>,
    probe_output: Option<&str>,
    exit_code: i32,
    requested_version: Option<&str>,
) -> Result<MeasuredVersionEvaluation, InstallationError> {
    if exit_code != 0 {
        return Err(InstallationError::VerificationFailed {
            tool_id: tool.id.clone(),
            message: format!(
                "Verification probe `{}` failed with exit code {exit_code}.",
                verify_cmd.unwrap_or("<probe>")
            ),
        });
    }
    let trimmed = probe_output.map(str::trim).unwrap_or("");
    let excerpt = if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.lines().take(2).collect::<Vec<_>>().join(" | "))
    };
    let parsed_measured = if trimmed.is_empty() {
        None
    } else {
        extract_version_from_tool_probe(tool, trimmed)
    };

    if let Some(req) = requested_version {
        match parsed_measured {
            Some(ref meas) if version_matches_target(meas, req) => {}
            Some(meas) => {
                return Err(InstallationError::VerificationFailed {
                    tool_id: tool.id.clone(),
                    message: format!(
                        "Verified version `{meas}` does not match requested target version `{req}`."
                    ),
                });
            }
            None => {
                return Err(InstallationError::VerificationFailed {
                    tool_id: tool.id.clone(),
                    message: format!(
                        "Cannot confirm requested version `{req}` because verification probe output contained no parseable version."
                    ),
                });
            }
        }
    }

    let (installed_version, version_axis, update_state) = match parsed_measured {
        Some(meas) => (
            Some(meas),
            "version_verified".to_string(),
            "up_to_date".to_string(),
        ),
        None => (
            None,
            "version_unverified".to_string(),
            "version_unverified".to_string(),
        ),
    };

    Ok(MeasuredVersionEvaluation {
        installed_version,
        install_axis: "installation_verified".to_string(),
        runtime_axis: "runtime_verified".to_string(),
        version_axis,
        update_state,
        excerpt,
    })
}

fn version_matches_target(measured: &str, requested: &str) -> bool {
    let norm = |s: &str| {
        s.trim()
            .strip_prefix('v')
            .or_else(|| s.trim().strip_prefix('V'))
            .unwrap_or(s.trim())
            .to_ascii_lowercase()
    };
    let m = norm(measured);
    let r = norm(requested);
    if m == r
        || m.starts_with(&format!("{r}."))
        || m.starts_with(&format!("{r}-"))
        || r.starts_with(&format!("{m}."))
        || r.starts_with(&format!("{m}-"))
        || r.starts_with(&format!("{m}+"))
    {
        return true;
    }
    compare_versions(&m, &r) == VersionComparison::Same
}

#[derive(Debug, Error)]
pub enum InstallationError {
    #[error(transparent)]
    Catalog(#[from] CatalogError),
    #[error(transparent)]
    Registry(#[from] LibraryRegistryError),
    #[error(transparent)]
    Dependency(#[from] DependencyError),
    #[error(transparent)]
    Container(#[from] ContainerError),
    #[error("compatibility blocked for `{tool_id}`: {reasons:?}")]
    Incompatible {
        tool_id: String,
        reasons: Vec<String>,
    },
    #[error("edition selection required for `{tool_id}` (default `{default_edition}`)")]
    EditionSelectionRequired {
        tool_id: String,
        default_edition: String,
        editions: Vec<ToolEditionOption>,
    },
    #[error(
        "commercial license confirmation required for `{tool_id}` edition `{edition}`: {message}"
    )]
    LicenseRequired {
        tool_id: String,
        edition: String,
        message: String,
        sales_url: Option<String>,
        faq_url: Option<String>,
    },
    #[error("installation verification failed for `{tool_id}`: {message}")]
    VerificationFailed { tool_id: String, message: String },
    #[error("tool `{tool_id}` is not installed")]
    NotInstalled { tool_id: String },
    #[error(
        "cannot uninstall `{tool_id}` because installed tools depend on it: {dependents:?} (pass `force=true` to override)"
    )]
    ReverseDependencyBlocked {
        tool_id: String,
        dependents: Vec<String>,
    },
    #[error("cannot mutate `{tool_id}` while active jobs are running: {job_ids:?}")]
    ActiveJobsBlocked {
        tool_id: String,
        job_ids: Vec<String>,
    },
    #[error("rollback unavailable for `{tool_id}`: {reason}")]
    RollbackUnavailable { tool_id: String, reason: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolLifecycleState {
    Cataloged,
    QueuedInstall,
    ResolvingDependencies,
    ProvisioningImage,
    VerifyingProbe,
    Installed,
    Outdated,
    Upgrading,
    RollingBack,
    FailedPreservedPrior,
    Uninstalled,
}

impl ToolLifecycleState {
    pub fn from_install_status(
        installed: bool,
        update_available: bool,
        reconcile_needed: bool,
        install_state: &str,
    ) -> Self {
        match install_state {
            "uninstalled" => Self::Uninstalled,
            "failed_preserved_prior" => Self::FailedPreservedPrior,
            "rolling_back" => Self::RollingBack,
            "upgrading" => Self::Upgrading,
            "verifying_probe" => Self::VerifyingProbe,
            "provisioning_image" => Self::ProvisioningImage,
            "resolving_dependencies" => Self::ResolvingDependencies,
            "queued_install" => Self::QueuedInstall,
            _ if installed && !reconcile_needed && update_available => Self::Outdated,
            _ if installed && !reconcile_needed => Self::Installed,
            _ => Self::Cataloged,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[repr(u8)]
pub enum VerificationLevel {
    Level0Metadata = 0,
    Level1SourceReachable = 1,
    Level2ArtifactDigestVerified = 2,
    Level3InstalledVersionProbed = 3,
    Level4WorkloadExecuted = 4,
    Level5IndependentlyReproduced = 5,
}

impl VerificationLevel {
    pub fn as_u8(self) -> u8 {
        self as u8
    }

    pub fn infer_from_axes(axes: Option<&VerificationAxes>, installed: bool) -> u8 {
        let Some(ax) = axes else {
            return if installed { 2 } else { 0 };
        };
        if ax.install == "installation_verified"
            && ax.runtime == "runtime_verified"
            && ax.version == "version_verified"
        {
            3
        } else if ax.install == "installation_verified" {
            2
        } else if ax.source.eq_ignore_ascii_case("VERIFIED") {
            1
        } else {
            0
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolUninstallOutcome {
    pub tool_id: String,
    pub executed: bool,
    pub removed_db_record: bool,
    pub removed_image: bool,
    pub reverse_dependents: Vec<String>,
    pub lifecycle_state: ToolLifecycleState,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolRollbackOutcome {
    pub tool_id: String,
    pub executed: bool,
    pub current_version: Option<String>,
    pub target_version: Option<String>,
    pub target_digest: Option<String>,
    pub container_image: String,
    pub lifecycle_state: ToolLifecycleState,
    pub verification_level: u8,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallAction {
    ReusedExisting,
    InstallRequired,
    UpdateAvailable,
    Installed,
    Updated,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolStatusSummary {
    pub tool_id: String,
    pub name: String,
    pub installed: bool,
    pub installed_version: Option<String>,
    pub latest_available_version: Option<String>,
    pub update_available: bool,
    pub install_state: String,
    pub container_image: String,
    pub container_digest: Option<String>,
    pub compatible: bool,
    pub compatibility_reasons: Vec<String>,
    pub action: InstallAction,
    pub dependencies: Vec<String>,
    pub verification_passed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed_edition: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub available_editions: Vec<ToolEditionOption>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version_verification_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verification_axes: Option<VerificationAxes>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lifecycle_state: Option<ToolLifecycleState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verification_level: Option<u8>,
    pub message: String,
}

#[derive(Debug, Clone, Default)]
pub struct ProvisionResult {
    pub installed_version: Option<String>,
    pub container_image: String,
    pub image_digest: String,
    pub image_id: Option<String>,
    pub manifest_digest: Option<String>,
    pub image_architecture: Option<String>,
    pub container_size_bytes: Option<u64>,
    pub container_runtime_version: Option<String>,
    pub verification_passed: bool,
    pub verified_version_output: Option<String>,
    pub verification_axes: Option<VerificationAxes>,
    pub notes: String,
}

pub trait ToolProvisioner: Send + Sync {
    fn list_local_images(&mut self) -> Vec<LocalImageInfo>;
    fn build_and_verify_tool(
        &mut self,
        tool: &CatalogToolRecord,
        target_version: Option<&str>,
    ) -> Result<ProvisionResult, InstallationError>;
    fn build_and_verify_tool_for_arch(
        &mut self,
        tool: &CatalogToolRecord,
        target_version: Option<&str>,
        _host: &HostTargetSpec,
    ) -> Result<ProvisionResult, InstallationError> {
        self.build_and_verify_tool(tool, target_version)
    }
    fn acquire_tool_lock(
        &self,
        _tool_id: &str,
    ) -> Result<Option<ImageOpLockGuard>, InstallationError> {
        Ok(None)
    }
    fn build_and_verify_tool_for_arch_locked(
        &mut self,
        tool: &CatalogToolRecord,
        target_version: Option<&str>,
        host: &HostTargetSpec,
        _lock_held: bool,
    ) -> Result<ProvisionResult, InstallationError> {
        self.build_and_verify_tool_for_arch(tool, target_version, host)
    }
    fn remove_tool_image(&mut self, _image_ref: &str) -> Result<(), InstallationError> {
        Ok(())
    }
    fn restore_tool_backup_image(
        &mut self,
        _backup_ref: &str,
        _target_ref: &str,
        _tool: &CatalogToolRecord,
        _target_version: Option<&str>,
        _host: &HostTargetSpec,
    ) -> Result<ProvisionResult, InstallationError> {
        Err(InstallationError::RollbackUnavailable {
            tool_id: _tool.id.clone(),
            reason: "Current provisioner does not support container image backup restoration."
                .to_string(),
        })
    }
}

pub struct LiveContainerProvisioner<'a> {
    pub containers: &'a mut ContainerManager,
    pub repo_root: &'a Path,
}

impl<'a> LiveContainerProvisioner<'a> {
    fn build_and_verify_with_target(
        &mut self,
        tool: &CatalogToolRecord,
        target_version: Option<&str>,
        target_arch_opt: Option<&CanonicalArch>,
    ) -> Result<ProvisionResult, InstallationError> {
        self.build_and_verify_with_target_locked(tool, target_version, target_arch_opt, false)
    }

    fn build_and_verify_with_target_locked(
        &mut self,
        tool: &CatalogToolRecord,
        target_version: Option<&str>,
        target_arch_opt: Option<&CanonicalArch>,
        lock_already_held: bool,
    ) -> Result<ProvisionResult, InstallationError> {
        if let Some(prop) = &tool.proprietary_restrictions {
            if prop.is_proprietary && !prop.redistribution_allowed {
                return Err(InstallationError::VerificationFailed {
                    tool_id: tool.id.clone(),
                    message:
                        "Proprietary tool redistribution is blocked; vendor installer required."
                            .to_string(),
                });
            }
        }
        if let Some(cond) = &tool.installation_conditions {
            if let Some(reason) = cond.blocked_reason.as_deref() {
                return Err(InstallationError::Incompatible {
                    tool_id: tool.id.clone(),
                    reasons: vec![reason.to_string()],
                });
            }
        }
        if let Some(pod) = &tool.pod_spec {
            if !pod.pod_buildable {
                return Err(InstallationError::Incompatible {
                    tool_id: tool.id.clone(),
                    reasons: vec![
                        "Schema pod_spec marks this tool non-buildable (`pod_buildable=false`)."
                            .to_string(),
                    ],
                });
            }
        }
        let default_arch = match target_arch_opt {
            Some(a) => a.clone(),
            None => CanonicalArch::parse(&discover_architecture_report(false).canonical_target),
        };
        let target_arch = &default_arch;
        ArchitecturePreflightGate::check_tool_support(
            &tool.id,
            target_arch,
            &tool.compatibility.architectures,
        )
        .map_err(|e| InstallationError::Incompatible {
            tool_id: tool.id.clone(),
            reasons: vec![e.to_string()],
        })?;
        let cat_image = tool
            .installation
            .container_image
            .as_deref()
            .unwrap_or("localhost/cuprum-tcad")
            .trim_start_matches("localhost/")
            .split(':')
            .next()
            .unwrap_or("cuprum-tcad")
            .to_string();
        let (cf, is_per_tool) =
            ContainerManager::resolve_containerfile_for_tool(self.repo_root, &cat_image, &tool.id);
        validate_portable_containerfile(&cf, false)?;
        let expected_pod_sha = tool.pod_spec.as_ref().map(|p| p.pod_spec_sha256.as_str());
        let expected_schema_sha = ToolCatalog::read_pod_schema_sha256(self.repo_root);
        verify_containerfile_matches_schema(
            &cf,
            expected_schema_sha.as_deref(),
            expected_pod_sha,
            is_per_tool,
        )?;
        // Strict per-tool isolation: build/manage every tool under an isolated per-tool OCI ref so
        // sibling tools sharing a category Containerfile never clobber or poison each other.
        let image_base = format!("localhost/cuprum-tool-{}", tool.id.replace('_', "-"));
        let image_ref = format!("{image_base}:latest");

        let _lock = if lock_already_held {
            None
        } else {
            Some(acquire_image_op_lock(&format!("tool-{}", tool.id))?)
        };
        let _cleaned_staging = ContainerManager::cleanup_dangling_staging_tags(&image_base);
        let existing_images = self.containers.inspect_local_images().unwrap_or_default();
        let existing_img = existing_images.iter().find(|img| {
            img.image_name == image_ref
                && ArchitecturePreflightGate::check_image_platform(
                    &img.image_name,
                    img.os.as_deref(),
                    img.architecture.as_deref(),
                    target_arch,
                )
                .is_ok()
        });

        let verify_cmd = tool
            .verification_command
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| InstallationError::VerificationFailed {
                tool_id: tool.id.clone(),
                message: "Cannot mark container tool installed/verified without a non-empty `verification_command`.".to_string(),
            })?;

        let mut probed_output_full: Option<String> = None;
        let mut reused_image_only = false;
        let mut staged_iid: Option<String> = None;

        if target_version.is_none() && existing_img.is_some() {
            if let Ok(probed_full) =
                ContainerManager::verify_tool_in_image_full(&image_ref, verify_cmd)
            {
                if evaluate_probe_version_outcome(
                    tool,
                    Some(verify_cmd),
                    Some(&probed_full),
                    0,
                    target_version,
                )
                .is_ok()
                {
                    probed_output_full = Some(probed_full);
                    reused_image_only = true;
                }
            }
        }

        if !reused_image_only {
            let ctx = cf.parent().unwrap_or(self.repo_root);
            let backup_ref = format!("{image_base}:pre-update");
            let prior_id = self
                .containers
                .snapshot_image_immutable(&image_ref, &backup_ref)?;

            static STAGE_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let seq = STAGE_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let staged_ref = format!("{image_base}:staging-{}-{seq}", std::process::id());

            let cf_text = std::fs::read_to_string(&cf).unwrap_or_default();
            let mut build_args: Vec<(&str, &str)> = Vec::new();
            let ver_arg = target_version.or(tool.version.latest_available_version.as_deref());
            if let Some(v) = ver_arg {
                if cf_text.contains("ARG TOOL_VERSION") {
                    build_args.push(("TOOL_VERSION", v));
                }
            }
            if cf_text.contains("ARG OVITO_PACKAGE") {
                let pkg = tool
                    .installation
                    .package_name
                    .as_deref()
                    .filter(|p| !p.is_empty())
                    .unwrap_or("ovito-basic");
                build_args.push(("OVITO_PACKAGE", pkg));
            }

            let rollback_or_cleanup = |err_msg: String, promoted: bool| -> InstallationError {
                ContainerManager::remove_image_tag(&staged_ref);
                if let Some(prev_id) = prior_id.as_deref() {
                    let live_id = self
                        .containers
                        .inspect_image_identity(&image_ref)
                        .ok()
                        .and_then(|i| i.image_id);
                    if live_id.as_deref() != Some(prev_id) {
                        if let Err(rb_err) = ContainerManager::restore_image_tag_for_arch(
                            &backup_ref,
                            &image_ref,
                            target_arch,
                        ) {
                            return InstallationError::VerificationFailed {
                                tool_id: tool.id.clone(),
                                message: format!("{err_msg}; ROLLBACK ALSO FAILED: {rb_err}"),
                            };
                        }
                    } else {
                        ContainerManager::remove_image_tag(&backup_ref);
                    }
                } else if promoted {
                    ContainerManager::remove_image_tag(&image_ref);
                }
                InstallationError::VerificationFailed {
                    tool_id: tool.id.clone(),
                    message: err_msg,
                }
            };

            let mut extra_labels: Vec<(&str, &str)> = Vec::new();
            if let Some(s) = expected_schema_sha.as_deref() {
                extra_labels.push(("org.cuprum.schema_sha256", s));
            }
            if let Some(p) = expected_pod_sha {
                if !p.is_empty() {
                    extra_labels.push(("org.cuprum.pod_spec_sha256", p));
                }
            }

            let build_spec = StagedBuildSpec {
                build_args: &build_args,
                labels: &extra_labels,
                target_arch: Some(target_arch),
                timeout: Duration::from_secs(1200),
            };
            let (_plan, res, built_iid) = match self
                .containers
                .build_image_for_arch_staged_with_spec(&staged_ref, &cf, ctx, &build_spec)
            {
                Ok(v) => v,
                Err(err) => return Err(rollback_or_cleanup(err.to_string(), false)),
            };
            if res.exit_code != 0 {
                return Err(rollback_or_cleanup(res.stderr, false));
            }
            staged_iid = built_iid;

            match self.containers.inspect_image_platform(&staged_ref) {
                Ok((built_os, built_arch)) => {
                    if let Err(arch_err) = ArchitecturePreflightGate::check_image_platform(
                        &staged_ref,
                        built_os.as_deref(),
                        built_arch.as_deref(),
                        target_arch,
                    ) {
                        return Err(rollback_or_cleanup(arch_err.to_string(), false));
                    }
                }
                Err(insp_err) => {
                    return Err(rollback_or_cleanup(
                        format!("Failed to inspect built image platform: {insp_err}"),
                        false,
                    ));
                }
            }

            match ContainerManager::verify_tool_in_image_full(&staged_ref, verify_cmd) {
                Ok(out) => {
                    if let Err(ver_err) = evaluate_probe_version_outcome(
                        tool,
                        Some(verify_cmd),
                        Some(&out),
                        0,
                        target_version,
                    ) {
                        return Err(rollback_or_cleanup(ver_err.to_string(), false));
                    }
                    probed_output_full = Some(out);
                }
                Err(e) => {
                    return Err(rollback_or_cleanup(e.to_string(), false));
                }
            }

            if let Err(prom_err) = ContainerManager::promote_staged_image(&staged_ref, &image_ref) {
                return Err(rollback_or_cleanup(prom_err.to_string(), false));
            }
            let post_promote_ok = self
                .containers
                .inspect_image_identity(&image_ref)
                .ok()
                .and_then(|id_info| id_info.image_id);
            match (&post_promote_ok, &staged_iid) {
                (Some(live), Some(expected)) if live != expected => {
                    return Err(rollback_or_cleanup(
                        format!(
                            "Post-promote identity mismatch on `{image_ref}`: got `{live}`, expected `{expected}`."
                        ),
                        true,
                    ));
                }
                (None, None) => {
                    return Err(rollback_or_cleanup(
                        format!("Failed to obtain immutable SHA-256 image ID for `{image_ref}`."),
                        true,
                    ));
                }
                _ => {}
            }

            ContainerManager::remove_image_tag(&staged_ref);
            if prior_id.is_some() {
                // Keep `<image_base>:pre-update` snapshot intact so post-commit `rollback_tool`
                // can restore the prior verified OCI image if regression is detected later.
            }
        }

        let live_identity = self.containers.inspect_image_identity(&image_ref).ok();
        let images = self.containers.inspect_local_images().unwrap_or_default();
        let img_info = live_identity
            .as_ref()
            .or_else(|| images.iter().find(|img| img.image_name == image_ref));
        let real_image_id = img_info
            .and_then(|i| i.image_id.clone())
            .or(staged_iid)
            .ok_or_else(|| InstallationError::VerificationFailed {
                tool_id: tool.id.clone(),
                message: format!("Failed to obtain immutable SHA-256 image ID for `{image_ref}`."),
            })?;
        let manifest_digest = img_info.and_then(|i| i.manifest_digest.clone());
        let canonical_digest = manifest_digest
            .clone()
            .unwrap_or_else(|| real_image_id.clone());

        let eval = evaluate_probe_version_outcome(
            tool,
            Some(verify_cmd),
            probed_output_full.as_deref(),
            0,
            target_version,
        )?;
        let axes = VerificationAxes {
            source: tool.verification_status.clone(),
            install: eval.install_axis.clone(),
            version: eval.version_axis.clone(),
            runtime: eval.runtime_axis.clone(),
            architecture: "architecture_verified".to_string(),
            hardware: if tool.compatibility.gpu_required
                || tool.compatibility.hardware_access_required
            {
                "checked_per_host".to_string()
            } else {
                "hardware_not_tested".to_string()
            },
            license: if tool
                .proprietary_restrictions
                .as_ref()
                .is_some_and(|p| p.is_proprietary)
            {
                "proprietary_gated".to_string()
            } else {
                "open_or_confirmed".to_string()
            },
            probe_command: Some(verify_cmd.to_string()),
            probe_exit_code: Some(0),
            probe_output_excerpt: eval.excerpt.clone(),
        };

        self.containers.track_installed_tool(&cat_image, &tool.id);

        let action_verb = if reused_image_only {
            "Reused & verified existing container image"
        } else {
            "Built and verified staged container image"
        };
        let notes = match eval.excerpt.as_deref() {
            Some(out) => {
                format!(
                    "{action_verb} `{image_ref}` (image_id `{real_image_id}`; version={}; probe: {out}).",
                    eval.version_axis
                )
            }
            None => format!(
                "{action_verb} `{image_ref}` (image_id `{real_image_id}`; version={}).",
                eval.version_axis
            ),
        };

        Ok(ProvisionResult {
            installed_version: eval.installed_version,
            container_image: image_ref,
            image_digest: canonical_digest,
            image_id: Some(real_image_id),
            manifest_digest,
            image_architecture: img_info.and_then(|i| i.architecture.clone()),
            container_size_bytes: img_info.and_then(|i| i.size_bytes),
            container_runtime_version: ContainerManager::probe_podman_version(),
            verification_passed: true,
            verified_version_output: probed_output_full,
            verification_axes: Some(axes),
            notes,
        })
    }
}

impl<'a> ToolProvisioner for LiveContainerProvisioner<'a> {
    fn list_local_images(&mut self) -> Vec<LocalImageInfo> {
        self.containers.inspect_local_images().unwrap_or_default()
    }

    fn build_and_verify_tool(
        &mut self,
        tool: &CatalogToolRecord,
        target_version: Option<&str>,
    ) -> Result<ProvisionResult, InstallationError> {
        self.build_and_verify_with_target(tool, target_version, None)
    }

    fn build_and_verify_tool_for_arch(
        &mut self,
        tool: &CatalogToolRecord,
        target_version: Option<&str>,
        host: &HostTargetSpec,
    ) -> Result<ProvisionResult, InstallationError> {
        let arch = host.canonical_arch();
        self.build_and_verify_with_target_locked(tool, target_version, Some(&arch), false)
    }

    fn acquire_tool_lock(
        &self,
        tool_id: &str,
    ) -> Result<Option<ImageOpLockGuard>, InstallationError> {
        Ok(Some(acquire_image_op_lock(&format!("tool-{tool_id}"))?))
    }

    fn build_and_verify_tool_for_arch_locked(
        &mut self,
        tool: &CatalogToolRecord,
        target_version: Option<&str>,
        host: &HostTargetSpec,
        lock_held: bool,
    ) -> Result<ProvisionResult, InstallationError> {
        let arch = host.canonical_arch();
        self.build_and_verify_with_target_locked(tool, target_version, Some(&arch), lock_held)
    }

    fn remove_tool_image(&mut self, image_ref: &str) -> Result<(), InstallationError> {
        let base = image_ref
            .rsplit_once(':')
            .filter(|(b, t)| !b.is_empty() && !t.contains('/'))
            .map(|(b, _)| b)
            .unwrap_or(image_ref);
        ContainerManager::remove_image_tag(image_ref);
        ContainerManager::remove_image_tag(&format!("{base}:pre-update"));
        Ok(())
    }

    fn restore_tool_backup_image(
        &mut self,
        backup_ref: &str,
        target_ref: &str,
        tool: &CatalogToolRecord,
        target_version: Option<&str>,
        host: &HostTargetSpec,
    ) -> Result<ProvisionResult, InstallationError> {
        let target_arch = host.canonical_arch();
        ContainerManager::restore_image_tag_for_arch(backup_ref, target_ref, &target_arch)
            .map_err(|e| InstallationError::RollbackUnavailable {
                tool_id: tool.id.clone(),
                reason: format!("Failed restoring `{backup_ref}` -> `{target_ref}`: {e}"),
            })?;
        let verify_cmd = tool
            .verification_command
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| InstallationError::RollbackUnavailable {
                tool_id: tool.id.clone(),
                reason: "Missing `verification_command` on rolled-back tool".to_string(),
            })?;
        let probed =
            ContainerManager::verify_tool_in_image_full(target_ref, verify_cmd).map_err(|e| {
                InstallationError::VerificationFailed {
                    tool_id: tool.id.clone(),
                    message: format!("Post-rollback probe failed on `{target_ref}`: {e}"),
                }
            })?;
        let eval = evaluate_probe_version_outcome(
            tool,
            Some(verify_cmd),
            Some(&probed),
            0,
            target_version,
        )?;
        let id_info = self
            .containers
            .inspect_image_identity(target_ref)
            .map_err(|e| InstallationError::VerificationFailed {
                tool_id: tool.id.clone(),
                message: format!("Failed reading rolled-back image identity: {e}"),
            })?;
        let real_id =
            id_info
                .image_id
                .clone()
                .ok_or_else(|| InstallationError::VerificationFailed {
                    tool_id: tool.id.clone(),
                    message: format!("Missing immutable SHA-256 image ID for `{target_ref}`."),
                })?;
        let canonical_digest = id_info
            .manifest_digest
            .clone()
            .unwrap_or_else(|| real_id.clone());
        Ok(ProvisionResult {
            installed_version: eval.installed_version,
            container_image: target_ref.to_string(),
            image_digest: canonical_digest,
            image_id: Some(real_id),
            manifest_digest: id_info.manifest_digest,
            image_architecture: id_info.architecture,
            container_size_bytes: id_info.size_bytes,
            container_runtime_version: ContainerManager::probe_podman_version(),
            verification_passed: true,
            verified_version_output: Some(probed),
            verification_axes: Some(VerificationAxes {
                source: tool.verification_status.clone(),
                install: eval.install_axis,
                version: eval.version_axis,
                runtime: eval.runtime_axis,
                architecture: "architecture_verified".to_string(),
                hardware: "hardware_not_tested".to_string(),
                license: "open_or_confirmed".to_string(),
                probe_command: Some(verify_cmd.to_string()),
                probe_exit_code: Some(0),
                probe_output_excerpt: eval.excerpt,
            }),
            notes: format!("Restored `{target_ref}` from snapshot `{backup_ref}`."),
        })
    }
}

pub fn inspect_tool_status(
    conn: &Connection,
    catalog: &ToolCatalog,
    registry_opt: Option<&RegistryStore>,
    local_images: &[LocalImageInfo],
    host: &HostTargetSpec,
    tool_id: &str,
) -> Result<ToolStatusSummary, InstallationError> {
    let tool = catalog.get_tool(tool_id)?;
    let target_arch = host.canonical_arch();
    let existing = get_installed_tool(conn, tool_id)?;
    let vstate = get_version_state(conn, tool_id).ok().flatten();

    let installed_version = existing.as_ref().and_then(|r| r.installed_version.clone());
    let latest_available = vstate
        .as_ref()
        .and_then(|s| s.latest_available_version.clone())
        .or_else(|| tool.version.latest_available_version.clone());

    let mut compat = assess_tool_compatibility(
        tool,
        host,
        installed_version.as_deref(),
        latest_available.as_deref(),
    );
    let deps_ordered = match resolve_tool_dependencies_for_arch(
        catalog,
        registry_opt,
        std::slice::from_ref(&tool.id),
        Some(&target_arch),
        &HashMap::new(),
    ) {
        Ok(res) => res.ordered_tool_ids,
        Err(err) => {
            if matches!(
                err,
                DependencyError::Resolver(
                    resolver_engine::ResolverError::DependencyArchitectureMismatch { .. }
                )
            ) {
                compat.compatible = false;
                compat.eligible_for_automated_update = false;
                compat.reasons.push(err.to_string());
                resolve_tool_dependencies(
                    catalog,
                    registry_opt,
                    std::slice::from_ref(&tool.id),
                    &HashMap::new(),
                )
                .map(|r| r.ordered_tool_ids)
                .unwrap_or_else(|_| vec![tool.id.clone()])
            } else {
                return Err(InstallationError::Dependency(err));
            }
        }
    };

    let default_image = format!(
        "{}:{}",
        tool.installation
            .container_image
            .as_deref()
            .unwrap_or("localhost/cuprum-tcad"),
        tool.installation
            .container_tag
            .as_deref()
            .unwrap_or("latest")
    );
    let image_ref = existing
        .as_ref()
        .map(|e| e.container_image.clone())
        .unwrap_or(default_image);

    let matched_local = local_images.iter().find(|img| img.image_name == image_ref);

    let update_available = match (installed_version.as_deref(), latest_available.as_deref()) {
        (Some(inst), Some(avail)) => compare_versions(inst, avail) == VersionComparison::Newer,
        _ => vstate.as_ref().is_some_and(|s| s.update_available),
    };

    if let (Some(rec), Some(img)) = (&existing, matched_local) {
        let is_synthetic = |d: &str| matches!(d.trim(), "" | "local-built" | "local-untagged");
        let rec_dig = rec.image_id.as_deref().or(rec.image_digest.as_deref());
        let img_dig = img
            .manifest_digest
            .as_deref()
            .or(img.image_id.as_deref())
            .or(img.digest.as_deref());
        let digest_ok = match (rec_dig, img_dig) {
            (Some(a), Some(b)) => !is_synthetic(a) && !is_synthetic(b) && a == b,
            _ => false,
        };
        let stored_arch_ok = rec.target_architecture.as_deref().is_none_or(|a| {
            a.eq_ignore_ascii_case("noarch")
                || a.eq_ignore_ascii_case("all")
                || CanonicalArch::parse(a) == target_arch
        }) && rec
            .image_architecture
            .as_deref()
            .is_none_or(|a| CanonicalArch::parse(a) == target_arch);
        let platform_res = ArchitecturePreflightGate::check_image_platform(
            &img.image_name,
            img.os.as_deref(),
            img.architecture.as_deref(),
            &target_arch,
        );
        let stored_axes: Option<VerificationAxes> = rec
            .verification_status_json
            .as_deref()
            .and_then(|raw| serde_json::from_str(raw).ok());
        let version_verified = rec.installed_version.is_some()
            && rec.update_state != "version_unverified"
            && stored_axes
                .as_ref()
                .is_none_or(|ax| ax.version != "version_unverified");
        if rec.install_state == "installed"
            && !rec.reconcile_needed
            && rec.verified_at.is_some()
            && digest_ok
            && compat.compatible
            && stored_arch_ok
            && platform_res.is_ok()
        {
            let action = if update_available {
                InstallAction::UpdateAvailable
            } else {
                InstallAction::ReusedExisting
            };
            let msg = if !version_verified {
                format!(
                    "Existing container image `{}` matches digest, but installed version is unverified (`version_unverified`).",
                    img.image_name
                )
            } else if update_available {
                format!(
                    "Installed ({}) can be reused now; newer upstream version `{}` is available.",
                    rec.installed_version.as_deref().unwrap_or("unknown"),
                    latest_available.as_deref().unwrap_or("unknown")
                )
            } else {
                "Verified existing installation and container digest; safe to reuse.".to_string()
            };
            return Ok(ToolStatusSummary {
                tool_id: tool.id.clone(),
                name: tool.name.clone(),
                installed: true,
                installed_version: rec.installed_version.clone(),
                latest_available_version: latest_available,
                update_available,
                install_state: rec.install_state.clone(),
                container_image: img.image_name.clone(),
                container_digest: img.digest.clone().or_else(|| rec.image_digest.clone()),
                compatible: compat.compatible,
                compatibility_reasons: compat.reasons,
                action,
                dependencies: deps_ordered,
                verification_passed: version_verified,
                installed_edition: rec.installed_edition.clone(),
                available_editions: tool.editions.clone(),
                version_verification_status: Some(
                    stored_axes
                        .as_ref()
                        .map(|a| a.version.clone())
                        .unwrap_or_else(|| {
                            if version_verified {
                                "version_verified".to_string()
                            } else {
                                "version_unverified".to_string()
                            }
                        }),
                ),
                verification_axes: stored_axes.clone(),
                lifecycle_state: Some(ToolLifecycleState::from_install_status(
                    true,
                    update_available,
                    rec.reconcile_needed,
                    &rec.install_state,
                )),
                verification_level: Some(VerificationLevel::infer_from_axes(
                    stored_axes.as_ref(),
                    true,
                )),
                message: msg,
            });
        } else if let Err(arch_err) = platform_res {
            compat
                .reasons
                .push(format!("Cannot reuse local image: {arch_err}"));
        } else if !stored_arch_ok {
            compat.reasons.push(format!(
                "Cannot reuse recorded installation from architecture `{}` on `{}`.",
                rec.target_architecture
                    .as_deref()
                    .or(rec.image_architecture.as_deref())
                    .unwrap_or("unknown"),
                target_arch.canonical_id()
            ));
        }
    }

    let stored_axes: Option<VerificationAxes> = existing
        .as_ref()
        .and_then(|e| e.verification_status_json.as_deref())
        .and_then(|raw| serde_json::from_str(raw).ok());
    let installed_edition = existing.as_ref().and_then(|e| e.installed_edition.clone());
    let is_installed = existing
        .as_ref()
        .is_some_and(|e| e.install_state == "installed");
    let state_str = existing
        .as_ref()
        .map(|e| e.install_state.clone())
        .unwrap_or_else(|| "not_installed".to_string());
    let lifecycle_state = ToolLifecycleState::from_install_status(
        is_installed,
        update_available,
        existing.as_ref().is_some_and(|e| e.reconcile_needed),
        &state_str,
    );
    let verification_level = VerificationLevel::infer_from_axes(stored_axes.as_ref(), is_installed);
    Ok(ToolStatusSummary {
        tool_id: tool.id.clone(),
        name: tool.name.clone(),
        installed: is_installed,
        installed_version,
        latest_available_version: latest_available,
        update_available,
        install_state: state_str,
        container_image: image_ref,
        container_digest: matched_local.and_then(|i| i.digest.clone()),
        compatible: compat.compatible,
        compatibility_reasons: compat.reasons,
        action: InstallAction::InstallRequired,
        dependencies: deps_ordered,
        verification_passed: false,
        installed_edition,
        available_editions: tool.editions.clone(),
        version_verification_status: stored_axes.as_ref().map(|a| a.version.clone()),
        verification_axes: stored_axes,
        lifecycle_state: Some(lifecycle_state),
        verification_level: Some(verification_level),
        message: "Tool requires on-demand container layer installation or digest verification."
            .to_string(),
    })
}

#[allow(clippy::too_many_arguments)]
pub fn install_tool_on_demand<P: ToolProvisioner>(
    conn: &Connection,
    catalog: &ToolCatalog,
    registry_opt: Option<&RegistryStore>,
    provisioner: &mut P,
    host: &HostTargetSpec,
    tool_id: &str,
    target_version: Option<&str>,
    confirmed: bool,
    project_assoc: Option<&str>,
) -> Result<ToolStatusSummary, InstallationError> {
    install_tool_with_options(
        conn,
        catalog,
        registry_opt,
        provisioner,
        host,
        tool_id,
        target_version,
        confirmed,
        project_assoc,
        None,
        false,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn install_tool_with_options<P: ToolProvisioner>(
    conn: &Connection,
    catalog: &ToolCatalog,
    registry_opt: Option<&RegistryStore>,
    provisioner: &mut P,
    host: &HostTargetSpec,
    tool_id: &str,
    target_version: Option<&str>,
    confirmed: bool,
    project_assoc: Option<&str>,
    edition: Option<&str>,
    has_license: bool,
) -> Result<ToolStatusSummary, InstallationError> {
    let tool = catalog.get_tool(tool_id)?.clone();
    if let Some(prop) = &tool.proprietary_restrictions {
        if prop.is_proprietary && !prop.redistribution_allowed {
            return Err(InstallationError::Incompatible {
                tool_id: tool.id.clone(),
                reasons: vec![
                    "Proprietary software cannot be redistributed inside Cuprum containers."
                        .to_string(),
                ],
            });
        }
    }
    let _tool_op_lock = provisioner.acquire_tool_lock(&tool.id)?;
    let lock_held = _tool_op_lock.is_some();
    let prior = get_installed_tool(conn, &tool.id)?;
    let prior_edition = prior.as_ref().and_then(|p| p.installed_edition.clone());

    // Step 1: Inspect local images and evaluate host/arch/OS/capability compatibility FIRST
    // so unsupported architectures (e.g., amd64-only tools on arm64) fail closed on `Incompatible`
    // when confirmation is requested, while read-only previews (`confirmed = false`) return `Ok(status)`.
    let local_images = provisioner.list_local_images();
    let mut status =
        inspect_tool_status(conn, catalog, registry_opt, &local_images, host, tool_id)?;

    // Step 2: Resolve edition selection (only pre-resolving explicit `--edition` or ordinary upgrade)
    let explicit_ed = edition
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase());
    let is_ordinary_upgrade = target_version.is_some() && prior.is_some();

    if !tool.editions.is_empty() && explicit_ed.is_none() && !confirmed {
        if let Some(def) = tool
            .editions
            .iter()
            .find(|e| e.is_default)
            .or_else(|| tool.editions.first())
        {
            status.message = format!(
                "Select edition for {} before installing (`{}` is the default free edition; {} options available).",
                tool.name,
                def.label,
                tool.editions.len()
            );
        }
    }

    if !confirmed {
        return Ok(status);
    }

    // Fail closed on host/architecture/runtime incompatibility before prompting for editions or licenses.
    if !status.compatible {
        return Err(InstallationError::Incompatible {
            tool_id: tool.id.clone(),
            reasons: status.compatibility_reasons,
        });
    }

    let selected_edition: Option<ToolEditionOption> = if !tool.editions.is_empty() {
        let default_ed = tool
            .editions
            .iter()
            .find(|e| e.is_default)
            .or_else(|| tool.editions.first())
            .cloned();
        let req_id = explicit_ed.or_else(|| {
            if is_ordinary_upgrade {
                prior_edition.clone()
            } else {
                None
            }
        });

        if let Some(eid) = req_id {
            let found = tool
                .editions
                .iter()
                .find(|e| e.id.eq_ignore_ascii_case(&eid))
                .cloned()
                .ok_or_else(|| InstallationError::Incompatible {
                    tool_id: tool.id.clone(),
                    reasons: vec![format!(
                        "Unknown edition `{eid}` for `{}`. Supported editions: {}",
                        tool.name,
                        tool.editions
                            .iter()
                            .map(|e| e.id.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    )],
                })?;
            Some(found)
        } else if prior.is_some()
            && status.action == InstallAction::ReusedExisting
            && target_version.is_none()
        {
            // Reuse existing verified edition cleanly when already up to date
            prior_edition.as_deref().and_then(|pe| {
                tool.editions
                    .iter()
                    .find(|e| e.id.eq_ignore_ascii_case(pe))
                    .cloned()
            })
        } else {
            return Err(InstallationError::EditionSelectionRequired {
                tool_id: tool.id.clone(),
                default_edition: default_ed
                    .map(|e| e.id)
                    .unwrap_or_else(|| "basic".to_string()),
                editions: tool.editions.clone(),
            });
        }
    } else {
        None
    };

    let switching_edition = selected_edition
        .as_ref()
        .is_some_and(|ed| prior_edition.as_deref() != Some(ed.id.as_str()) && prior.is_some());

    if status.action == InstallAction::ReusedExisting
        && target_version.is_none()
        && !switching_edition
    {
        if let (Some(proj), Some(mut rec)) = (project_assoc, prior.clone()) {
            if !rec.project_associations.iter().any(|p| p == proj) {
                rec.project_associations.push(proj.to_string());
                upsert_installed_tool(conn, &rec)?;
            }
        }
        return Ok(status);
    }

    // Step 4: Enforce commercial license when confirmed and selected edition requires a license
    if let Some(found) = &selected_edition {
        if found.requires_license {
            let already_licensed_upgrade = prior_edition
                .as_deref()
                .is_some_and(|p| p.eq_ignore_ascii_case(&found.id));
            if !has_license && !already_licensed_upgrade {
                let base_msg = found.denied_message.clone().unwrap_or_else(|| {
                    format!("`{}` requires a valid commercial license.", found.label)
                });
                let mut links = Vec::new();
                if let Some(s) = &found.sales_url {
                    if !base_msg.contains(s) {
                        links.push(format!("Sales: {s}"));
                    }
                }
                if let Some(f) = &found.faq_url {
                    if !base_msg.contains(f) {
                        links.push(format!("FAQs: {f}"));
                    }
                }
                let full_msg = if links.is_empty() {
                    base_msg
                } else {
                    format!("{base_msg} ({})", links.join(" | "))
                };
                return Err(InstallationError::LicenseRequired {
                    tool_id: tool.id.clone(),
                    edition: found.id.clone(),
                    message: full_msg,
                    sales_url: found.sales_url.clone(),
                    faq_url: found.faq_url.clone(),
                });
            }
        }
    }

    let target_arch = host.canonical_arch();
    let selected_artifact = tool
        .architecture_artifacts
        .get(target_arch.canonical_id())
        .or_else(|| tool.architecture_artifacts.get("noarch"))
        .or_else(|| tool.architecture_artifacts.get("all"));
    if let Some(art) = selected_artifact {
        if let Some(asset_arch) = art.asset_architecture.as_deref() {
            if !target_arch.matches_tool_arch(asset_arch) {
                return Err(InstallationError::Incompatible {
                    tool_id: tool.id.clone(),
                    reasons: vec![format!(
                        "Selected architecture artifact `{asset_arch}` is incompatible with target `{}`.",
                        target_arch.canonical_id()
                    )],
                });
            }
        }
    } else if !tool.architecture_artifacts.is_empty()
        && !tool
            .compatibility
            .architectures
            .iter()
            .any(|a| a.eq_ignore_ascii_case("noarch") || a.eq_ignore_ascii_case("all"))
    {
        return Err(InstallationError::Incompatible {
            tool_id: tool.id.clone(),
            reasons: vec![format!(
                "No architecture artifact entry registered for `{}`.",
                target_arch.canonical_id()
            )],
        });
    }

    let mut effective_tool = tool.clone();
    if let Some(art) = selected_artifact {
        if let Some(pkg) = &art.package_name {
            effective_tool.installation.package_name = Some(pkg.clone());
        }
        if let Some(cmd) = &art.install_command {
            effective_tool.installation.install_command = Some(cmd.clone());
        }
        if let Some(cmd) = &art.update_command {
            effective_tool.installation.update_command = Some(cmd.clone());
        }
        if let Some(cmd) = &art.verification_command {
            effective_tool.verification_command = Some(cmd.clone());
        }
    }
    if let Some(ed) = &selected_edition {
        effective_tool.installation.install_command = Some(ed.install_command.clone());
        if ed.update_command.is_some() {
            effective_tool.installation.update_command = ed.update_command.clone();
        }
        if ed.uninstall_command.is_some() {
            effective_tool.installation.uninstall_command = ed.uninstall_command.clone();
        }
        if ed.package_name.is_some() {
            effective_tool.installation.package_name = ed.package_name.clone();
        }
        if ed.verification_command.is_some() {
            effective_tool.verification_command = ed.verification_command.clone();
        }
    }

    let requested_ver = target_version
        .map(String::from)
        .or_else(|| status.latest_available_version.clone());

    let mut prov_res = match provisioner.build_and_verify_tool_for_arch_locked(
        &effective_tool,
        target_version,
        host,
        lock_held,
    ) {
        Ok(ok) => ok,
        Err(err) => {
            // Preserve prior working installation untouched!
            let _ = record_update_history(
                conn,
                &ToolUpdateHistoryRow {
                    id: Uuid::new_v4().to_string(),
                    tool_id: tool.id.clone(),
                    previous_version: prior.as_ref().and_then(|p| p.installed_version.clone()),
                    target_version: requested_ver,
                    previous_digest: prior.as_ref().and_then(|p| p.image_digest.clone()),
                    new_digest: None,
                    status: "failed_preserved_prior".to_string(),
                    confirmation_required: true,
                    confirmed_at: Some(Timestamp::now().to_string()),
                    completed_at: Some(Timestamp::now().to_string()),
                    notes: Some(err.to_string()),
                },
            );
            return Err(err);
        }
    };

    // Enforce declared container verification command / passing probe before touching any state.
    if !prov_res.verification_passed {
        let err = InstallationError::VerificationFailed {
            tool_id: tool.id.clone(),
            message: format!(
                "Provisioning for `{}` reported verification_passed=false ({}).",
                tool.id, prov_res.notes
            ),
        };
        let _ = record_update_history(
            conn,
            &ToolUpdateHistoryRow {
                id: Uuid::new_v4().to_string(),
                tool_id: tool.id.clone(),
                previous_version: prior.as_ref().and_then(|p| p.installed_version.clone()),
                target_version: requested_ver,
                previous_digest: prior.as_ref().and_then(|p| p.image_digest.clone()),
                new_digest: None,
                status: "failed_preserved_prior".to_string(),
                confirmation_required: true,
                confirmed_at: Some(Timestamp::now().to_string()),
                completed_at: Some(Timestamp::now().to_string()),
                notes: Some(err.to_string()),
            },
        );
        return Err(err);
    }
    if let Some(raw_probe) = prov_res.verified_version_output.as_deref() {
        let eval = evaluate_probe_version_outcome(
            &effective_tool,
            effective_tool.verification_command.as_deref(),
            Some(raw_probe),
            0,
            target_version,
        )?;
        prov_res.installed_version = eval.installed_version;
        let axes = prov_res
            .verification_axes
            .get_or_insert_with(VerificationAxes::default);
        if axes.source.is_empty() {
            axes.source = tool.verification_status.clone();
        }
        axes.install = eval.install_axis;
        axes.runtime = eval.runtime_axis;
        axes.version = eval.version_axis;
        if axes.architecture.is_empty() {
            axes.architecture = "architecture_verified".to_string();
        }
        if axes.probe_output_excerpt.is_none() {
            axes.probe_output_excerpt = eval.excerpt;
        }
    }

    let version_verified = prov_res.installed_version.is_some()
        && prov_res
            .verification_axes
            .as_ref()
            .is_none_or(|a| a.version != "version_unverified");
    let effective_axes = prov_res.verification_axes.clone().or_else(|| {
        Some(VerificationAxes {
            source: tool.verification_status.clone(),
            install: if prov_res.verification_passed {
                "installation_verified".to_string()
            } else {
                "installation_failed".to_string()
            },
            runtime: if prov_res.verification_passed {
                "runtime_verified".to_string()
            } else {
                "verification_failed".to_string()
            },
            version: if version_verified {
                "version_verified".to_string()
            } else {
                "version_unverified".to_string()
            },
            architecture: "architecture_verified".to_string(),
            hardware: "hardware_not_tested".to_string(),
            license: if tool
                .proprietary_restrictions
                .as_ref()
                .is_some_and(|p| p.is_proprietary)
            {
                "proprietary_gated".to_string()
            } else {
                "open_or_confirmed".to_string()
            },
            probe_command: effective_tool.verification_command.clone(),
            probe_exit_code: None,
            probe_output_excerpt: prov_res.verified_version_output.clone(),
        })
    });

    let mut assocs = prior
        .as_ref()
        .map(|p| p.project_associations.clone())
        .unwrap_or_default();
    if let Some(proj) = project_assoc {
        if !assocs.iter().any(|p| p == proj) {
            assocs.push(proj.to_string());
        }
    }

    let final_edition = selected_edition
        .as_ref()
        .map(|e| e.id.clone())
        .or(prior_edition);

    let now = Timestamp::now().to_string();
    let package_arch = selected_artifact
        .and_then(|a| a.asset_architecture.clone())
        .or_else(|| target_arch.debian_arch().map(ToString::to_string));
    let image_arch = prov_res.image_architecture.clone();
    let host_arch_recorded = {
        let raw = host.host_architecture.trim();
        let parsed = CanonicalArch::parse(raw);
        if !raw.is_empty() && raw != "unknown" && parsed.is_supported() {
            Some(parsed.canonical_id().to_string())
        } else {
            None
        }
    };
    let known_str = |s: &str| {
        let t = s.trim();
        if t.is_empty() || t == "unknown" {
            None
        } else {
            Some(t.to_string())
        }
    };
    let rec = InstalledToolRow {
        tool_id: tool.id.clone(),
        installed_version: prov_res.installed_version.clone(),
        approved_version: prov_res.installed_version.clone(),
        container_image: prov_res.container_image.clone(),
        image_digest: Some(prov_res.image_digest.clone()),
        dependencies: status.dependencies.clone(),
        installation_source: tool
            .source
            .package_source
            .clone()
            .or(tool.source.repository.clone()),
        install_state: "installed".to_string(),
        update_state: if version_verified {
            "up_to_date".to_string()
        } else {
            "version_unverified".to_string()
        },
        project_associations: assocs,
        installed_edition: final_edition.clone(),
        verified_at: Some(now.clone()),
        host_architecture: host_arch_recorded,
        execution_architecture: known_str(&host.execution_architecture)
            .or_else(|| Some(target_arch.canonical_id().to_string())),
        target_architecture: Some(target_arch.canonical_id().to_string()),
        package_architecture: package_arch,
        image_architecture: image_arch,
        build_target_triple: target_arch.default_target_triple().map(ToString::to_string),
        host_distro_id: known_str(&host.distro_id),
        host_distro_family: known_str(&host.distro_family),
        host_libc: known_str(&host.libc_kind),
        host_support_tier: known_str(&host.support_tier),
        container_base_distro: tool
            .platform_requirements
            .as_ref()
            .and_then(|p| p.container_base_distro.clone()),
        image_id: prov_res
            .image_id
            .clone()
            .or_else(|| Some(prov_res.image_digest.clone())),
        manifest_digest: prov_res.manifest_digest.clone(),
        verified_version_output: prov_res.verified_version_output.clone(),
        verification_status_json: effective_axes
            .as_ref()
            .and_then(|ax| serde_json::to_string(ax).ok()),
        reconcile_needed: false,
        updated_at: Some(now.clone()),
    };

    let action = if prior.is_some() {
        InstallAction::Updated
    } else {
        InstallAction::Installed
    };

    {
        let tx = conn
            .unchecked_transaction()
            .map_err(LibraryRegistryError::from)?;
        upsert_installed_tool(&tx, &rec)?;
        if version_verified {
            if let Some(inst_ver) = prov_res.installed_version.as_deref() {
                tx.execute(
                    "INSERT OR REPLACE INTO installed_tools (tool_id, installed_version, updated_at)
                     VALUES (?1, ?2, ?3)",
                    params![&tool.id, inst_ver, &now],
                )
                .map_err(LibraryRegistryError::from)?;
            }
        }
        let (img_base, img_tag) = ContainerManager::split_image_name_tag(&rec.container_image);
        tx.execute(
            "INSERT OR REPLACE INTO container_images
             (image_name, tag, digest, podman_version, size_bytes, built_at, image_id, manifest_digest, architecture, os)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                img_base,
                img_tag,
                &prov_res.image_digest,
                prov_res.container_runtime_version.as_deref(),
                prov_res.container_size_bytes.map(|b| b as i64),
                &now,
                rec.image_id.as_deref(),
                rec.manifest_digest.as_deref(),
                rec.image_architecture.as_deref(),
                effective_tool
                    .platform_requirements
                    .as_ref()
                    .and_then(|p| p.container_base_distro.as_deref()),
            ],
        )
        .map_err(LibraryRegistryError::from)?;
        if let Some(inst_ver) = prov_res.installed_version.as_deref() {
            let _ = tx.execute(
                "UPDATE tool_version_state
                 SET update_available = 0
                 WHERE tool_id = ?1 AND latest_available_version = ?2",
                params![tool.id, inst_ver],
            );
        }
        record_update_history(
            &tx,
            &ToolUpdateHistoryRow {
                id: Uuid::new_v4().to_string(),
                tool_id: tool.id.clone(),
                previous_version: prior.as_ref().and_then(|p| p.installed_version.clone()),
                target_version: prov_res.installed_version.clone(),
                previous_digest: prior.as_ref().and_then(|p| p.image_digest.clone()),
                new_digest: Some(prov_res.image_digest.clone()),
                status: "completed".to_string(),
                confirmation_required: true,
                confirmed_at: Some(now.clone()),
                completed_at: Some(now),
                notes: Some(prov_res.notes.clone()),
            },
        )?;
        tx.commit().map_err(LibraryRegistryError::from)?;
    }

    if version_verified {
        if let (Some(reg), Some(inst_ver)) = (registry_opt, prov_res.installed_version.as_deref()) {
            let _ = reg.set_installed_version(&tool.id, inst_ver);
        }
    }

    let latest_avail = status
        .latest_available_version
        .clone()
        .or_else(|| prov_res.installed_version.clone());
    let summary_update_available = match (
        prov_res.installed_version.as_deref(),
        latest_avail.as_deref(),
    ) {
        (Some(inst), Some(avail)) => compare_versions(inst, avail) == VersionComparison::Newer,
        _ => false,
    };

    let verification_level = VerificationLevel::infer_from_axes(effective_axes.as_ref(), true);
    let lifecycle_state = if summary_update_available {
        ToolLifecycleState::Outdated
    } else {
        ToolLifecycleState::Installed
    };
    Ok(ToolStatusSummary {
        tool_id: tool.id,
        name: tool.name,
        installed: true,
        installed_version: prov_res.installed_version.clone(),
        latest_available_version: latest_avail,
        update_available: summary_update_available,
        install_state: "installed".to_string(),
        container_image: prov_res.container_image,
        container_digest: Some(prov_res.image_digest),
        compatible: true,
        compatibility_reasons: Vec::new(),
        action,
        dependencies: status.dependencies,
        verification_passed: prov_res.verification_passed && version_verified,
        installed_edition: final_edition,
        available_editions: tool.editions,
        version_verification_status: effective_axes.as_ref().map(|a| a.version.clone()),
        verification_axes: effective_axes,
        lifecycle_state: Some(lifecycle_state),
        verification_level: Some(verification_level),
        message: prov_res.notes,
    })
}

pub fn find_installed_reverse_dependents(
    conn: &Connection,
    catalog: &ToolCatalog,
    target_tool_id: &str,
) -> Result<Vec<String>, InstallationError> {
    let installed = list_all_installed_tool_records(conn)?;
    let mut dependents = Vec::new();
    for rec in installed {
        if rec.tool_id == target_tool_id || rec.install_state != "installed" {
            continue;
        }
        let mut depends = rec.dependencies.iter().any(|d| d == target_tool_id);
        if !depends {
            if let Ok(t) = catalog.get_tool(&rec.tool_id) {
                depends = t.dependencies.iter().any(|d| d == target_tool_id);
                if !depends {
                    if let Ok(resolved) = resolve_tool_dependencies(
                        catalog,
                        None,
                        std::slice::from_ref(&rec.tool_id),
                        &HashMap::new(),
                    ) {
                        depends = resolved
                            .ordered_tool_ids
                            .iter()
                            .any(|d| d != &rec.tool_id && d == target_tool_id);
                    }
                }
            }
        }
        if depends {
            dependents.push(rec.tool_id);
        }
    }
    dependents.sort();
    dependents.dedup();
    Ok(dependents)
}

pub fn find_active_jobs_for_tool(conn: &Connection, target_tool_id: &str) -> Vec<String> {
    let has_jobs: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'jobs'",
            [],
            |r| r.get(0),
        )
        .unwrap_or(0);
    if has_jobs == 0 {
        return Vec::new();
    }
    let Ok(mut stmt) = conn.prepare(
        "SELECT job_id FROM jobs
         WHERE tool_id = ?1
           AND UPPER(state) IN ('QUEUED', 'RESOLVING_DEPENDENCIES', 'PREPARING', 'RUNNING', 'FINALIZING')",
    ) else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map(params![target_tool_id], |r| r.get::<_, String>(0)) else {
        return Vec::new();
    };
    rows.filter_map(Result::ok).collect()
}

#[allow(clippy::too_many_arguments)]
pub fn uninstall_tool<P: ToolProvisioner>(
    conn: &Connection,
    catalog: &ToolCatalog,
    _registry_opt: Option<&RegistryStore>,
    provisioner: &mut P,
    tool_id: &str,
    confirmed: bool,
    force: bool,
    remove_image: bool,
) -> Result<ToolUninstallOutcome, InstallationError> {
    let _tool = catalog.get_tool(tool_id)?;
    let _tool_lock = provisioner.acquire_tool_lock(tool_id)?;
    let prior =
        get_installed_tool(conn, tool_id)?.ok_or_else(|| InstallationError::NotInstalled {
            tool_id: tool_id.to_string(),
        })?;
    if prior.install_state != "installed" && !force {
        return Err(InstallationError::NotInstalled {
            tool_id: tool_id.to_string(),
        });
    }
    let active_jobs = find_active_jobs_for_tool(conn, tool_id);
    if !active_jobs.is_empty() {
        return Err(InstallationError::ActiveJobsBlocked {
            tool_id: tool_id.to_string(),
            job_ids: active_jobs,
        });
    }
    let dependents = find_installed_reverse_dependents(conn, catalog, tool_id)?;
    if !dependents.is_empty() && !force {
        return Err(InstallationError::ReverseDependencyBlocked {
            tool_id: tool_id.to_string(),
            dependents,
        });
    }
    if !confirmed {
        return Ok(ToolUninstallOutcome {
            tool_id: tool_id.to_string(),
            executed: false,
            removed_db_record: false,
            removed_image: false,
            reverse_dependents: dependents.clone(),
            lifecycle_state: ToolLifecycleState::Installed,
            message: if dependents.is_empty() {
                format!("Ready to uninstall `{tool_id}` (confirmation required).")
            } else {
                format!(
                    "Preview uninstall for `{tool_id}` (forced override over dependents: {}).",
                    dependents.join(", ")
                )
            },
        });
    }

    let mut image_removed = false;
    if remove_image {
        provisioner.remove_tool_image(&prior.container_image)?;
        image_removed = true;
    }

    let now = Timestamp::now().to_string();
    let tx = conn
        .unchecked_transaction()
        .map_err(LibraryRegistryError::from)?;
    let removed_db = delete_installed_tool(&tx, tool_id, Some(&prior.container_image))?;
    record_update_history(
        &tx,
        &ToolUpdateHistoryRow {
            id: Uuid::new_v4().to_string(),
            tool_id: tool_id.to_string(),
            previous_version: prior.installed_version.clone(),
            target_version: None,
            previous_digest: prior.image_digest.clone(),
            new_digest: None,
            status: "uninstalled".to_string(),
            confirmation_required: true,
            confirmed_at: Some(now.clone()),
            completed_at: Some(now),
            notes: Some(format!(
                "Uninstalled `{tool_id}` (remove_image={image_removed}, force={force})."
            )),
        },
    )?;
    tx.commit().map_err(LibraryRegistryError::from)?;

    Ok(ToolUninstallOutcome {
        tool_id: tool_id.to_string(),
        executed: true,
        removed_db_record: removed_db,
        removed_image: image_removed,
        reverse_dependents: dependents,
        lifecycle_state: ToolLifecycleState::Uninstalled,
        message: format!("Uninstalled `{tool_id}` cleanly."),
    })
}

pub fn rollback_tool<P: ToolProvisioner>(
    conn: &Connection,
    catalog: &ToolCatalog,
    registry_opt: Option<&RegistryStore>,
    provisioner: &mut P,
    host: &HostTargetSpec,
    tool_id: &str,
    confirmed: bool,
) -> Result<ToolRollbackOutcome, InstallationError> {
    let tool = catalog.get_tool(tool_id)?.clone();
    let _tool_lock = provisioner.acquire_tool_lock(tool_id)?;
    let prior =
        get_installed_tool(conn, tool_id)?.ok_or_else(|| InstallationError::NotInstalled {
            tool_id: tool_id.to_string(),
        })?;
    let active_jobs = find_active_jobs_for_tool(conn, tool_id);
    if !active_jobs.is_empty() {
        return Err(InstallationError::ActiveJobsBlocked {
            tool_id: tool_id.to_string(),
            job_ids: active_jobs,
        });
    }
    let hist = latest_rollback_candidate(conn, tool_id)?.ok_or_else(|| {
        InstallationError::RollbackUnavailable {
            tool_id: tool_id.to_string(),
            reason:
                "No prior completed installation/upgrade snapshot exists in `tool_update_history`."
                    .to_string(),
        }
    })?;
    let image_base = prior
        .container_image
        .rsplit_once(':')
        .filter(|(b, t)| !b.is_empty() && !t.contains('/'))
        .map(|(b, _)| b.to_string())
        .unwrap_or_else(|| prior.container_image.clone());
    let backup_ref = format!("{image_base}:pre-update");

    if !confirmed {
        return Ok(ToolRollbackOutcome {
            tool_id: tool_id.to_string(),
            executed: false,
            current_version: prior.installed_version.clone(),
            target_version: hist.previous_version.clone(),
            target_digest: hist.previous_digest.clone(),
            container_image: prior.container_image.clone(),
            lifecycle_state: ToolLifecycleState::RollingBack,
            verification_level: 0,
            message: format!(
                "Rollback preview for `{tool_id}`: {} -> {} from `{backup_ref}` (confirmation required).",
                prior.installed_version.as_deref().unwrap_or("unknown"),
                hist.previous_version.as_deref().unwrap_or("previous snapshot")
            ),
        });
    }

    let prov_res = provisioner.restore_tool_backup_image(
        &backup_ref,
        &prior.container_image,
        &tool,
        hist.previous_version.as_deref(),
        host,
    )?;
    if let Some(expected_dig) = hist.previous_digest.as_deref() {
        if prov_res.image_digest != expected_dig
            && prov_res.image_id.as_deref() != Some(expected_dig)
        {
            return Err(InstallationError::RollbackUnavailable {
                tool_id: tool_id.to_string(),
                reason: format!(
                    "Snapshot `{backup_ref}` digest `{}` does not match recorded previous digest `{expected_dig}`.",
                    prov_res.image_digest
                ),
            });
        }
    }

    let now = Timestamp::now().to_string();
    let v_level = VerificationLevel::infer_from_axes(prov_res.verification_axes.as_ref(), true);
    let mut restored_row = prior.clone();
    restored_row.installed_version = prov_res
        .installed_version
        .clone()
        .or_else(|| hist.previous_version.clone());
    restored_row.approved_version = restored_row.installed_version.clone();
    restored_row.image_digest = Some(prov_res.image_digest.clone());
    restored_row.image_id = prov_res.image_id.clone();
    restored_row.manifest_digest = prov_res.manifest_digest.clone();
    restored_row.verified_version_output = prov_res.verified_version_output.clone();
    restored_row.verification_status_json = prov_res
        .verification_axes
        .as_ref()
        .and_then(|ax| serde_json::to_string(ax).ok());
    restored_row.update_state = "rolled_back".to_string();
    restored_row.install_state = "installed".to_string();
    restored_row.reconcile_needed = false;
    restored_row.verified_at = Some(now.clone());
    restored_row.updated_at = Some(now.clone());

    let tx = conn
        .unchecked_transaction()
        .map_err(LibraryRegistryError::from)?;
    upsert_installed_tool(&tx, &restored_row)?;
    record_update_history(
        &tx,
        &ToolUpdateHistoryRow {
            id: Uuid::new_v4().to_string(),
            tool_id: tool_id.to_string(),
            previous_version: prior.installed_version.clone(),
            target_version: restored_row.installed_version.clone(),
            previous_digest: prior.image_digest.clone(),
            new_digest: Some(prov_res.image_digest.clone()),
            status: "rolled_back".to_string(),
            confirmation_required: true,
            confirmed_at: Some(now.clone()),
            completed_at: Some(now),
            notes: Some(prov_res.notes.clone()),
        },
    )?;
    tx.commit().map_err(LibraryRegistryError::from)?;

    if let (Some(reg), Some(ver)) = (registry_opt, restored_row.installed_version.as_deref()) {
        let _ = reg.set_installed_version(tool_id, ver);
    }

    Ok(ToolRollbackOutcome {
        tool_id: tool_id.to_string(),
        executed: true,
        current_version: restored_row.installed_version,
        target_version: hist.previous_version,
        target_digest: Some(prov_res.image_digest),
        container_image: prior.container_image,
        lifecycle_state: ToolLifecycleState::Installed,
        verification_level: v_level,
        message: prov_res.notes,
    })
}
