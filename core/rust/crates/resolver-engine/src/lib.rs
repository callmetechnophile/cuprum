//! Dependency resolution, cycle detection, conflict checks, and source integrity.

use registry_engine::{RegistryStore, ToolRecord};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ResolverError {
    #[error("unknown dependency `{dependency}` required by `{tool_id}`")]
    MissingDependency { tool_id: String, dependency: String },
    #[error("dependency cycle detected involving `{0}`")]
    DependencyCycle(String),
    #[error("version pin conflict for `{tool_id}`: `{existing}` vs `{requested}`")]
    VersionConflict {
        tool_id: String,
        existing: String,
        requested: String,
    },
    #[error("source integrity failure for `{tool_id}`: {reason}")]
    SourceIntegrityFailed { tool_id: String, reason: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResolutionPlan {
    pub ordered_tool_ids: Vec<String>,
    pub pinned_versions: HashMap<String, Option<String>>,
    pub system_libraries: Vec<String>,
    pub warnings: Vec<String>,
}

pub fn resolve_dependencies(
    store: &RegistryStore,
    root_tool_ids: &[String],
    requested_pins: &HashMap<String, String>,
) -> Result<ResolutionPlan, ResolverError> {
    let tool_map = store.tool_map();
    let mut visiting = HashSet::new();
    let mut visited = HashSet::new();
    let mut ordered = Vec::new();
    let mut pinned_versions: HashMap<String, Option<String>> = HashMap::new();
    let mut sys_libs = HashSet::new();
    let mut warnings = Vec::new();

    for root in root_tool_ids {
        visit(
            root,
            &tool_map,
            requested_pins,
            &mut visiting,
            &mut visited,
            &mut ordered,
            &mut pinned_versions,
            &mut sys_libs,
            &mut warnings,
        )?;
    }

    let mut sorted_libs: Vec<String> = sys_libs.into_iter().collect();
    sorted_libs.sort();

    Ok(ResolutionPlan {
        ordered_tool_ids: ordered,
        pinned_versions,
        system_libraries: sorted_libs,
        warnings,
    })
}

#[allow(clippy::too_many_arguments)]
fn visit(
    tool_id: &str,
    tool_map: &HashMap<&str, &ToolRecord>,
    requested_pins: &HashMap<String, String>,
    visiting: &mut HashSet<String>,
    visited: &mut HashSet<String>,
    ordered: &mut Vec<String>,
    pinned_versions: &mut HashMap<String, Option<String>>,
    sys_libs: &mut HashSet<String>,
    warnings: &mut Vec<String>,
) -> Result<(), ResolverError> {
    if visited.contains(tool_id) {
        return Ok(());
    }
    if !visiting.insert(tool_id.to_string()) {
        return Err(ResolverError::DependencyCycle(tool_id.to_string()));
    }

    let tool = tool_map
        .get(tool_id)
        .copied()
        .ok_or_else(|| ResolverError::MissingDependency {
            tool_id: tool_id.to_string(),
            dependency: tool_id.to_string(),
        })?;

    validate_source_integrity(tool, warnings)?;

    for dep in &tool.dependencies {
        if !tool_map.contains_key(dep.as_str()) {
            return Err(ResolverError::MissingDependency {
                tool_id: tool_id.to_string(),
                dependency: dep.clone(),
            });
        }
        visit(
            dep,
            tool_map,
            requested_pins,
            visiting,
            visited,
            ordered,
            pinned_versions,
            sys_libs,
            warnings,
        )?;
    }

    if let Some(req_pin) = requested_pins.get(tool_id) {
        if let Some(existing_pin) = &tool.version.pinned_version {
            if existing_pin != req_pin {
                return Err(ResolverError::VersionConflict {
                    tool_id: tool_id.to_string(),
                    existing: existing_pin.clone(),
                    requested: req_pin.clone(),
                });
            }
        }
        pinned_versions.insert(tool_id.to_string(), Some(req_pin.clone()));
    } else {
        pinned_versions.insert(tool_id.to_string(), tool.version.pinned_version.clone());
    }

    for lib in &tool.system_libraries {
        sys_libs.insert(lib.clone());
    }

    visiting.remove(tool_id);
    visited.insert(tool_id.to_string());
    ordered.push(tool_id.to_string());
    Ok(())
}

pub fn validate_source_integrity(
    tool: &ToolRecord,
    warnings: &mut Vec<String>,
) -> Result<(), ResolverError> {
    if tool.proprietary_restrictions.is_proprietary
        && tool.proprietary_restrictions.redistribution_allowed
    {
        return Err(ResolverError::SourceIntegrityFailed {
            tool_id: tool.tool_id.clone(),
            reason: "proprietary tool cannot mark redistribution_allowed=true".to_string(),
        });
    }
    if !tool.sources.is_official_upstream {
        warnings.push(format!(
            "Tool `{}` uses an official mirror rather than primary upstream git.",
            tool.tool_id
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn load_store() -> RegistryStore {
        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("..")
            .join("..")
            .join("registry")
            .join("data")
            .join("electronics-tools.json");
        RegistryStore::from_json_file(&p, None).expect("load store")
    }

    #[test]
    fn resolves_dependencies_topologically_without_duplicates() {
        let store = load_store();
        let plan = resolve_dependencies(&store, &["devsim".to_string()], &HashMap::new())
            .expect("resolve devsim");
        let python_pos = plan
            .ordered_tool_ids
            .iter()
            .position(|x| x == "python")
            .unwrap();
        let numpy_pos = plan
            .ordered_tool_ids
            .iter()
            .position(|x| x == "numpy")
            .unwrap();
        let devsim_pos = plan
            .ordered_tool_ids
            .iter()
            .position(|x| x == "devsim")
            .unwrap();
        assert!(python_pos < numpy_pos && numpy_pos < devsim_pos);
        assert!(plan.system_libraries.contains(&"libstdc++6".to_string()));
    }

    #[test]
    fn rejects_unknown_dependencies() {
        let store = load_store();
        let err = resolve_dependencies(&store, &["nonexistent_tool".to_string()], &HashMap::new());
        assert!(err.is_err());
    }
}
