use crate::catalog::ToolCatalog;
use registry_engine::RegistryStore;
use resolver_engine::{resolve_dependencies, ResolutionPlan, ResolverError};
use std::collections::{HashMap, HashSet};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum DependencyError {
    #[error(transparent)]
    Resolver(#[from] ResolverError),
}

/// Resolves tool dependency order cleanly without duplicating `resolver-engine`.
/// Prefers `RegistryStore` when available, and gracefully falls back to `ToolCatalog`
/// dependency edges when operating standalone against catalog manifests.
pub fn resolve_tool_dependencies(
    catalog: &ToolCatalog,
    registry_opt: Option<&RegistryStore>,
    root_tool_ids: &[String],
    requested_pins: &HashMap<String, String>,
) -> Result<ResolutionPlan, DependencyError> {
    if let Some(reg) = registry_opt {
        if root_tool_ids.iter().all(|id| reg.get_tool(id).is_ok()) {
            return Ok(resolve_dependencies(reg, root_tool_ids, requested_pins)?);
        }
    }

    let mut visited = HashSet::new();
    let mut visiting = HashSet::new();
    let mut ordered = Vec::new();
    let mut pinned = HashMap::new();
    let mut warnings = Vec::new();

    for root in root_tool_ids {
        visit_catalog(
            catalog,
            root,
            requested_pins,
            &mut visiting,
            &mut visited,
            &mut ordered,
            &mut pinned,
            &mut warnings,
        )?;
    }

    Ok(ResolutionPlan {
        ordered_tool_ids: ordered,
        pinned_versions: pinned,
        system_libraries: Vec::new(),
        warnings,
    })
}

#[allow(clippy::too_many_arguments)]
fn visit_catalog(
    catalog: &ToolCatalog,
    tool_id: &str,
    requested_pins: &HashMap<String, String>,
    visiting: &mut HashSet<String>,
    visited: &mut HashSet<String>,
    ordered: &mut Vec<String>,
    pinned: &mut HashMap<String, Option<String>>,
    warnings: &mut Vec<String>,
) -> Result<(), DependencyError> {
    if visited.contains(tool_id) {
        return Ok(());
    }
    if !visiting.insert(tool_id.to_string()) {
        return Err(DependencyError::Resolver(ResolverError::DependencyCycle(
            tool_id.to_string(),
        )));
    }
    let Ok(tool) = catalog.get_tool(tool_id) else {
        warnings.push(format!(
            "Dependency `{tool_id}` is not registered as a separate canonical tool record."
        ));
        visiting.remove(tool_id);
        visited.insert(tool_id.to_string());
        return Ok(());
    };
    for dep in &tool.dependencies {
        visit_catalog(
            catalog,
            dep,
            requested_pins,
            visiting,
            visited,
            ordered,
            pinned,
            warnings,
        )?;
    }
    visiting.remove(tool_id);
    visited.insert(tool_id.to_string());
    ordered.push(tool.id.clone());
    pinned.insert(
        tool.id.clone(),
        requested_pins
            .get(&tool.id)
            .cloned()
            .or_else(|| tool.version.latest_available_version.clone()),
    );
    Ok(())
}
