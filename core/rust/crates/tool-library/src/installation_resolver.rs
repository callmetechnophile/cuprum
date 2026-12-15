use crate::catalog::{CatalogError, ToolCatalog};
use crate::compatibility::{assess_tool_compatibility, HostTargetSpec};
use crate::dependency_resolver::{
    resolve_tool_dependencies, resolve_tool_dependencies_for_arch, DependencyError,
};
use crate::registry::{
    get_installed_tool, record_update_history, upsert_installed_tool, InstalledToolRow,
    LibraryRegistryError, ToolUpdateHistoryRow,
};
use crate::tool_metadata::{CatalogToolRecord, ToolEditionOption};
use chrono::Utc;
use container_manager::{
    validate_portable_containerfile, ContainerError, ContainerManager, LocalImageInfo,
};
use environment_engine::{ArchitecturePreflightGate, CanonicalArch};
use registry_engine::RegistryStore;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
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
    pub hardware: String,
    pub license: String,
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
            let clean = tok.trim_matches(|c: char| matches!(c, ':' | '.' | '-' | '_'));
            let stripped = clean
                .strip_prefix('v')
                .or_else(|| clean.strip_prefix('V'))
                .unwrap_or(clean);
            if !stripped.contains('.') {
                continue;
            }
            if !stripped.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                continue;
            }
            if parse_version(stripped).is_some() {
                return Some(stripped.to_string());
            }
        }
    }
    None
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
    {
        return true;
    }
    compare_versions(&m, &r) == VersionComparison::Same
}

pub struct ImageOpLockGuard {
    _in_proc: std::sync::MutexGuard<'static, ()>,
    lock_file: PathBuf,
}

impl Drop for ImageOpLockGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.lock_file);
    }
}

