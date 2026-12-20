//! Dependency resolution, cycle detection, conflict checks, and source integrity.

use environment_engine::{ArchitecturePreflightGate, CanonicalArch};
use registry_engine::{RegistryStore, ToolRecord};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;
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
    #[error("architecture mismatch for dependency `{dependency}` of `{tool_id}` on `{target}`")]
    DependencyArchitectureMismatch {
        tool_id: String,
        dependency: String,
        target: String,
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
    resolve_dependencies_for_arch(store, root_tool_ids, None, requested_pins)
}

/// Resolves topological dependencies with optional strict target-architecture enforcement across
/// every root tool and every transitive dependency.
pub fn resolve_dependencies_for_arch(
    store: &RegistryStore,
    root_tool_ids: &[String],
    target_arch: Option<&CanonicalArch>,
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
            root,
            &tool_map,
            target_arch,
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
    parent_id: &str,
    tool_id: &str,
    tool_map: &HashMap<&str, &ToolRecord>,
    target_arch: Option<&CanonicalArch>,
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

    if let Some(arch) = target_arch {
        if ArchitecturePreflightGate::check_tool_support(
            &tool.tool_id,
            arch,
            &tool.hardware_requirements.architecture,
        )
        .is_err()
        {
            return Err(ResolverError::DependencyArchitectureMismatch {
                tool_id: parent_id.to_string(),
                dependency: tool.tool_id.clone(),
                target: arch.canonical_id().to_string(),
            });
        }
    }

    validate_source_integrity(tool, warnings)?;

    for dep in &tool.dependencies {
        if !tool_map.contains_key(dep.as_str()) {
            return Err(ResolverError::MissingDependency {
                tool_id: tool_id.to_string(),
                dependency: dep.clone(),
            });
        }
        visit(
            tool_id,
            dep,
            tool_map,
            target_arch,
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConflictFinding {
    pub id: String,
    pub severity: String,
    pub matched_tools: Vec<String>,
    pub packages: Vec<String>,
    pub description: String,
    pub resolution: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PodResolutionPlan {
    pub target_pod: String,
    pub ordered_tool_ids: Vec<String>,
    pub pod_apt_packages: Vec<String>,
    pub pod_python_packages: Vec<String>,
    #[serde(default)]
    pub pinned_python_packages: Vec<String>,
    pub skipped_license_restricted: Vec<String>,
    pub missing_apt_or_source_built: Vec<String>,
    pub conflicts: Vec<ConflictFinding>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct MatrixFile {
    #[serde(default)]
    tools: Vec<MatrixEntry>,
}

#[derive(Debug, Deserialize)]
struct MatrixEntry {
    tool_id: String,
    #[serde(default)]
    system_packages: String,
    #[serde(default)]
    python_and_other_dependencies: String,
    #[serde(default)]
    verification_status: String,
}

pub fn normalize_pod_image_name(raw: &str) -> String {
    let clean = raw
        .trim()
        .strip_prefix("localhost/")
        .unwrap_or(raw.trim())
        .split(':')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    match clean.as_str() {
        "tcad" | "semiconductor_tcad" | "cuprum-tcad" => "cuprum-tcad".to_string(),
        "ic" | "icdesign" | "ic_design" | "cuprum-icdesign" => "cuprum-icdesign".to_string(),
        "fpga" | "fpga_rtl" | "cuprum-fpga" => "cuprum-fpga".to_string(),
        "pcb" | "pcb_cad" | "cuprum-pcb" => "cuprum-pcb".to_string(),
        "embedded" | "embedded_firmware" | "cuprum-embedded" => "cuprum-embedded".to_string(),
        "toolchain" | "programming" | "programming_build" | "cuprum-toolchain" => {
            "cuprum-toolchain".to_string()
        }
        "instrumentation" | "cuprum-instrumentation" => "cuprum-instrumentation".to_string(),
        "rf" | "rf-dsp" | "rf_dsp" | "cuprum-rf-dsp" => "cuprum-rf-dsp".to_string(),
        "aiml" | "ai_ml" | "cuprum-aiml" => "cuprum-aiml".to_string(),
        "infra" | "infrastructure" | "infrastructure_devops" | "cuprum-infra" => {
            "cuprum-infra".to_string()
        }
        "docs" | "documentation" | "documentation_data" | "cuprum-docs" => {
            "cuprum-docs".to_string()
        }
        other => other.to_string(),
    }
}

struct ConflictRule {
    id: &'static str,
    severity: &'static str,
    tools: &'static [&'static str],
    packages: &'static [&'static str],
    description: &'static str,
    resolution: &'static str,
}

fn known_conflict_catalog() -> Vec<ConflictRule> {
    vec![
        ConflictRule {
            id: "CONFLICT-01",
            severity: "high",
            tools: &["mermaid_cli"],
            packages: &["@mermaid-js/mermaid-cli==12.2.0", "nodejs==20.19.2+dfsg-1+deb13u3"],
            description: "@mermaid-js/mermaid-cli 12.2.0 requires Node >=22.13.0 while Debian 13 apt ships nodejs 20.19.2.",
            resolution: "Isolate mermaid_cli in a Node 22 container/runtime or pin @mermaid-js/mermaid-cli@11.x.",
        },
        ConflictRule {
            id: "CONFLICT-03",
            severity: "medium",
            tools: &["ansible", "numpy", "scipy", "jax", "scikit_learn", "gerbonara"],
            packages: &["python>=3.12", "ansible-core>=3.13"],
            description: "Modern PyPI locks require Python >=3.12 (>=3.13 for ansible-core 2.22.1).",
            resolution: "Run inside Debian 13 (Python 3.13.5) isolated /opt/cuprum/venv.",
        },
        ConflictRule {
            id: "CONFLICT-04",
            severity: "high",
            tools: &["elmer_fem", "magic_vlsi", "openems"],
            packages: &["elmerfem-csc", "magic", "openems"],
            description: "Packages elmerfem-csc, magic, and openems are absent from Debian 13 Trixie main APT repositories.",
            resolution: "Exclude missing APT names and build from verified upstream source in dedicated container layers.",
        },
        ConflictRule {
            id: "CONFLICT-05",
            severity: "medium",
            tools: &["pcb_tools", "flatcam", "kicad", "kikit", "gerbonara", "skidl"],
            packages: &["pcb-tools==0.1.6", "numpy==2.5.5"],
            description: "Legacy pcb-tools (0.1.6) and FlatCAM conflict with NumPy 2.x / Python 3.13 stacks.",
            resolution: "Isolate legacy Python tools from modern Python 3.13 pods.",
        },
        ConflictRule {
            id: "CONFLICT-06",
            severity: "medium",
            tools: &["onnxruntime", "openhtf", "litert"],
            packages: &["openhtf>=protobuf 5.28.2", "onnxruntime>=protobuf 4.25.8"],
            description: "Transitive protobuf bounds differ across instrumentation and AI/ML pods.",
            resolution: "Enforce per-pod isolated container/venv boundaries.",
        },
        ConflictRule {
            id: "CONFLICT-07",
            severity: "medium",
            tools: &["saleae_logic", "ovito"],
            packages: &["proprietary"],
            description: "Proprietary/commercial EULAs prohibit automated bundling or redistribution of unredistributable vendor binaries (Saleae Logic 2 freeware and optional OVITO Pro commercial edition; OVITO Basic MIT edition is permitted via official Conda channel and VS Code Server was removed).",
            resolution: "Keep as LICENSE RESTRICTED / externally managed or licensed edition; never bundle unredistributable binaries.",
        },
    ]
}

#[derive(Debug, Clone)]
struct ConflictRuleOwned {
    id: String,
    severity: String,
    tools: Vec<String>,
    packages: Vec<String>,
    description: String,
    resolution: String,
}

fn strip_yaml_quotes(raw: &str) -> String {
    let t = raw.trim();
    if t.len() >= 2
        && ((t.starts_with('\'') && t.ends_with('\'')) || (t.starts_with('"') && t.ends_with('"')))
    {
        t[1..t.len() - 1].to_string()
    } else {
        t.to_string()
    }
}

fn load_conflict_catalog(repo_root: &Path) -> Result<Vec<ConflictRuleOwned>, ResolverError> {
    let yaml_path = repo_root
        .join("dependencies")
        .join("dependency-conflicts.yaml");
    if !yaml_path.exists() {
        return Ok(known_conflict_catalog()
            .into_iter()
            .map(|r| ConflictRuleOwned {
                id: r.id.to_string(),
                severity: r.severity.to_string(),
                tools: r.tools.iter().map(|s| (*s).to_string()).collect(),
                packages: r.packages.iter().map(|s| (*s).to_string()).collect(),
                description: r.description.to_string(),
                resolution: r.resolution.to_string(),
            })
            .collect());
    }
    let raw =
        std::fs::read_to_string(&yaml_path).map_err(|e| ResolverError::SourceIntegrityFailed {
            tool_id: "dependency-conflicts.yaml".to_string(),
            reason: format!("failed to read `{}`: {e}", yaml_path.display()),
        })?;

    let mut rules: Vec<ConflictRuleOwned> = Vec::new();
    let mut current: Option<ConflictRuleOwned> = None;
    let mut active_list: Option<&'static str> = None;
    let mut active_scalar: Option<&'static str> = None;
    let mut in_conflicts = false;

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if trimmed.starts_with("conflicts:") {
            in_conflicts = true;
            continue;
        }
        if !in_conflicts {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("- id:") {
            if let Some(prev) = current.take() {
                rules.push(prev);
            }
            active_list = None;
            active_scalar = None;
            current = Some(ConflictRuleOwned {
                id: strip_yaml_quotes(rest),
                severity: String::new(),
                tools: Vec::new(),
                packages: Vec::new(),
                description: String::new(),
                resolution: String::new(),
            });
            continue;
        }
        let Some(item) = current.as_mut() else {
            continue;
        };
        if trimmed == "tools:" {
            active_list = Some("tools");
            active_scalar = None;
        } else if trimmed == "packages:" {
            active_list = Some("packages");
            active_scalar = None;
        } else if let Some(val) = trimmed.strip_prefix("severity:") {
            active_list = None;
            active_scalar = None;
            item.severity = strip_yaml_quotes(val);
        } else if let Some(val) = trimmed.strip_prefix("description:") {
            active_list = None;
            active_scalar = Some("description");
            item.description = strip_yaml_quotes(val);
        } else if let Some(val) = trimmed.strip_prefix("resolution:") {
            active_list = None;
            active_scalar = Some("resolution");
            item.resolution = strip_yaml_quotes(val);
        } else if let Some(entry) = trimmed.strip_prefix("- ") {
            match active_list {
                Some("tools") => item.tools.push(strip_yaml_quotes(entry)),
                Some("packages") => item.packages.push(strip_yaml_quotes(entry)),
                _ => {}
            }
        } else if line.starts_with("    ") || line.starts_with("  ") {
            let cont = strip_yaml_quotes(trimmed);
            match active_scalar {
                Some("description") => {
                    if !item.description.is_empty() {
                        item.description.push(' ');
                    }
                    item.description.push_str(&cont);
                }
                Some("resolution") => {
                    if !item.resolution.is_empty() {
                        item.resolution.push(' ');
                    }
                    item.resolution.push_str(&cont);
                }
                _ => {}
            }
        }
    }
    if let Some(prev) = current.take() {
        rules.push(prev);
    }
    if rules.is_empty() {
        return Err(ResolverError::SourceIntegrityFailed {
            tool_id: "dependency-conflicts.yaml".to_string(),
            reason: "conflict catalog parsed zero rules".to_string(),
        });
    }
    Ok(rules)
}

fn normalize_pep503(name: &str) -> String {
    name.trim().to_ascii_lowercase().replace('_', "-")
}

fn load_python_lock_pins(repo_root: &Path) -> Result<HashMap<String, String>, ResolverError> {
    let lock_path = repo_root
        .join("dependencies")
        .join("python-requirements.lock");
    if !lock_path.exists() {
        return Ok(HashMap::new());
    }
    let raw =
        std::fs::read_to_string(&lock_path).map_err(|e| ResolverError::SourceIntegrityFailed {
            tool_id: "python-requirements.lock".to_string(),
            reason: format!("failed to read `{}`: {e}", lock_path.display()),
        })?;

    let mut pins = HashMap::new();
    for (idx, line) in raw.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let spec_part = trimmed.split('#').next().unwrap_or("").trim();
        let Some((pkg, ver)) = spec_part.split_once("==") else {
            return Err(ResolverError::SourceIntegrityFailed {
                tool_id: "python-requirements.lock".to_string(),
                reason: format!(
                    "malformed pinned requirement at line {}: `{trimmed}`",
                    idx + 1
                ),
            });
        };
        let valid_pkg = !pkg.is_empty()
            && pkg
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'));
        let valid_ver = !ver.is_empty()
            && ver
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'+' | b'_' | b'-'));
        if !valid_pkg || !valid_ver {
            return Err(ResolverError::SourceIntegrityFailed {
                tool_id: "python-requirements.lock".to_string(),
                reason: format!(
                    "invalid package or version token at line {}: `{spec_part}`",
                    idx + 1
                ),
            });
        }
        pins.insert(normalize_pep503(pkg), format!("{pkg}=={ver}"));
    }
    Ok(pins)
}

