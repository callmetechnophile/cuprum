use crate::catalog::{CatalogError, ToolCatalog};
use crate::compatibility::{assess_tool_compatibility, HostTargetSpec};
use crate::dependency_resolver::resolve_tool_dependencies;
use crate::installation_resolver::{install_tool_on_demand, InstallationError, ToolProvisioner};
use crate::registry::{list_installed_tools, LibraryRegistryError};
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

    let mut eligible_updates = Vec::new();
    let mut excluded_or_ineligible = Vec::new();

    for inst in installed {
        let Some(inst_ver) = inst.installed_version.clone() else {
            continue;
        };
        let Ok(tool) = catalog.get_tool(&inst.tool_id) else {
            continue;
        };
        let state_opt = states.get(&inst.tool_id);
        let avail_opt = state_opt
            .and_then(|s| s.latest_available_version.clone())
            .or_else(|| tool.version.latest_available_version.clone());

        let Some(avail_ver) = avail_opt else {
            continue;
        };
        if compare_versions(&inst_ver, &avail_ver) != VersionComparison::Newer {
            continue;
        }

        let mut compat = assess_tool_compatibility(tool, host, Some(&inst_ver), Some(&avail_ver));
        let deps = resolve_tool_dependencies(
            catalog,
            registry_opt,
            std::slice::from_ref(&tool.id),
            &HashMap::new(),
        )
        .map(|r| r.ordered_tool_ids)
        .unwrap_or_else(|_| tool.dependencies.clone());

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
            reasons: compat.reasons,
            release_url: state_opt.and_then(|s| s.release_url.clone()),
        };

        if candidate.eligible && candidate.compatible {
            eligible_updates.push(candidate);
        } else {
            excluded_or_ineligible.push(candidate);
        }
    }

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
    let compat = assess_tool_compatibility(tool, host, Some(&inst_ver), Some(&avail_ver));
    let deps = resolve_tool_dependencies(
        catalog,
        registry_opt,
        std::slice::from_ref(&tool.id),
        &HashMap::new(),
    )
    .map(|r| r.ordered_tool_ids)
    .unwrap_or_else(|_| tool.dependencies.clone());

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

    for cand in &plan.eligible_updates {
        match install_tool_on_demand(
            conn,
            catalog,
            registry_opt,
            provisioner,
            host,
            &cand.tool_id,
            Some(&cand.available_version),
            true,
            None,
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