pub fn acquire_image_op_lock(key: &str) -> Result<ImageOpLockGuard, ContainerError> {
    static LOCK_MAP: OnceLock<Mutex<HashMap<String, &'static Mutex<()>>>> = OnceLock::new();
    let sanitized: String = key
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let mutex_ref: &'static Mutex<()> = {
        let map_mutex = LOCK_MAP.get_or_init(|| Mutex::new(HashMap::new()));
        let mut map = map_mutex.lock().unwrap_or_else(|e| e.into_inner());
        map.entry(sanitized.clone())
            .or_insert_with(|| Box::leak(Box::new(Mutex::new(()))))
    };
    let guard = mutex_ref.lock().unwrap_or_else(|e| e.into_inner());

    let lock_dir = std::env::temp_dir().join("cuprum-locks");
    let _ = std::fs::create_dir_all(&lock_dir);
    let lock_file = lock_dir.join(format!("{sanitized}.lock"));
    for attempt in 0..20 {
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&lock_file)
        {
            Ok(mut f) => {
                use std::io::Write;
                let _ = writeln!(f, "pid={}", std::process::id());
                return Ok(ImageOpLockGuard {
                    _in_proc: guard,
                    lock_file,
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                // Reclaim stale lock if holding process is clearly dead
                if let Ok(meta) = std::fs::metadata(&lock_file) {
                    if let Ok(modified) = meta.modified() {
                        if modified.elapsed().unwrap_or_default() > Duration::from_secs(1800) {
                            let _ = std::fs::remove_file(&lock_file);
                            continue;
                        }
                    }
                }
                if attempt == 19 {
                    return Err(ContainerError::RuntimeFailure(
                        format!("lock {sanitized}"),
                        format!(
                            "Timed out waiting for concurrent lock `{}`",
                            lock_file.display()
                        ),
                    ));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => return Err(ContainerError::Io(e)),
        }
    }
    unreachable!()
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
        let default_arch = CanonicalArch::parse(std::env::consts::ARCH);
        let target_arch = target_arch_opt.unwrap_or(&default_arch);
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
        let (cf, _is_per_tool) =
            ContainerManager::resolve_containerfile_for_tool(self.repo_root, &cat_image, &tool.id);
        validate_portable_containerfile(&cf, false)?;
        // Strict per-tool isolation: build/manage every tool under an isolated per-tool OCI ref so
        // sibling tools sharing a category Containerfile never clobber or poison each other.
        let image_base = format!("localhost/cuprum-tool-{}", tool.id.replace('_', "-"));
        let image_ref = format!("{image_base}:latest");

        let _lock = acquire_image_op_lock(&format!("tool-{}", tool.id))?;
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
                probed_output_full = Some(probed_full);
                reused_image_only = true;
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

            let rollback_or_cleanup = |err_msg: String| -> InstallationError {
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
                }
                InstallationError::VerificationFailed {
                    tool_id: tool.id.clone(),
                    message: err_msg,
                }
            };

            let (_plan, res, built_iid) = match self.containers.build_image_for_arch_staged(
                &staged_ref,
                &cf,
                ctx,
                &build_args,
                Some(target_arch),
                Duration::from_secs(1200),
            ) {
                Ok(v) => v,
                Err(err) => return Err(rollback_or_cleanup(err.to_string())),
            };
            if res.exit_code != 0 {
                return Err(rollback_or_cleanup(res.stderr));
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
                        return Err(rollback_or_cleanup(arch_err.to_string()));
                    }
                }
                Err(insp_err) => {
                    return Err(rollback_or_cleanup(format!(
                        "Failed to inspect built image platform: {insp_err}"
                    )));
                }
            }

            match ContainerManager::verify_tool_in_image_full(&staged_ref, verify_cmd) {
                Ok(out) => {
                    if let Some(req_ver) = target_version {
                        if let Some(measured) = extract_version_from_probe_output(&out) {
                            if !version_matches_target(&measured, req_ver) {
                                return Err(rollback_or_cleanup(format!(
                                    "Verified binary printed version `{measured}` which contradicts requested version `{req_ver}`."
                                )));
                            }
                        }
                    }
                    probed_output_full = Some(out);
                }
                Err(e) => {
                    return Err(rollback_or_cleanup(e.to_string()));
                }
            }

            if let Err(prom_err) = ContainerManager::promote_staged_image(&staged_ref, &image_ref) {
                return Err(rollback_or_cleanup(prom_err.to_string()));
            }
            ContainerManager::remove_image_tag(&staged_ref);
            if prior_id.is_some() {
                ContainerManager::remove_image_tag(&backup_ref);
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

        let parsed_measured_ver = probed_output_full
            .as_deref()
            .and_then(extract_version_from_probe_output);
        if let (Some(req_ver), Some(meas)) = (target_version, parsed_measured_ver.as_deref()) {
            if !version_matches_target(meas, req_ver) {
                return Err(InstallationError::VerificationFailed {
                    tool_id: tool.id.clone(),
                    message: format!(
                        "Verified version `{meas}` does not match requested target version `{req_ver}`."
                    ),
                });
            }
        }
        let resolved_ver = parsed_measured_ver
            .clone()
            .or_else(|| target_version.map(String::from))
            .or_else(|| tool.version.latest_available_version.clone());
        let version_axis = if parsed_measured_ver.is_some() {
            "verified_parsed"
        } else if target_version.is_some() {
            "verified_unparsed_banner"
        } else {
            "unparsed_cli_output"
        };
        let axes = VerificationAxes {
            source: tool.verification_status.clone(),
            install: "verified".to_string(),
            version: version_axis.to_string(),
            runtime: "verified_in_container".to_string(),
            hardware: if tool.compatibility.gpu_required
                || tool.compatibility.hardware_access_required
            {
                "checked_per_host".to_string()
            } else {
                "compatible".to_string()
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
        };

        self.containers.track_installed_tool(&cat_image, &tool.id);

        let action_verb = if reused_image_only {
            "Reused & verified existing container image"
        } else {
            "Built and verified staged container image"
        };
        let first_line = probed_output_full
            .as_deref()
            .and_then(|s| s.lines().next())
            .map(ToString::to_string);
        let notes = match first_line {
            Some(out) => {
                format!("{action_verb} `{image_ref}` (image_id `{real_image_id}`; probe: {out}).")
            }
            None => format!("{action_verb} `{image_ref}` (image_id `{real_image_id}`)."),
        };

        Ok(ProvisionResult {
            installed_version: resolved_ver,
            container_image: image_ref,
            image_digest: canonical_digest,
            image_id: Some(real_image_id),
            manifest_digest,
            image_architecture: img_info
                .and_then(|i| i.architecture.clone())
                .or_else(|| Some(target_arch.canonical_id().to_string())),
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
        self.build_and_verify_with_target(tool, target_version, Some(&arch))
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
            let msg = if update_available {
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
                verification_passed: true,
                installed_edition: rec.installed_edition.clone(),
                available_editions: tool.editions.clone(),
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

    let installed_edition = existing.as_ref().and_then(|e| e.installed_edition.clone());
    Ok(ToolStatusSummary {
        tool_id: tool.id.clone(),
        name: tool.name.clone(),
        installed: existing
            .as_ref()
            .is_some_and(|e| e.install_state == "installed"),
        installed_version,
        latest_available_version: latest_available,
        update_available,
        install_state: existing
            .map(|e| e.install_state)
            .unwrap_or_else(|| "not_installed".to_string()),
        container_image: image_ref,
        container_digest: matched_local.and_then(|i| i.digest.clone()),
        compatible: compat.compatible,
        compatibility_reasons: compat.reasons,
        action: InstallAction::InstallRequired,
        dependencies: deps_ordered,
        verification_passed: false,
        installed_edition,
        available_editions: tool.editions.clone(),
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
    let local_images = provisioner.list_local_images();
    let mut status =
        inspect_tool_status(conn, catalog, registry_opt, &local_images, host, tool_id)?;

    if !status.compatible {
        return Err(InstallationError::Incompatible {
            tool_id: tool.id.clone(),
            reasons: status.compatibility_reasons,
        });
    }

    let prior = get_installed_tool(conn, &tool.id)?;
    let prior_edition = prior.as_ref().and_then(|p| p.installed_edition.clone());

    let selected_edition: Option<ToolEditionOption> = if !tool.editions.is_empty() {
        let default_ed = tool
            .editions
            .iter()
            .find(|e| e.is_default)
            .or_else(|| tool.editions.first())
            .cloned();
        let req_id = edition
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_ascii_lowercase())
            .or_else(|| prior_edition.clone());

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
            if confirmed && found.requires_license {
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
            Some(found)
        } else if confirmed {
            return Err(InstallationError::EditionSelectionRequired {
                tool_id: tool.id.clone(),
                default_edition: default_ed
                    .map(|e| e.id)
                    .unwrap_or_else(|| "basic".to_string()),
                editions: tool.editions.clone(),
            });
        } else {
            if let Some(def) = &default_ed {
                status.message = format!(
                    "Select edition for {} before installing (`{}` is the default free edition; {} options available).",
                    tool.name,
                    def.label,
                    tool.editions.len()
                );
            }
            None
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

    if !confirmed {
        return Ok(status);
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

    let prov_res = match provisioner.build_and_verify_tool_for_arch(
        &effective_tool,
        requested_ver.as_deref(),
        host,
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
                    confirmed_at: Some(Utc::now().to_rfc3339()),
                    completed_at: Some(Utc::now().to_rfc3339()),
                    notes: Some(err.to_string()),
                },
            );
            return Err(err);
        }
    };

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

    let now = Utc::now().to_rfc3339();
    let package_arch = selected_artifact
        .and_then(|a| a.asset_architecture.clone())
        .or_else(|| target_arch.debian_arch().map(ToString::to_string));
    let image_arch = prov_res
        .image_architecture
        .clone()
        .or_else(|| Some(target_arch.canonical_id().to_string()));
    let host_arch_recorded = CanonicalArch::parse(std::env::consts::ARCH)
        .canonical_id()
        .to_string();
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
        update_state: if prov_res.installed_version.is_some() {
            "up_to_date".to_string()
        } else {
            "unpinned_verified".to_string()
        },
        project_associations: assocs,
        installed_edition: final_edition.clone(),
        verified_at: Some(now.clone()),
        host_architecture: Some(host_arch_recorded),
        execution_architecture: Some(target_arch.canonical_id().to_string()),
        target_architecture: Some(target_arch.canonical_id().to_string()),
        package_architecture: package_arch,
        image_architecture: image_arch,
        build_target_triple: target_arch.default_target_triple().map(ToString::to_string),
        host_distro_id: Some(host.distro_id.clone()),
        host_distro_family: Some(host.distro_family.clone()),
        host_libc: Some(host.libc_kind.clone()),
        host_support_tier: Some(host.support_tier.clone()),
        container_base_distro: tool
            .platform_requirements
            .as_ref()
            .and_then(|p| p.container_base_distro.clone())
            .or_else(|| Some("debian".to_string())),
        image_id: prov_res
            .image_id
            .clone()
            .or_else(|| Some(prov_res.image_digest.clone())),
        manifest_digest: prov_res.manifest_digest.clone(),
        verified_version_output: prov_res.verified_version_output.clone(),
        verification_status_json: prov_res
            .verification_axes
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
        if let Some(inst_ver) = prov_res.installed_version.as_deref() {
            let _ = tx.execute(
                "UPDATE tool_version_state
                 SET update_available = 0
                 WHERE tool_id = ?1 AND latest_available_version = ?2",
                params![tool.id, inst_ver],
            );
        }
        let _ = record_update_history(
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
        );
        tx.commit().map_err(LibraryRegistryError::from)?;
    }

    Ok(ToolStatusSummary {
        tool_id: tool.id,
        name: tool.name,
        installed: true,
        installed_version: prov_res.installed_version.clone(),
        latest_available_version: prov_res
            .installed_version
            .or(status.latest_available_version),
        update_available: false,
        install_state: "installed".to_string(),
        container_image: prov_res.container_image,
        container_digest: Some(prov_res.image_digest),
        compatible: true,
        compatibility_reasons: Vec::new(),
        action,
        dependencies: status.dependencies,
        verification_passed: prov_res.verification_passed,
        installed_edition: final_edition,
        available_editions: tool.editions,
        message: prov_res.notes,
    })
}
