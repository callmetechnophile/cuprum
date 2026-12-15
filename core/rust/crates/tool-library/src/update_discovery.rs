use crate::catalog::{CatalogError, ToolCatalog};
use crate::compatibility::{assess_tool_compatibility, HostTargetSpec};
use crate::dependency_resolver::{resolve_tool_dependencies_for_arch, DependencyError};
use crate::installation_resolver::{install_tool_with_options, InstallationError, ToolProvisioner};
use crate::registry::{list_installed_tools, LibraryRegistryError};
use environment_engine::CanonicalArch;
use jiff::Timestamp;
use registry_engine::RegistryStore;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use thiserror::Error;
use version_discovery_engine::{
    compare_versions, get_version_state, list_all_version_states, set_deferred_until,
    set_ignored_version, VersionComparison,
};

#[derive(Debug, Error)]
pub enum UpdateError {
    #[error(transparent)]
    Catalog(#[from] CatalogError),
    #[error(transparent)]
    Registry(#[from] LibraryRegistryError),
    #[error(transparent)]
    Installation(#[from] InstallationError),
    #[error("explicit user confirmation is required before executing updates")]
    ConfirmationRequired,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateCandidate {
    pub tool_id: String,
    pub name: String,
    pub installed_version: String,
    pub available_version: String,
    pub container_image: String,
    pub compatible: bool,
    pub eligible: bool,
    pub breaking_change_suspected: bool,
    pub dependencies: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed_edition: Option<String>,
    pub reasons: Vec<String>,
    pub release_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdatePlan {
    pub scope: String,
    pub confirmation_required: bool,
    pub eligible_updates: Vec<UpdateCandidate>,
    pub excluded_or_ineligible: Vec<UpdateCandidate>,
    pub total_eligible: usize,
    pub total_excluded: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolUpdateOutcome {
    pub tool_id: String,
    pub previous_version: String,
    pub target_version: String,
    pub succeeded: bool,
    pub prior_installation_preserved: bool,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateExecutionReport {
    pub plan: UpdatePlan,
    pub executed: bool,
    pub results: Vec<ToolUpdateOutcome>,
    pub succeeded_count: usize,
    pub failed_count: usize,
}

pub fn list_available_updates(
    conn: &Connection,
    catalog: &ToolCatalog,
    registry_opt: Option<&RegistryStore>,
    host: &HostTargetSpec,
    exclude_tools: &[String],
) -> Result<UpdatePlan, UpdateError> {
    let installed = list_installed_tools(conn)?;
    let states: HashMap<String, _> = list_all_version_states(conn)
        .unwrap_or_default()
        .into_iter()
        .map(|s| (s.tool_id.clone(), s))
        .collect();
    let excluded: HashSet<&str> = exclude_tools.iter().map(String::as_str).collect();
    let now_iso = Timestamp::now().to_string();
    let host_arch = host.canonical_arch();

    let mut eligible_updates = Vec::new();
    let mut excluded_or_ineligible = Vec::new();

    for inst in installed {
        let Ok(tool) = catalog.get_tool(&inst.tool_id) else {
            continue;
        };
        let state_opt = states.get(&inst.tool_id);
        let avail_from_state_or_catalog = state_opt
            .and_then(|s| s.latest_available_version.clone())
            .or_else(|| tool.version.latest_available_version.clone());
        let Some(inst_ver) = inst.installed_version.clone() else {
            excluded_or_ineligible.push(UpdateCandidate {
                tool_id: tool.id.clone(),
                name: tool.name.clone(),
                installed_version: "unverified".to_string(),
                available_version: avail_from_state_or_catalog
                    .unwrap_or_else(|| "unknown".to_string()),
                container_image: inst.container_image,
                compatible: true,
                eligible: false,
                breaking_change_suspected: false,
                dependencies: tool.dependencies.clone(),
                installed_edition: inst.installed_edition.clone(),
                reasons: vec![
                    "Installed tool version is unverified (`version_unverified`); verify or reinstall explicitly before automated updates."
                        .to_string(),
                ],
                release_url: state_opt.and_then(|s| s.release_url.clone()),
            });
            continue;
        };
        if inst.update_state == "version_unverified" {
            excluded_or_ineligible.push(UpdateCandidate {
                tool_id: tool.id.clone(),
                name: tool.name.clone(),
                installed_version: inst_ver,
                available_version: avail_from_state_or_catalog
                    .unwrap_or_else(|| "unknown".to_string()),
                container_image: inst.container_image,
                compatible: true,
                eligible: false,
                breaking_change_suspected: false,
                dependencies: tool.dependencies.clone(),
                installed_edition: inst.installed_edition.clone(),
                reasons: vec![
                    "Installed tool version status is `version_unverified`; excluded from automated updates."
                        .to_string(),
                ],
                release_url: state_opt.and_then(|s| s.release_url.clone()),
            });
            continue;
        }
        let avail_opt = avail_from_state_or_catalog;

        let Some(avail_ver) = avail_opt else {
            continue;
        };
        if compare_versions(&inst_ver, &avail_ver) != VersionComparison::Newer {
            continue;
        }

        let mut compat = assess_tool_compatibility(tool, host, Some(&inst_ver), Some(&avail_ver));
        if let Some(stored_arch) = inst.target_architecture.as_deref() {
            let stored = CanonicalArch::parse(stored_arch);
            let is_noarch = stored_arch.eq_ignore_ascii_case("noarch")
                || stored_arch.eq_ignore_ascii_case("all");
            if stored != host_arch && !is_noarch {
                compat.compatible = false;
                compat.eligible_for_automated_update = false;
                compat.reasons.push(format!(
                    "Installed target architecture `{}` mismatches host execution architecture `{}`; reinstall required instead of in-place update.",
                    stored_arch,
                    host_arch.canonical_id()
                ));
            }
        }
        if let Some(img_arch) = inst.image_architecture.as_deref() {
            if CanonicalArch::parse(img_arch) != host_arch {
                compat.compatible = false;
                compat.eligible_for_automated_update = false;
                compat.reasons.push(format!(
                    "Recorded container image architecture `{}` mismatches host architecture `{}`.",
                    img_arch,
                    host_arch.canonical_id()
                ));
            }
        }
        let deps = match resolve_tool_dependencies_for_arch(
            catalog,
            registry_opt,
            std::slice::from_ref(&tool.id),
            Some(&host_arch),
            &HashMap::new(),
        ) {
            Ok(r) => r.ordered_tool_ids,
            Err(DependencyError::Resolver(err)) => {
                if matches!(
                    err,
                    resolver_engine::ResolverError::DependencyArchitectureMismatch { .. }
                ) {
                    compat.compatible = false;
                    compat.eligible_for_automated_update = false;
                    compat.reasons.push(err.to_string());
                }
                tool.dependencies.clone()
            }
        };

        if let Some(prop) = &tool.proprietary_restrictions {
            if prop.is_proprietary && !prop.redistribution_allowed {
                compat.eligible_for_automated_update = false;
                compat.reasons.push(
                    "Proprietary software requires vendor installer or manual download update."
                        .to_string(),
                );
            }
        }
        if tool
            .verification_command
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .is_empty()
        {
            compat.eligible_for_automated_update = false;
            compat.reasons.push(
                "No verification_command registered; cannot safely verify automated upgrade."
                    .to_string(),
            );
        }
        if excluded.contains(tool.id.as_str()) {
            compat.eligible_for_automated_update = false;
            compat
                .reasons
                .push("Excluded by user `--exclude` option.".to_string());
        }
        if state_opt.is_some_and(|s| s.ignored_version.as_deref() == Some(avail_ver.as_str())) {
            compat.eligible_for_automated_update = false;
            compat
                .reasons
                .push(format!("Version `{avail_ver}` ignored by user preference."));
        }
        if let Some(deferred) = state_opt
            .and_then(|s| s.deferred_until.as_deref())
            .filter(|d| *d > now_iso.as_str())
        {
            compat.eligible_for_automated_update = false;
            compat.reasons.push(format!(
                "Update deferred until `{deferred}` by user preference."
            ));
        }

        let candidate = UpdateCandidate {
            tool_id: tool.id.clone(),
            name: tool.name.clone(),
            installed_version: inst_ver,
            available_version: avail_ver,
            container_image: inst.container_image,
            compatible: compat.compatible,
            eligible: compat.eligible_for_automated_update,
            breaking_change_suspected: compat.breaking_change_suspected,
            dependencies: deps,
            installed_edition: inst.installed_edition.clone(),
            reasons: compat.reasons,
            release_url: state_opt.and_then(|s| s.release_url.clone()),
        };

        if candidate.eligible && candidate.compatible {
            eligible_updates.push(candidate);
        } else {
            excluded_or_ineligible.push(candidate);
        }
    }

    let eligible_updates = topological_sort_candidates(eligible_updates);
    let total_eligible = eligible_updates.len();
    let total_excluded = excluded_or_ineligible.len();
    Ok(UpdatePlan {
        scope: "all".to_string(),
        confirmation_required: true,
        eligible_updates,
        excluded_or_ineligible,
        total_eligible,
        total_excluded,
    })
}

pub fn inspect_single_tool_update(
    conn: &Connection,
    catalog: &ToolCatalog,
    registry_opt: Option<&RegistryStore>,
    host: &HostTargetSpec,
    tool_id: &str,
) -> Result<Option<UpdateCandidate>, UpdateError> {
    let tool = catalog.get_tool(tool_id)?;
    let Some(inst) = crate::registry::get_installed_tool(conn, tool_id)? else {
        return Ok(None);
    };
    let Some(inst_ver) = inst.installed_version else {
        return Ok(None);
    };
    let state = get_version_state(conn, tool_id).ok().flatten();
    let Some(avail_ver) = state
        .as_ref()
        .and_then(|s| s.latest_available_version.clone())
        .or_else(|| tool.version.latest_available_version.clone())
    else {
        return Ok(None);
    };
    if compare_versions(&inst_ver, &avail_ver) != VersionComparison::Newer {
        return Ok(None);
    }
    let now_iso = Timestamp::now().to_string();
    let host_arch = host.canonical_arch();
    let mut compat = assess_tool_compatibility(tool, host, Some(&inst_ver), Some(&avail_ver));
    if let Some(stored_arch) = inst.target_architecture.as_deref() {
        let stored = CanonicalArch::parse(stored_arch);
        let is_noarch =
            stored_arch.eq_ignore_ascii_case("noarch") || stored_arch.eq_ignore_ascii_case("all");
        if stored != host_arch && !is_noarch {
            compat.compatible = false;
            compat.eligible_for_automated_update = false;
            compat.reasons.push(format!(
                "Installed target architecture `{}` mismatches host execution architecture `{}`; reinstall required instead of in-place update.",
                stored_arch,
                host_arch.canonical_id()
            ));
        }
    }
    if let Some(img_arch) = inst.image_architecture.as_deref() {
        if CanonicalArch::parse(img_arch) != host_arch {
            compat.compatible = false;
            compat.eligible_for_automated_update = false;
            compat.reasons.push(format!(
                "Recorded container image architecture `{}` mismatches host architecture `{}`.",
                img_arch,
                host_arch.canonical_id()
            ));
        }
    }
    if let Some(prop) = &tool.proprietary_restrictions {
        if prop.is_proprietary && !prop.redistribution_allowed {
            compat.eligible_for_automated_update = false;
            compat.reasons.push(
                "Proprietary software requires vendor installer or manual download update."
                    .to_string(),
            );
        }
    }
    if tool
        .verification_command
        .as_deref()
        .is_none_or(|c| c.trim().is_empty())
    {
        compat.eligible_for_automated_update = false;
        compat.reasons.push(
            "Tool lacks a verified `verification_command`; excluded from automated updates."
                .to_string(),
        );
    }
    if state
        .as_ref()
        .is_some_and(|s| s.ignored_version.as_deref() == Some(avail_ver.as_str()))
    {
        compat.eligible_for_automated_update = false;
        compat
            .reasons
            .push(format!("Version `{avail_ver}` ignored by user preference."));
    }
    if let Some(deferred) = state
        .as_ref()
        .and_then(|s| s.deferred_until.as_deref())
        .filter(|d| *d > now_iso.as_str())
    {
        compat.eligible_for_automated_update = false;
        compat.reasons.push(format!(
            "Update deferred until `{deferred}` by user preference."
        ));
    }
    let deps = match resolve_tool_dependencies_for_arch(
        catalog,
        registry_opt,
        std::slice::from_ref(&tool.id),
        Some(&host_arch),
        &HashMap::new(),
    ) {
        Ok(r) => r.ordered_tool_ids,
        Err(DependencyError::Resolver(err)) => {
            if matches!(
                err,
                resolver_engine::ResolverError::DependencyArchitectureMismatch { .. }
            ) {
                compat.compatible = false;
                compat.eligible_for_automated_update = false;
                compat.reasons.push(err.to_string());
            }
            tool.dependencies.clone()
        }
    };

    Ok(Some(UpdateCandidate {
        tool_id: tool.id.clone(),
        name: tool.name.clone(),
        installed_version: inst_ver,
        available_version: avail_ver,
        container_image: inst.container_image,
        compatible: compat.compatible,
        eligible: compat.eligible_for_automated_update,
        breaking_change_suspected: compat.breaking_change_suspected,
        dependencies: deps,
        installed_edition: inst.installed_edition,
        reasons: compat.reasons,
        release_url: state.and_then(|s| s.release_url),
    }))
}

#[allow(clippy::too_many_arguments)]
pub fn execute_tool_update<P: ToolProvisioner>(
    conn: &Connection,
    catalog: &ToolCatalog,
    registry_opt: Option<&RegistryStore>,
    provisioner: &mut P,
    host: &HostTargetSpec,
    tool_id: &str,
    confirmed: bool,
) -> Result<UpdateExecutionReport, UpdateError> {
    let cand = inspect_single_tool_update(conn, catalog, registry_opt, host, tool_id)?;
    let mut eligible = Vec::new();
    let mut excluded = Vec::new();
    if let Some(c) = cand {
        if c.compatible && c.eligible {
            eligible.push(c);
        } else {
            excluded.push(c);
        }
    }
    let plan = UpdatePlan {
        scope: format!("tool:{tool_id}"),
        confirmation_required: true,
        total_eligible: eligible.len(),
        total_excluded: excluded.len(),
        eligible_updates: eligible,
        excluded_or_ineligible: excluded,
    };
    execute_plan(
        conn,
        catalog,
        registry_opt,
        provisioner,
        host,
        plan,
        confirmed,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn execute_update_all<P: ToolProvisioner>(
    conn: &Connection,
    catalog: &ToolCatalog,
    registry_opt: Option<&RegistryStore>,
    provisioner: &mut P,
    host: &HostTargetSpec,
    exclude_tools: &[String],
    selected_tools: Option<&[String]>,
    confirmed: bool,
) -> Result<UpdateExecutionReport, UpdateError> {
    let mut plan = list_available_updates(conn, catalog, registry_opt, host, exclude_tools)?;
    if let Some(selected) = selected_tools {
        let keep: HashSet<&str> = selected.iter().map(String::as_str).collect();
        plan.eligible_updates
            .retain(|c| keep.contains(c.tool_id.as_str()));
        plan.total_eligible = plan.eligible_updates.len();
        plan.scope = "selected".to_string();
    }
    execute_plan(
        conn,
        catalog,
        registry_opt,
        provisioner,
        host,
        plan,
        confirmed,
    )
}

fn execute_plan<P: ToolProvisioner>(
    conn: &Connection,
    catalog: &ToolCatalog,
    registry_opt: Option<&RegistryStore>,
    provisioner: &mut P,
    host: &HostTargetSpec,
    plan: UpdatePlan,
    confirmed: bool,
) -> Result<UpdateExecutionReport, UpdateError> {
    if !confirmed {
        return Ok(UpdateExecutionReport {
            plan,
            executed: false,
            results: Vec::new(),
            succeeded_count: 0,
            failed_count: 0,
        });
    }

    let mut results = Vec::new();
    let mut succeeded_count = 0usize;
    let mut failed_count = 0usize;

    let ordered = topological_sort_candidates(plan.eligible_updates.clone());
    for cand in &ordered {
        let edition_opt = cand.installed_edition.as_deref();
        let preserve_license = edition_opt.is_some_and(|ed_id| {
            catalog
                .get_tool(&cand.tool_id)
                .ok()
                .and_then(|t| t.editions.iter().find(|e| e.id == ed_id))
                .is_some_and(|e| e.requires_license)
        });
        match install_tool_with_options(
            conn,
            catalog,
            registry_opt,
            provisioner,
            host,
            &cand.tool_id,
            Some(&cand.available_version),
            true,
            None,
            edition_opt,
            preserve_license,
        ) {
            Ok(summary) => {
                succeeded_count += 1;
                results.push(ToolUpdateOutcome {
                    tool_id: cand.tool_id.clone(),
                    previous_version: cand.installed_version.clone(),
                    target_version: cand.available_version.clone(),
                    succeeded: true,
                    prior_installation_preserved: false,
                    message: summary.message,
                });
            }
            Err(err) => {
                failed_count += 1;
                // Fail isolated per tool: prior installation stays intact and remaining tools still execute.
                results.push(ToolUpdateOutcome {
                    tool_id: cand.tool_id.clone(),
                    previous_version: cand.installed_version.clone(),
                    target_version: cand.available_version.clone(),
                    succeeded: false,
                    prior_installation_preserved: true,
                    message: format!("Update failed; prior working installation preserved: {err}"),
                });
            }
        }
    }

    Ok(UpdateExecutionReport {
        plan,
        executed: true,
        results,
        succeeded_count,
        failed_count,
    })
}

pub fn defer_tool_update(
    conn: &Connection,
    tool_id: &str,
    until_iso: &str,
) -> Result<(), LibraryRegistryError> {
    set_deferred_until(conn, tool_id, Some(until_iso))?;
    Ok(())
}

pub fn ignore_tool_version(
    conn: &Connection,
    tool_id: &str,
    version: &str,
) -> Result<(), LibraryRegistryError> {
    set_ignored_version(conn, tool_id, Some(version))?;
    Ok(())
}

fn topological_sort_candidates(mut items: Vec<UpdateCandidate>) -> Vec<UpdateCandidate> {
    items.sort_by(|a, b| a.tool_id.cmp(&b.tool_id));
    let by_id: HashMap<String, usize> = items
        .iter()
        .enumerate()
        .map(|(i, c)| (c.tool_id.clone(), i))
        .collect();
    let mut visited = HashSet::new();
    let mut visiting = HashSet::new();
    let mut ordered_idx = Vec::with_capacity(items.len());

    fn visit(
        idx: usize,
        items: &[UpdateCandidate],
        by_id: &HashMap<String, usize>,
        visiting: &mut HashSet<usize>,
        visited: &mut HashSet<usize>,
        ordered_idx: &mut Vec<usize>,
    ) {
        if visited.contains(&idx) || !visiting.insert(idx) {
            return;
        }
        for dep in &items[idx].dependencies {
            if dep != &items[idx].tool_id {
                if let Some(&dep_idx) = by_id.get(dep) {
                    visit(dep_idx, items, by_id, visiting, visited, ordered_idx);
                }
            }
        }
        visiting.remove(&idx);
        visited.insert(idx);
        ordered_idx.push(idx);
    }

    for i in 0..items.len() {
        visit(
            i,
            &items,
            &by_id,
            &mut visiting,
            &mut visited,
            &mut ordered_idx,
        );
    }

    let mut slots: Vec<Option<UpdateCandidate>> = items.into_iter().map(Some).collect();
    ordered_idx
        .into_iter()
        .filter_map(|i| slots[i].take())
        .collect()
}