fn load_matrix_index(repo_root: &Path) -> HashMap<String, MatrixEntry> {
    let matrix_path = repo_root
        .join("reports")
        .join("dependency-audit")
        .join("tool-dependency-matrix.json");
    let Ok(raw) = std::fs::read_to_string(matrix_path) else {
        return HashMap::new();
    };
    let Ok(parsed) = serde_json::from_str::<MatrixFile>(&raw) else {
        return HashMap::new();
    };
    parsed
        .tools
        .into_iter()
        .map(|entry| (entry.tool_id.clone(), entry))
        .collect()
}

fn absent_distro_packages(
    distro_id: Option<&str>,
    distro_version: Option<&str>,
) -> &'static [&'static str] {
    match (
        distro_id.map(|s| s.trim().to_ascii_lowercase()).as_deref(),
        distro_version.map(str::trim),
    ) {
        (Some("debian"), Some("13")) | (Some("debian"), None) | (None, _) => {
            &["elmerfem-csc", "magic", "openems"]
        }
        (Some("ubuntu"), _) => &["elmerfem-csc", "magic", "openems"],
        _ => &[],
    }
}

/// Resolves pod-level or explicit-subset dependencies, APT/Python packages, and dependency conflicts.
pub fn resolve_pod_dependencies(
    store: &RegistryStore,
    repo_root: &Path,
    pod_name_or_category: &str,
    requested_tool_ids: Option<&[String]>,
) -> Result<PodResolutionPlan, ResolverError> {
    resolve_pod_dependencies_for_platform(
        store,
        repo_root,
        pod_name_or_category,
        requested_tool_ids,
        None,
        None,
    )
}

