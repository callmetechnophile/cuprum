use crate::catalog::ToolCatalog;
use crate::compatibility::{assess_tool_compatibility, HostTargetSpec};
use crate::registry::{list_installed_tools, LibraryRegistryError};
use chrono::{DateTime, Utc};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use version_discovery_engine::{
    compare_versions, evaluate_schedule, list_all_version_states, VersionComparison,
    DEFAULT_DISCOVERY_INTERVAL_HOURS,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StartupUpdateItem {
    pub tool_id: String,
    pub name: String,
    pub installed_version: String,
    pub available_version: String,
    pub status_label: String,
    pub compatible: bool,
    pub breaking_change_suspected: bool,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StartupUpdateReport {
    pub never_checked: bool,
    pub discovery_overdue: bool,
    pub background_check_recommended: bool,
    pub last_check_failed: bool,
    pub last_successful_check_at: Option<String>,
    pub total_installed_tools: usize,
    pub updates_available: usize,
    pub incompatible_updates: usize,
    pub up_to_date: usize,
    pub unknown_status: usize,
    pub updates: Vec<StartupUpdateItem>,
    pub summary_line: String,
    pub formatted_report: String,
    pub no_tools_modified: bool,
}

pub fn build_startup_update_report(
    conn: &Connection,
    catalog: &ToolCatalog,
    host: &HostTargetSpec,
    now: DateTime<Utc>,
) -> Result<StartupUpdateReport, LibraryRegistryError> {
    let schedule = evaluate_schedule(conn, now, DEFAULT_DISCOVERY_INTERVAL_HOURS)?;
    let installed = list_installed_tools(conn)?;
    let states: HashMap<String, _> = list_all_version_states(conn)?
        .into_iter()
        .map(|s| (s.tool_id.clone(), s))
        .collect();

    let last_check_failed = schedule
        .last_run_status
        .as_deref()
        .is_some_and(|s| s == "failed" || s == "partial_failure");

    let mut updates = Vec::new();
    let mut up_to_date = 0usize;
    let mut unknown_status = 0usize;
    let mut incompatible_updates = 0usize;

    for row in &installed {
        let Some(inst_ver) = row.installed_version.as_deref() else {
            unknown_status += 1;
            continue;
        };
        let state_opt = states.get(&row.tool_id);
        let Some(state) = state_opt else {
            unknown_status += 1;
            continue;
        };

        // Check failed or source unavailable with no prior verified version
        let avail_opt = state
            .latest_available_version
            .as_deref()
            .or(state.last_verified_upstream_version.as_deref());

        let Some(avail_ver) = avail_opt else {
            unknown_status += 1;
            continue;
        };

        if matches!(
            state.check_status.as_str(),
            "source_unavailable" | "rate_limited" | "version_inconclusive" | "never_checked"
        ) {
            // Still compare against preserved prior version if one exists, otherwise count unknown.
            if state.last_verified_upstream_version.is_none() {
                unknown_status += 1;
                continue;
            }
        }

        // Respect ignore / defer preferences
        if state.ignored_version.as_deref() == Some(avail_ver) {
            up_to_date += 1;
            continue;
        }
        if let Some(def_str) = state.deferred_until.as_deref() {
            if let Ok(def_dt) = DateTime::parse_from_rfc3339(def_str) {
                if now < def_dt.with_timezone(&Utc) {
                    up_to_date += 1;
                    continue;
                }
            }
        }

        match compare_versions(inst_ver, avail_ver) {
            VersionComparison::Newer => {
                let Ok(tool) = catalog.get_tool(&row.tool_id) else {
                    continue;
                };
                let compat =
                    assess_tool_compatibility(tool, host, Some(inst_ver), Some(avail_ver));
                let label = if !compat.compatible {
                    incompatible_updates += 1;
                    "Incompatible".to_string()
                } else if compat.breaking_change_suspected {
                    "Available (Major Upgrade)".to_string()
                } else {
                    "Available".to_string()
                };
                updates.push(StartupUpdateItem {
                    tool_id: tool.id.clone(),
                    name: tool.name.clone(),
                    installed_version: inst_ver.to_string(),
                    available_version: avail_ver.to_string(),
                    status_label: label,
                    compatible: compat.compatible,
                    breaking_change_suspected: compat.breaking_change_suspected,
                    notes: compat.reasons,
                });
            }
            VersionComparison::Same | VersionComparison::Older => {
                up_to_date += 1;
            }
            VersionComparison::Inconclusive => {
                unknown_status += 1;
            }
        }
    }

    let total_installed_tools = installed.len();
    let updates_available = updates.len();

    let summary_line = if schedule.never_checked {
        "Cuprum: Initial version discovery is required.\nStart metadata check now?".to_string()
    } else if last_check_failed && updates_available == 0 {
        "Cuprum: Unable to verify some upstream versions.\nPreviously verified version information has been preserved.".to_string()
    } else if updates_available == 0 && unknown_status == 0 {
        "Cuprum: All installed tools are up to date.".to_string()
    } else if updates_available == 0 {
        format!(
            "Cuprum: {unknown_status} installed tool(s) could not verify upstream versions; {up_to_date} up to date."
        )
    } else {
        format!(
            "Cuprum: {updates_available} update(s) available across {total_installed_tools} installed tools."
        )
    };

    let formatted_report = render_report(
        &schedule.last_successful_run_at,
        schedule.never_checked,
        last_check_failed,
        total_installed_tools,
        updates_available,
        up_to_date,
        unknown_status,
        &updates,
        &summary_line,
    );

    Ok(StartupUpdateReport {
        never_checked: schedule.never_checked,
        discovery_overdue: schedule.is_overdue,
        background_check_recommended: schedule.never_checked || schedule.is_overdue,
        last_check_failed,
        last_successful_check_at: schedule.last_successful_run_at,
        total_installed_tools,
        updates_available,
        incompatible_updates,
        up_to_date,
        unknown_status,
        updates,
        summary_line,
        formatted_report,
        no_tools_modified: true,
    })
}

#[allow(clippy::too_many_arguments)]
fn render_report(
    last_ok: &Option<String>,
    never_checked: bool,
    last_check_failed: bool,
    total_installed: usize,
    updates_available: usize,
    up_to_date: usize,
    unknown_status: usize,
    updates: &[StartupUpdateItem],
    summary_line: &str,
) -> String {
    if updates.is_empty() && !never_checked && !last_check_failed && unknown_status == 0 {
        return summary_line.to_string();
    }
    if never_checked && total_installed == 0 {
        return summary_line.to_string();
    }

    let mut lines = Vec::new();
    lines.push("========================================".to_string());
    lines.push("          CUPRUM UPDATE REPORT".to_string());
    lines.push("========================================".to_string());
    lines.push(String::new());
    lines.push("Version discovery:".to_string());
    match last_ok {
        Some(ts) => lines.push(format!("Last successful check: {ts}")),
        None => lines.push("Last successful check: never".to_string()),
    }
    if last_check_failed {
        lines.push("Warning: Some upstream sources failed to respond; cached versions retained.".to_string());
    }
    lines.push(String::new());

    if !updates.is_empty() {
        lines.push("Tools with available updates:".to_string());
        lines.push(String::new());
        for (idx, item) in updates.iter().enumerate() {
            lines.push(format!("{}. {}", idx + 1, item.name));
            lines.push(format!("   Installed: {}", item.installed_version));
            lines.push(format!("   Available: {}", item.available_version));
            lines.push(format!("   Update status: {}", item.status_label));
            lines.push(String::new());
        }
    } else {
        lines.push(summary_line.to_string());
        lines.push(String::new());
    }

    lines.push(format!("Total installed tools: {total_installed}"));
    lines.push(format!("Updates available: {updates_available}"));
    lines.push(format!("Up-to-date: {up_to_date}"));
    lines.push(format!("Unknown status: {unknown_status}"));
    lines.push(String::new());
    lines.push("Choose:".to_string());
    lines.push(String::new());
    lines.push("1. Update all eligible tools".to_string());
    lines.push("2. Inspect individual updates".to_string());
    lines.push("3. Update selected tools".to_string());
    lines.push("4. Remind me later".to_string());
    lines.push("5. Ignore these versions".to_string());
    lines.push(String::new());
    lines.push("No tools have been modified.".to_string());
    lines.push("========================================".to_string());
    lines.join("\n")
}
