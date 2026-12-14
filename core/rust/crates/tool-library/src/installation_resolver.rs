use crate::catalog::{CatalogError, ToolCatalog};
use crate::compatibility::{assess_tool_compatibility, HostTargetSpec};
use crate::dependency_resolver::{resolve_tool_dependencies, DependencyError};
use crate::registry::{
    get_installed_tool, record_update_history, upsert_installed_tool, InstalledToolRow,
    LibraryRegistryError, ToolUpdateHistoryRow,
};
use crate::tool_metadata::{CatalogToolRecord, ToolEditionOption};
use chrono::Utc;
use container_manager::{ContainerError, ContainerManager, LocalImageInfo};
use registry_engine::RegistryStore;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;
use thiserror::Error;
use uuid::Uuid;
use version_discovery_engine::{compare_versions, get_version_state, VersionComparison};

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

#[derive(Debug, Clone)]
pub struct ProvisionResult {
    pub installed_version: Option<String>,
    pub container_image: String,
    pub image_digest: String,
    pub verification_passed: bool,
    pub notes: String,
}

pub trait ToolProvisioner: Send + Sync {
    fn list_local_images(&mut self) -> Vec<LocalImageInfo>;
    fn build_and_verify_tool(
        &mut self,
        tool: &CatalogToolRecord,
        target_version: Option<&str>,
    ) -> Result<ProvisionResult, InstallationError>;
}

pub struct LiveContainerProvisioner<'a> {
    pub containers: &'a mut ContainerManager,
    pub repo_root: &'a Path,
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
        let image_ref = if is_per_tool {
            format!("localhost/cuprum-tool-{}:latest", tool.id.replace('_', "-"))
        } else {
            format!("localhost/{cat_image}:latest")
        };
        let image_base = image_ref
            .split(':')
            .next()
            .unwrap_or(&image_ref)
            .to_string();
        let existing_images = self.containers.inspect_local_images().unwrap_or_default();
        let existing_img = existing_images
            .iter()
            .find(|img| img.image_name == image_ref || img.image_name.starts_with(&image_base));

        let verify_cmd = tool
            .verification_command
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| InstallationError::VerificationFailed {
                tool_id: tool.id.clone(),
                message: "Cannot mark container tool installed/verified without a non-empty `verification_command`.".to_string(),
            })?;

        let mut probed_output: Option<String> = None;
        let mut reused_image_only = false;
        if target_version.is_none() && existing_img.is_some() {
            if let Ok(probed) = ContainerManager::verify_tool_in_image(&image_ref, verify_cmd) {
                probed_output = probed;
                reused_image_only = true;
            }
        }

        if !reused_image_only {
            let ctx = cf.parent().unwrap_or(self.repo_root);
            let backup_ref = format!("{image_base}:pre-update");
            let had_snapshot =
                ContainerManager::snapshot_image_tag(&image_ref, &backup_ref).unwrap_or(false);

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

            let build_out = self.containers.build_image_with_buildah_args(
                &image_ref,
                &cf,
                ctx,
                &build_args,
                Duration::from_secs(1200),
            );
            let (_plan, res) = match build_out {
                Ok(v) => v,
                Err(err) => {
                    if had_snapshot {
                        let _ = ContainerManager::restore_image_tag(&backup_ref, &image_ref);
                    }
                    return Err(err.into());
                }
            };
            if res.exit_code != 0 {
                if had_snapshot {
                    let _ = ContainerManager::restore_image_tag(&backup_ref, &image_ref);
                }
                return Err(InstallationError::VerificationFailed {
                    tool_id: tool.id.clone(),
                    message: res.stderr,
                });
            }
            match ContainerManager::verify_tool_in_image(&image_ref, verify_cmd) {
                Ok(out) => {
                    probed_output = out;
                    if had_snapshot {
                        ContainerManager::remove_image_tag(&backup_ref);
                    }
                }
                Err(e) => {
                    if had_snapshot {
                        let _ = ContainerManager::restore_image_tag(&backup_ref, &image_ref);
                    }
                    return Err(InstallationError::VerificationFailed {
                        tool_id: tool.id.clone(),
                        message: e.to_string(),
                    });
                }
            }
        }

        let images = self.containers.inspect_local_images().unwrap_or_default();
        let digest = images
            .iter()
            .find(|img| img.image_name == image_ref || img.image_name.starts_with(&image_base))
            .and_then(|img| img.digest.clone())
            .unwrap_or_else(|| "local-built".to_string());
        let resolved_ver = target_version
            .map(String::from)
            .or_else(|| tool.version.latest_available_version.clone())
            .or_else(|| probed_output.clone());

        self.containers.track_installed_tool(&cat_image, &tool.id);

        let action_verb = if reused_image_only {
            "Reused & verified existing container image"
        } else {
            "Built and verified container image"
        };
        let notes = match probed_output {
            Some(out) => format!("{action_verb} `{image_ref}` via Buildah/Podman (probe: {out})."),
            None => format!("{action_verb} `{image_ref}` via Buildah/Podman."),
        };

        Ok(ProvisionResult {
            installed_version: resolved_ver,
            container_image: image_ref,
            image_digest: digest,
            verification_passed: true,
            notes,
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
    let deps = resolve_tool_dependencies(
        catalog,
        registry_opt,
        std::slice::from_ref(&tool.id),
        &HashMap::new(),
    )?;
    let existing = get_installed_tool(conn, tool_id)?;
    let vstate = get_version_state(conn, tool_id).ok().flatten();

    let installed_version = existing.as_ref().and_then(|r| r.installed_version.clone());
    let latest_available = vstate
        .as_ref()
        .and_then(|s| s.latest_available_version.clone())
        .or_else(|| tool.version.latest_available_version.clone());

    let compat = assess_tool_compatibility(
        tool,
        host,
        installed_version.as_deref(),
        latest_available.as_deref(),
    );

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
    let short_name = image_ref
        .trim_start_matches("localhost/")
        .split(':')
        .next()
        .unwrap_or(&image_ref);

    let matched_local = local_images
        .iter()
        .find(|img| img.image_name == image_ref || img.image_name.contains(short_name));

    let update_available = match (installed_version.as_deref(), latest_available.as_deref()) {
        (Some(inst), Some(avail)) => compare_versions(inst, avail) == VersionComparison::Newer,
        _ => vstate.as_ref().is_some_and(|s| s.update_available),
    };

    if let (Some(rec), Some(img)) = (&existing, matched_local) {
        let digest_ok = match (&rec.image_digest, &img.digest) {
            (Some(a), Some(b)) => a == b,
            _ => true,
        };
        if rec.install_state == "installed" && digest_ok {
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
                dependencies: deps.ordered_tool_ids,
                verification_passed: true,
                installed_edition: rec.installed_edition.clone(),
                available_editions: tool.editions.clone(),
                message: msg,
            });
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
        dependencies: deps.ordered_tool_ids,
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

    let mut effective_tool = tool.clone();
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

    let prov_res =
        match provisioner.build_and_verify_tool(&effective_tool, requested_ver.as_deref()) {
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
    };
    upsert_installed_tool(conn, &rec)?;

    // Clear update_available flag in tool_version_state if latest == installed
    if let Some(inst_ver) = prov_res.installed_version.as_deref() {
        let _ = conn.execute(
            "UPDATE tool_version_state
             SET update_available = 0
             WHERE tool_id = ?1 AND latest_available_version = ?2",
            params![tool.id, inst_ver],
        );
    }

    let action = if prior.is_some() {
        InstallAction::Updated
    } else {
        InstallAction::Installed
    };

    let _ = record_update_history(
        conn,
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
