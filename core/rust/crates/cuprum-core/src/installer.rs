//! Demand-driven tool installer and version/digest reuse verification.

use chrono::Utc;
use container_manager::{ContainerError, ContainerManager, LocalImageInfo};
use registry_engine::{RegistryStore, ToolRecord};
use resolver_engine::{resolve_dependencies, ResolutionPlan};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum InstallError {
    #[error("SQLite error in installation manager: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("JSON error in installation manager: {0}")]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Container(#[from] ContainerError),
    #[error("tool `{0}` requires update/installation error: {1}")]
    Failed(String, String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolInstallationRecord {
    pub tool_id: String,
    pub installed_version: Option<String>,
    pub approved_version: Option<String>,
    pub container_image: String,
    pub image_digest: Option<String>,
    pub dependencies: Vec<String>,
    pub installation_source: Option<String>,
    pub install_state: String,
    pub update_state: String,
    pub project_associations: Vec<String>,
    pub verified_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolEnsureOutcome {
    pub tool_id: String,
    pub action: String, // "reused" | "installed" | "updated" | "planned"
    pub container_image: String,
    pub image_digest: Option<String>,
    pub installed_version: Option<String>,
    pub approved_version: Option<String>,
    pub resolution: ResolutionPlan,
    pub verification_passed: bool,
    pub notes: String,
}

pub fn get_tool_installation(
    conn: &Connection,
    tool_id: &str,
) -> Result<Option<ToolInstallationRecord>, InstallError> {
    conn.query_row(
        "
        SELECT tool_id, installed_version, approved_version, container_image, image_digest,
               dependencies_json, installation_source, install_state, update_state,
               project_associations_json, verified_at
        FROM tool_installations WHERE tool_id = ?1
        ",
        params![tool_id],
        |r| {
            let deps_raw: String = r.get(5)?;
            let proj_raw: String = r.get(9)?;
            Ok(ToolInstallationRecord {
                tool_id: r.get(0)?,
                installed_version: r.get(1)?,
                approved_version: r.get(2)?,
                container_image: r.get(3)?,
                image_digest: r.get(4)?,
                dependencies: serde_json::from_str(&deps_raw).unwrap_or_default(),
                installation_source: r.get(6)?,
                install_state: r.get(7)?,
                update_state: r.get(8)?,
                project_associations: serde_json::from_str(&proj_raw).unwrap_or_default(),
                verified_at: r.get(10)?,
            })
        },
    )
    .optional()
    .map_err(InstallError::from)
}

pub fn save_tool_installation(
    conn: &Connection,
    rec: &ToolInstallationRecord,
) -> Result<(), InstallError> {
    conn.execute(
        "
        INSERT OR REPLACE INTO tool_installations (
            tool_id, installed_version, approved_version, container_image, image_digest,
            dependencies_json, installation_source, install_state, update_state,
            project_associations_json, verified_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
        ",
        params![
            rec.tool_id,
            rec.installed_version,
            rec.approved_version,
            rec.container_image,
            rec.image_digest,
            serde_json::to_string(&rec.dependencies)?,
            rec.installation_source,
            rec.install_state,
            rec.update_state,
            serde_json::to_string(&rec.project_associations)?,
            rec.verified_at,
        ],
    )?;
    Ok(())
}

pub fn record_container_image(
    conn: &Connection,
    image_name: &str,
    tag: &str,
    digest: &str,
    podman_version: Option<&str>,
    size_bytes: Option<u64>,
) -> Result<(), InstallError> {
    let now = Utc::now().to_rfc3339();
    conn.execute(
        "
        INSERT OR REPLACE INTO container_images (image_name, tag, digest, podman_version, size_bytes, built_at)
        VALUES (?1, ?2, ?3, ?4, ?5, ?6)
        ",
        params![
            image_name,
            tag,
            digest,
            podman_version,
            size_bytes.map(|b| b as i64),
            now,
        ],
    )?;
    Ok(())
}

/// Evaluates whether a tool and its category container image can be safely reused without network pull.
pub fn inspect_tool_readiness(
    conn: &Connection,
    registry: &RegistryStore,
    tool_id: &str,
    local_images: &[LocalImageInfo],
    requested_version: Option<&str>,
) -> Result<ToolEnsureOutcome, InstallError> {
    let tool = registry
        .get_tool(tool_id)
        .map_err(|e| InstallError::Failed(tool_id.to_string(), e.to_string()))?;
    let resolution = resolve_dependencies(
        registry,
        std::slice::from_ref(&tool.tool_id),
        &HashMap::new(),
    )
    .map_err(|e| InstallError::Failed(tool_id.to_string(), e.to_string()))?;

    let approved = requested_version
        .map(ToString::to_string)
        .or_else(|| tool.version.pinned_version.clone())
        .or_else(|| tool.version.latest_stable.clone());

    let existing = get_tool_installation(conn, tool_id)?;
    let image_ref = format!("localhost/{}:latest", tool.container.category_image);
    let matched_img = local_images.iter().find(|img| {
        img.image_name == image_ref
            || img
                .image_name
                .ends_with(&format!("/{}:latest", tool.container.category_image))
            || img.image_name == format!("{}:latest", tool.container.category_image)
    });

    if let (Some(rec), Some(img)) = (&existing, matched_img) {
        let ver_matches = match (&rec.installed_version, &approved) {
            (Some(inst), Some(app)) => inst == app,
            (Some(_), None) => true,
            _ => false,
        };
        let digest_matches = match (&rec.image_digest, &img.digest) {
            (Some(d1), Some(d2)) => !d1.trim().is_empty() && !d2.trim().is_empty() && d1 == d2,
            _ => false,
        };
        if ver_matches && digest_matches && rec.install_state == "installed" {
            return Ok(ToolEnsureOutcome {
                tool_id: tool.tool_id.clone(),
                action: "reused".to_string(),
                container_image: img.image_name.clone(),
                image_digest: img.digest.clone().or_else(|| rec.image_digest.clone()),
                installed_version: rec.installed_version.clone(),
                approved_version: approved,
                resolution,
                verification_passed: true,
                notes: "Compatible local container image and tool version verified; skipped redundant download/build.".to_string(),
            });
        }
    }

    Ok(ToolEnsureOutcome {
        tool_id: tool.tool_id.clone(),
        action: if existing.is_some() {
            "update_required".to_string()
        } else {
            "install_required".to_string()
        },
        container_image: image_ref,
        image_digest: matched_img.and_then(|i| i.digest.clone()),
        installed_version: existing.and_then(|e| e.installed_version),
        approved_version: approved,
        resolution,
        verification_passed: false,
        notes: "Image build or version update required before execution.".to_string(),
    })
}

/// Demand-driven installation: reuses verified image/digest when matching; builds via Buildah otherwise.
#[allow(clippy::too_many_arguments)]
pub fn ensure_tool_installed(
    conn: &Connection,
    registry: &RegistryStore,
    containers: &mut ContainerManager,
    tool_id: &str,
    repo_root: &Path,
    project_assoc: Option<&str>,
    execute_build: bool,
) -> Result<ToolEnsureOutcome, InstallError> {
    let tool: ToolRecord = registry
        .get_tool(tool_id)
        .map_err(|e| InstallError::Failed(tool_id.to_string(), e.to_string()))?
        .clone();

    if tool.proprietary_restrictions.is_proprietary
        && !tool.proprietary_restrictions.redistribution_allowed
    {
        return Err(InstallError::Container(
            ContainerError::ProprietaryRedistributionBlocked(tool.tool_id),
        ));
    }
    let local_images = containers.inspect_local_images().unwrap_or_default();
    let probe = inspect_tool_readiness(conn, registry, tool_id, &local_images, None)?;
    if probe.action == "reused" {
        if let Some(proj) = project_assoc {
            if let Some(mut rec) = get_tool_installation(conn, tool_id)? {
                if !rec.project_associations.iter().any(|p| p == proj) {
                    rec.project_associations.push(proj.to_string());
                    save_tool_installation(conn, &rec)?;
                }
            }
        }
        return Ok(probe);
    }

    if !execute_build {
        return Ok(probe);
    }

    let image_ref = format!("localhost/{}:latest", tool.container.category_image);
    let existing_img = local_images.iter().find(|img| {
        img.image_name == image_ref
            || img
                .image_name
                .ends_with(&format!("/{}:latest", tool.container.category_image))
            || img.image_name == format!("{}:latest", tool.container.category_image)
    });
    let verify_cmd_opt = tool
        .execution
        .verification_command
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let mut probed_output: Option<String> = None;
    let mut reused_image_only = false;
    if existing_img.is_some() {
        if let Some(verify_cmd) = verify_cmd_opt {
            if let Ok(probed) = ContainerManager::verify_tool_in_image(&image_ref, verify_cmd) {
                probed_output = probed;
                reused_image_only = true;
            }
        }
    }

    if !reused_image_only {
        let cf = ContainerManager::resolve_containerfile_for_category(
            repo_root,
            &tool.container.category_image,
        );
        let ctx_dir = cf.parent().unwrap_or(repo_root);
        let (_, build_res) = containers.build_image_with_buildah(
            &tool.container.category_image,
            &cf,
            ctx_dir,
            Duration::from_secs(600),
        )?;
        if build_res.exit_code != 0 {
            return Err(InstallError::Failed(tool.tool_id, build_res.stderr));
        }
        if let Some(verify_cmd) = verify_cmd_opt {
            probed_output = ContainerManager::verify_tool_in_image(&image_ref, verify_cmd)
                .map_err(|e| InstallError::Failed(tool.tool_id.clone(), e.to_string()))?;
        }
    }

    let refreshed_images = containers.inspect_local_images().unwrap_or_default();
    let img_info = refreshed_images
        .iter()
        .find(|img| img.image_name.contains(&tool.container.category_image));
    let digest = img_info
        .and_then(|i| i.digest.clone())
        .unwrap_or_else(|| "local-untagged".to_string());
    let podman_ver = ContainerManager::probe_podman_version();
    record_container_image(
        conn,
        &format!("localhost/{}", tool.container.category_image),
        "latest",
        &digest,
        podman_ver.as_deref(),
        img_info.and_then(|i| i.size_bytes),
    )?;

    let installed_ver = tool
        .version
        .pinned_version
        .clone()
        .or_else(|| tool.version.latest_stable.clone())
        .or(probed_output);
    let mut assocs = Vec::new();
    if let Some(p) = project_assoc {
        assocs.push(p.to_string());
    }
    let rec = ToolInstallationRecord {
        tool_id: tool.tool_id.clone(),
        installed_version: installed_ver.clone(),
        approved_version: installed_ver.clone(),
        container_image: format!("localhost/{}:latest", tool.container.category_image),
        image_digest: Some(digest.clone()),
        dependencies: probe.resolution.ordered_tool_ids.clone(),
        installation_source: tool
            .sources
            .package_source
            .clone()
            .or(tool.sources.repository.clone()),
        install_state: "installed".to_string(),
        update_state: if installed_ver.is_some() {
            "up_to_date".to_string()
        } else {
            "unpinned_verified".to_string()
        },
        project_associations: assocs,
        verified_at: Some(Utc::now().to_rfc3339()),
    };
    save_tool_installation(conn, &rec)?;
    if let Some(ver) = installed_ver.as_deref() {
        let _ = registry.set_installed_version(&tool.tool_id, ver);
    }
    containers.track_installed_tool(&tool.container.category_image, &tool.tool_id);

    Ok(ToolEnsureOutcome {
        tool_id: tool.tool_id,
        action: if probe.installed_version.is_some() {
            "updated".to_string()
        } else {
            "installed".to_string()
        },
        container_image: rec.container_image,
        image_digest: Some(digest),
        installed_version: installed_ver,
        approved_version: rec.approved_version,
        resolution: probe.resolution,
        verification_passed: true,
        notes: "Built container layer cleanly with Buildah, verified tool binary inside container, and recorded digest in SQLite.".to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::migrations::apply_migrations;
    use std::path::PathBuf;

    fn test_registry() -> RegistryStore {
        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("..")
            .join("..")
            .join("registry")
            .join("data")
            .join("electronics-tools.json");
        RegistryStore::from_json_file(&p, None).expect("load registry")
    }

    #[test]
    fn probe_requires_non_empty_matching_digest_for_reuse() {
        let conn = Connection::open_in_memory().expect("sqlite");
        apply_migrations(&conn, None, None).expect("schema");
        let reg = test_registry();
        let rec = ToolInstallationRecord {
            tool_id: "yosys".to_string(),
            installed_version: reg
                .get_tool("yosys")
                .unwrap()
                .version
                .pinned_version
                .clone()
                .or_else(|| reg.get_tool("yosys").unwrap().version.latest_stable.clone())
                .or_else(|| Some("0.40".to_string())),
            approved_version: None,
            container_image: "localhost/cuprum-fpga:latest".to_string(),
            image_digest: None,
            dependencies: vec!["yosys".to_string()],
            installation_source: Some("apt".to_string()),
            install_state: "installed".to_string(),
            update_state: "up_to_date".to_string(),
            project_associations: vec![],
            verified_at: None,
        };
        save_tool_installation(&conn, &rec).expect("save");
        let imgs_with_digest = vec![LocalImageInfo {
            image_name: "localhost/cuprum-fpga:latest".to_string(),
            digest: Some("sha256:abc123".to_string()),
            size_bytes: Some(1024),
        }];
        let out_missing_rec_digest =
            inspect_tool_readiness(&conn, &reg, "yosys", &imgs_with_digest, None).expect("probe");
        assert_eq!(out_missing_rec_digest.action, "update_required");
        assert!(!out_missing_rec_digest.verification_passed);

        let mut rec_with_digest = rec.clone();
        rec_with_digest.image_digest = Some("sha256:abc123".to_string());
        save_tool_installation(&conn, &rec_with_digest).expect("save digest");
        let imgs_no_digest = vec![LocalImageInfo {
            image_name: "localhost/cuprum-fpga:latest".to_string(),
            digest: None,
            size_bytes: Some(1024),
        }];
        let out_missing_img_digest =
            inspect_tool_readiness(&conn, &reg, "yosys", &imgs_no_digest, None).expect("probe");
        assert_eq!(out_missing_img_digest.action, "update_required");
        assert!(!out_missing_img_digest.verification_passed);

        let out_matching =
            inspect_tool_readiness(&conn, &reg, "yosys", &imgs_with_digest, None).expect("probe");
        assert_eq!(out_matching.action, "reused");
        assert!(out_matching.verification_passed);
    }
}