/// Distribution-parameterized pod dependency resolver.
pub fn resolve_pod_dependencies_for_platform(
    store: &RegistryStore,
    repo_root: &Path,
    pod_name_or_category: &str,
    requested_tool_ids: Option<&[String]>,
    distro_id: Option<&str>,
    distro_version: Option<&str>,
) -> Result<PodResolutionPlan, ResolverError> {
    let target_pod = normalize_pod_image_name(pod_name_or_category);
    let mut warnings = Vec::new();
    let mut skipped_license_restricted = Vec::new();
    let mut candidate_roots = Vec::new();

    if let Some(explicit_ids) = requested_tool_ids {
        for tid in explicit_ids {
            let Some(tool) = store.tool_map().get(tid.as_str()).copied() else {
                return Err(ResolverError::MissingDependency {
                    tool_id: target_pod,
                    dependency: tid.clone(),
                });
            };
            if tool.proprietary_restrictions.is_proprietary
                && !tool.proprietary_restrictions.redistribution_allowed
            {
                return Err(ResolverError::SourceIntegrityFailed {
                    tool_id: tid.clone(),
                    reason: "Tool is LICENSE RESTRICTED (proprietary); automated installation is blocked."
                        .to_string(),
                });
            }
            candidate_roots.push(tid.clone());
        }
    } else {
        let mut sorted_tools: Vec<&ToolRecord> = store.tool_map().into_values().collect();
        sorted_tools.sort_by(|a, b| a.tool_id.cmp(&b.tool_id));
        for tool in sorted_tools {
            let cat_img = tool.container.category_image.trim();
            if cat_img == target_pod {
                if tool.proprietary_restrictions.is_proprietary
                    && !tool.proprietary_restrictions.redistribution_allowed
                {
                    skipped_license_restricted.push(tool.tool_id.clone());
                    continue;
                }
                candidate_roots.push(tool.tool_id.clone());
            }
        }
        if candidate_roots.is_empty() && skipped_license_restricted.is_empty() {
            return Err(ResolverError::MissingDependency {
                tool_id: target_pod.clone(),
                dependency: format!("pod:{target_pod}"),
            });
        }
    }

    let plan = resolve_dependencies(store, &candidate_roots, &HashMap::new())?;
    warnings.extend(plan.warnings);

    let matrix = load_matrix_index(repo_root);
    let lock_pins = load_python_lock_pins(repo_root)?;
    let conflict_rules = load_conflict_catalog(repo_root)?;
    let absent_distro_apt = absent_distro_packages(distro_id, distro_version);
    let mut pod_apt = BTreeSet::new();
    let mut pod_py = BTreeSet::new();
    let mut pinned_py = BTreeSet::new();
    let mut missing_apt = BTreeSet::new();
    let tool_map = store.tool_map();

    for tid in &plan.ordered_tool_ids {
        if let Some(tool) = tool_map.get(tid.as_str()).copied() {
            if tool.proprietary_restrictions.is_proprietary
                && !tool.proprietary_restrictions.redistribution_allowed
            {
                skipped_license_restricted.push(tid.clone());
                continue;
            }
        }
        if let Some(entry) = matrix.get(tid) {
            if entry
                .verification_status
                .eq_ignore_ascii_case("LICENSE RESTRICTED")
            {
                skipped_license_restricted.push(tid.clone());
                continue;
            }
            for token in entry.system_packages.split([',', ';']).map(str::trim) {
                if token.is_empty() || token.starts_with("none") || token.contains(' ') {
                    continue;
                }
                if absent_distro_apt.contains(&token) {
                    missing_apt.insert(token.to_string());
                } else {
                    pod_apt.insert(token.to_string());
                }
            }
            for py_tok in entry
                .python_and_other_dependencies
                .split(',')
                .map(|s| s.split(';').next().unwrap_or("").trim())
            {
                if py_tok.is_empty() || py_tok == "none" || py_tok.contains(' ') {
                    continue;
                }
                pod_py.insert(py_tok.to_string());
                if let Some(pinned) = lock_pins.get(&normalize_pep503(py_tok)) {
                    pinned_py.insert(pinned.clone());
                }
            }
        }
    }
    skipped_license_restricted.sort();
    skipped_license_restricted.dedup();

    let all_seen_tools: HashSet<&str> = plan
        .ordered_tool_ids
        .iter()
        .chain(skipped_license_restricted.iter())
        .map(String::as_str)
        .collect();
    let mut conflicts = Vec::new();
    for rule in conflict_rules {
        let matched: Vec<String> = rule
            .tools
            .iter()
            .filter(|t| all_seen_tools.contains(t.as_str()))
            .cloned()
            .collect();
        if !matched.is_empty() {
            conflicts.push(ConflictFinding {
                id: rule.id,
                severity: rule.severity,
                matched_tools: matched,
                packages: rule.packages,
                description: rule.description,
                resolution: rule.resolution,
            });
        }
    }

    if !missing_apt.is_empty() {
        warnings.push(format!(
            "Pod `{target_pod}` excludes missing Debian 13 APT package(s) ({}); upstream source build required.",
            missing_apt.iter().cloned().collect::<Vec<_>>().join(", ")
        ));
    }

    Ok(PodResolutionPlan {
        target_pod,
        ordered_tool_ids: plan.ordered_tool_ids,
        pod_apt_packages: pod_apt.into_iter().collect(),
        pod_python_packages: pod_py.into_iter().collect(),
        pinned_python_packages: pinned_py.into_iter().collect(),
        skipped_license_restricted,
        missing_apt_or_source_built: missing_apt.into_iter().collect(),
        conflicts,
        warnings,
    })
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

    #[test]
    fn resolves_pod_dependencies_with_conflict_detection_and_license_gate() {
        let store = load_store();
        let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("..")
            .join("..");
        let fpga =
            resolve_pod_dependencies(&store, &repo_root, "fpga", None).expect("resolve fpga pod");
        assert_eq!(fpga.target_pod, "cuprum-fpga");
        assert!(fpga.ordered_tool_ids.contains(&"yosys".to_string()));
        assert!(fpga.pod_apt_packages.contains(&"yosys".to_string()));
        assert!(fpga.pod_python_packages.contains(&"cocotb".to_string()));
        assert!(fpga
            .pinned_python_packages
            .iter()
            .any(|p| p.starts_with("cocotb==")));

        let pcb = resolve_pod_dependencies(&store, &repo_root, "cuprum-pcb", None)
            .expect("resolve pcb pod");
        assert!(pcb
            .missing_apt_or_source_built
            .contains(&"openems".to_string()));
        assert!(pcb.conflicts.iter().any(|c| c.id == "CONFLICT-04"));
        assert!(pcb.conflicts.iter().any(|c| c.id == "CONFLICT-05"));

        let restricted = resolve_pod_dependencies(
            &store,
            &repo_root,
            "cuprum-instrumentation",
            Some(&["saleae_logic".to_string()]),
        );
        assert!(matches!(
            restricted,
            Err(ResolverError::SourceIntegrityFailed { .. })
        ));
    }

    #[test]
    fn parses_dependency_conflicts_yaml_and_rejects_malformed_lockfile() {
        let store = load_store();
        let tmp =
            std::env::temp_dir().join(format!("cuprum_resolver_lock_test_{}", std::process::id()));
        let deps = tmp.join("dependencies");
        std::fs::create_dir_all(&deps).unwrap();
        let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("..")
            .join("..");
        std::fs::copy(
            repo_root
                .join("dependencies")
                .join("dependency-conflicts.yaml"),
            deps.join("dependency-conflicts.yaml"),
        )
        .unwrap();
        std::fs::write(
            deps.join("python-requirements.lock"),
            "numpy==2.5.5\n        Copyright (c) 2\n",
        )
        .unwrap();

        let err = resolve_pod_dependencies(&store, &tmp, "fpga", None);
        let _ = std::fs::remove_dir_all(&tmp);
        assert!(matches!(
            err,
            Err(ResolverError::SourceIntegrityFailed { .. })
        ));
    }
}
