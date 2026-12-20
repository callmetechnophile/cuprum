//! Demand-driven tool installer and version/digest reuse verification.

use container_manager::{ContainerError, ContainerManager, LocalImageInfo};
use environment_engine::{
    discover_architecture_report, discover_host_diagnostics, ArchitecturePreflightGate,
    CanonicalArch,
};
use jiff::Timestamp;
use registry_engine::RegistryStore;
use resolver_engine::{resolve_dependencies, resolve_dependencies_for_arch, ResolutionPlan};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use thiserror::Error;
use tool_library::{
    install_tool_with_options, HostTargetSpec, InstallAction, LiveContainerProvisioner, ToolCatalog,
};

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

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_architecture: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_architecture: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed_edition: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_architecture: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_architecture: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package_architecture: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_target_triple: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_distro_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_distro_family: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_libc: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_support_tier: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container_base_distro: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manifest_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified_version_output: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verification_status_json: Option<String>,
    #[serde(default)]
    pub reconcile_needed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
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
               project_associations_json, verified_at, target_architecture, image_architecture,
               installed_edition, host_architecture, execution_architecture, package_architecture,
               build_target_triple, host_distro_id, host_distro_family, host_libc,
               host_support_tier, container_base_distro, image_id, manifest_digest,
               verified_version_output, verification_status_json, reconcile_needed, updated_at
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
                target_architecture: r.get(11).ok().flatten(),
                image_architecture: r.get(12).ok().flatten(),
                installed_edition: r.get(13).ok().flatten(),
                host_architecture: r.get(14).ok().flatten(),
                execution_architecture: r.get(15).ok().flatten(),
                package_architecture: r.get(16).ok().flatten(),
                build_target_triple: r.get(17).ok().flatten(),
                host_distro_id: r.get(18).ok().flatten(),
                host_distro_family: r.get(19).ok().flatten(),
                host_libc: r.get(20).ok().flatten(),
                host_support_tier: r.get(21).ok().flatten(),
                container_base_distro: r.get(22).ok().flatten(),
                image_id: r.get(23).ok().flatten(),
                manifest_digest: r.get(24).ok().flatten(),
                verified_version_output: r.get(25).ok().flatten(),
                verification_status_json: r.get(26).ok().flatten(),
                reconcile_needed: r.get::<_, i64>(27).unwrap_or(0) != 0,
                updated_at: r.get(28).ok().flatten(),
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
    let updated_at = rec
        .updated_at
        .clone()
        .unwrap_or_else(|| Timestamp::now().to_string());
    conn.execute(
        "
        INSERT INTO tool_installations (
            tool_id, installed_version, approved_version, container_image, image_digest,
            dependencies_json, installation_source, install_state, update_state,
            project_associations_json, verified_at, target_architecture, image_architecture,
            installed_edition, host_architecture, execution_architecture, package_architecture,
            build_target_triple, host_distro_id, host_distro_family, host_libc,
            host_support_tier, container_base_distro, image_id, manifest_digest,
            verified_version_output, verification_status_json, reconcile_needed, updated_at
        ) VALUES (
            ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13,
            ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25,
            ?26, ?27, ?28, ?29
        )
        ON CONFLICT(tool_id) DO UPDATE SET
            installed_version = excluded.installed_version,
            approved_version = excluded.approved_version,
            container_image = excluded.container_image,
            image_digest = excluded.image_digest,
            dependencies_json = excluded.dependencies_json,
            installation_source = excluded.installation_source,
            install_state = excluded.install_state,
            update_state = excluded.update_state,
            project_associations_json = excluded.project_associations_json,
            verified_at = excluded.verified_at,
            target_architecture = COALESCE(excluded.target_architecture, tool_installations.target_architecture),
            image_architecture = COALESCE(excluded.image_architecture, tool_installations.image_architecture),
            installed_edition = COALESCE(excluded.installed_edition, tool_installations.installed_edition),
            host_architecture = COALESCE(excluded.host_architecture, tool_installations.host_architecture),
            execution_architecture = COALESCE(excluded.execution_architecture, tool_installations.execution_architecture),
            package_architecture = COALESCE(excluded.package_architecture, tool_installations.package_architecture),
            build_target_triple = COALESCE(excluded.build_target_triple, tool_installations.build_target_triple),
            host_distro_id = COALESCE(excluded.host_distro_id, tool_installations.host_distro_id),
            host_distro_family = COALESCE(excluded.host_distro_family, tool_installations.host_distro_family),
            host_libc = COALESCE(excluded.host_libc, tool_installations.host_libc),
            host_support_tier = COALESCE(excluded.host_support_tier, tool_installations.host_support_tier),
            container_base_distro = COALESCE(excluded.container_base_distro, tool_installations.container_base_distro),
            image_id = COALESCE(excluded.image_id, tool_installations.image_id),
            manifest_digest = COALESCE(excluded.manifest_digest, tool_installations.manifest_digest),
            verified_version_output = COALESCE(excluded.verified_version_output, tool_installations.verified_version_output),
            verification_status_json = COALESCE(excluded.verification_status_json, tool_installations.verification_status_json),
            reconcile_needed = excluded.reconcile_needed,
            updated_at = excluded.updated_at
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
            rec.target_architecture,
            rec.image_architecture,
            rec.installed_edition,
            rec.host_architecture,
            rec.execution_architecture,
            rec.package_architecture,
            rec.build_target_triple,
            rec.host_distro_id,
            rec.host_distro_family,
            rec.host_libc,
            rec.host_support_tier,
            rec.container_base_distro,
            rec.image_id,
            rec.manifest_digest,
            rec.verified_version_output,
            rec.verification_status_json,
            i64::from(rec.reconcile_needed),
            updated_at,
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
    let now = Timestamp::now().to_string();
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

/// Evaluates whether a tool and its container image can be safely reused without network pull.
pub fn inspect_tool_readiness(
    conn: &Connection,
    registry: &RegistryStore,
    tool_id: &str,
    local_images: &[LocalImageInfo],
    requested_version: Option<&str>,
) -> Result<ToolEnsureOutcome, InstallError> {
    let default_arch = CanonicalArch::parse(std::env::consts::ARCH);
    inspect_tool_readiness_for_arch(
        conn,
        registry,
        tool_id,
        local_images,
        requested_version,
        &default_arch,
    )
}

/// Architecture-enforced readiness probe for reuse/install decisions.
pub fn inspect_tool_readiness_for_arch(
    conn: &Connection,
    registry: &RegistryStore,
    tool_id: &str,
    local_images: &[LocalImageInfo],
    requested_version: Option<&str>,
    target_arch: &CanonicalArch,
) -> Result<ToolEnsureOutcome, InstallError> {
    let tool = registry
        .get_tool(tool_id)
        .map_err(|e| InstallError::Failed(tool_id.to_string(), e.to_string()))?;
    if tool.proprietary_restrictions.is_proprietary
        && !tool.proprietary_restrictions.redistribution_allowed
    {
        return Err(InstallError::Failed(
            tool_id.to_string(),
            "Proprietary software cannot be redistributed or planned for automated Cuprum containers.".to_string(),
        ));
    }
    let pinned_or_requested = requested_version
        .map(ToString::to_string)
        .or_else(|| tool.version.pinned_version.clone());
    let approved = pinned_or_requested
        .clone()
        .or_else(|| tool.version.latest_stable.clone());
    if !target_arch.is_supported() {
        let resolution = resolve_dependencies(
            registry,
            std::slice::from_ref(&tool.tool_id),
            &HashMap::new(),
        )
        .map_err(|e| InstallError::Failed(tool_id.to_string(), e.to_string()))?;
        let existing = tool_library::get_installed_tool(conn, tool_id)
            .ok()
            .flatten();
        let image_ref = existing
            .as_ref()
            .map(|e| e.container_image.clone())
            .unwrap_or_else(|| {
                format!(
                    "localhost/cuprum-tool-{}:latest",
                    tool.tool_id.replace('_', "-")
                )
            });
        return Ok(ToolEnsureOutcome {
            tool_id: tool.tool_id.clone(),
            action: "unavailable".to_string(),
            container_image: image_ref,
            image_digest: None,
            installed_version: existing.and_then(|e| e.installed_version),
            approved_version: approved,
            resolution,
            verification_passed: false,
            notes: format!(
                "Stage 0 architecture preflight unavailable: Linux target architecture `{}` is undetected or unsupported.",
                target_arch.canonical_id()
            ),
        });
    }
    ArchitecturePreflightGate::check_tool_support(
        &tool.tool_id,
        target_arch,
        &tool.hardware_requirements.architecture,
    )
    .map_err(|e| InstallError::Failed(tool_id.to_string(), e.to_string()))?;
    let resolution = resolve_dependencies_for_arch(
        registry,
        std::slice::from_ref(&tool.tool_id),
        Some(target_arch),
        &HashMap::new(),
    )
    .map_err(|e| InstallError::Failed(tool_id.to_string(), e.to_string()))?;

    let existing = tool_library::get_installed_tool(conn, tool_id)
        .ok()
        .flatten();
    let image_ref = existing
        .as_ref()
        .map(|e| e.container_image.clone())
        .unwrap_or_else(|| {
            format!(
                "localhost/cuprum-tool-{}:latest",
                tool.tool_id.replace('_', "-")
            )
        });
    let cat_ref = format!("localhost/{}:latest", tool.container.category_image);
    let matched_img = local_images
        .iter()
        .find(|img| img.image_name == image_ref || img.image_name == cat_ref);

    if let (Some(rec), Some(img)) = (&existing, matched_img) {
        let ver_matches = match (&rec.installed_version, &pinned_or_requested) {
            (Some(inst), Some(app)) => inst == app,
            (Some(_), None) => rec.update_state != "version_unverified",
            _ => false,
        };
        let rec_dig = rec.image_id.as_deref().or(rec.image_digest.as_deref());
        let img_dig = img
            .manifest_digest
            .as_deref()
            .or(img.image_id.as_deref())
            .or(img.digest.as_deref());
        let is_synthetic = |d: &str| matches!(d.trim(), "" | "local-built" | "local-untagged");
        let digest_matches = match (rec_dig, img_dig) {
            (Some(d1), Some(d2)) => !is_synthetic(d1) && !is_synthetic(d2) && d1 == d2,
            _ => false,
        };
        let rec_arch_ok = rec.target_architecture.as_deref().is_none_or(|a| {
            a.eq_ignore_ascii_case("noarch")
                || a.eq_ignore_ascii_case("all")
                || CanonicalArch::parse(a) == *target_arch
        }) && rec
            .image_architecture
            .as_deref()
            .is_none_or(|a| CanonicalArch::parse(a) == *target_arch);
        let img_platform_ok = ArchitecturePreflightGate::check_image_platform(
            &img.image_name,
            img.os.as_deref(),
            img.architecture.as_deref(),
            target_arch,
        )
        .is_ok();
        if ver_matches
            && digest_matches
            && !rec.reconcile_needed
            && rec.install_state == "installed"
            && rec.verified_at.is_some()
            && rec_arch_ok
            && img_platform_ok
        {
            return Ok(ToolEnsureOutcome {
                tool_id: tool.tool_id.clone(),
                action: "reused".to_string(),
                container_image: img.image_name.clone(),
                image_digest: img_dig.map(ToString::to_string),
                installed_version: rec.installed_version.clone(),
                approved_version: approved,
                resolution,
                verification_passed: true,
                notes: format!(
                    "Compatible local `{}` container image and tool version verified; skipped redundant download/build.",
                    target_arch.canonical_id()
                ),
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
        image_digest: matched_img.and_then(|i| {
            i.manifest_digest
                .clone()
                .or_else(|| i.image_id.clone())
                .or_else(|| i.digest.clone())
        }),
        installed_version: existing.and_then(|e| e.installed_version),
        approved_version: approved,
        resolution,
        verification_passed: false,
        notes: "Image build or version verification required before execution.".to_string(),
    })
}

/// Canonical demand-driven installation: delegates strictly to `tool_library::installation_resolver`.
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
    let arch_rep = discover_architecture_report(false);
    let default_arch = CanonicalArch::parse(&arch_rep.canonical_target);
    ensure_tool_installed_for_arch(
        conn,
        registry,
        containers,
        tool_id,
        repo_root,
        project_assoc,
        execute_build,
        &default_arch,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn ensure_tool_installed_for_arch(
    conn: &Connection,
    registry: &RegistryStore,
    containers: &mut ContainerManager,
    tool_id: &str,
    repo_root: &Path,
    project_assoc: Option<&str>,
    execute_build: bool,
    target_arch: &CanonicalArch,
) -> Result<ToolEnsureOutcome, InstallError> {
    let local_images = containers.inspect_local_images().unwrap_or_default();
    let probe =
        inspect_tool_readiness_for_arch(conn, registry, tool_id, &local_images, None, target_arch)?;
    if !execute_build {
        return Ok(probe);
    }
    if !target_arch.is_supported() {
        return Err(InstallError::Failed(
            tool_id.to_string(),
            format!(
                "Stage 0 architecture preflight failed: cannot install `{tool_id}` without a supported Linux target architecture (`{}`).",
                target_arch.canonical_id()
            ),
        ));
    }

    let catalog = ToolCatalog::load_from_repo_root(repo_root)
        .map_err(|e| InstallError::Failed(tool_id.to_string(), e.to_string()))?;
    let diag = discover_host_diagnostics(Some(repo_root));
    let mut host =
        HostTargetSpec::from_platform_reports(&diag.architecture_report, &diag.linux_platform);
    if target_arch.is_supported() && host.canonical_arch() != *target_arch {
        host.architecture = target_arch.canonical_id().to_string();
        host.execution_architecture = target_arch.canonical_id().to_string();
    }
    let mut provisioner = LiveContainerProvisioner {
        containers,
        repo_root,
    };
    let summary = install_tool_with_options(
        conn,
        &catalog,
        Some(registry),
        &mut provisioner,
        &host,
        tool_id,
        None,
        true,
        project_assoc,
        None,
        false,
    )
    .map_err(|e| InstallError::Failed(tool_id.to_string(), e.to_string()))?;

    let action = match summary.action {
        InstallAction::ReusedExisting => "reused",
        InstallAction::Updated => "updated",
        InstallAction::Installed => "installed",
        InstallAction::InstallRequired => "install_required",
        InstallAction::UpdateAvailable => "update_required",
    }
    .to_string();

    Ok(ToolEnsureOutcome {
        tool_id: summary.tool_id,
        action,
        container_image: summary.container_image,
        image_digest: summary.container_digest,
        installed_version: summary.installed_version.clone(),
        approved_version: summary.installed_version.or(probe.approved_version),
        resolution: probe.resolution,
        verification_passed: summary.verification_passed,
        notes: summary.message,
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
            verified_at: Some(Timestamp::now().to_string()),
            ..Default::default()
        };
        save_tool_installation(&conn, &rec).expect("save");
        let imgs_with_digest = vec![LocalImageInfo {
            image_name: "localhost/cuprum-fpga:latest".to_string(),
            digest: Some("sha256:abc123".to_string()),
            size_bytes: Some(1024),
            architecture: Some("amd64".to_string()),
            os: Some("linux".to_string()),
            ..Default::default()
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
            architecture: Some("amd64".to_string()),
            os: Some("linux".to_string()),
            ..Default::default()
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

    #[test]
    fn p1_5_installer_blocks_proprietary_and_uses_measured_version_without_catalog_fallback() {
        let conn = Connection::open_in_memory().expect("sqlite");
        apply_migrations(&conn, None, None).expect("schema");
        let reg = test_registry();

        let prop_err = inspect_tool_readiness(&conn, &reg, "saleae_logic", &[], None)
            .expect_err("proprietary saleae_logic must fail planning");
        assert!(prop_err.to_string().contains("Proprietary software"));

        // Install record has measured installed_version that differs from catalog latest_stable:
        // when neither requested_version nor pinned_version is set, reuse checks measured version cleanly.
        let rec = ToolInstallationRecord {
            tool_id: "ngspice".to_string(),
            installed_version: Some("42.0-measured".to_string()),
            approved_version: Some("42.0-measured".to_string()),
            container_image: "localhost/cuprum-icdesign:latest".to_string(),
            image_digest: Some("sha256:feedbeef".to_string()),
            dependencies: vec![],
            installation_source: Some("apt".to_string()),
            install_state: "installed".to_string(),
            update_state: "up_to_date".to_string(),
            project_associations: vec![],
            verified_at: Some(Timestamp::now().to_string()),
            ..Default::default()
        };
        save_tool_installation(&conn, &rec).expect("save");
        let host_canonical = environment_engine::CanonicalArch::parse(std::env::consts::ARCH)
            .canonical_id()
            .to_string();
        let imgs = vec![LocalImageInfo {
            image_name: "localhost/cuprum-icdesign:latest".to_string(),
            digest: Some("sha256:feedbeef".to_string()),
            size_bytes: None,
            architecture: Some(host_canonical),
            os: Some("linux".to_string()),
            ..Default::default()
        }];
        let reuse = inspect_tool_readiness(&conn, &reg, "ngspice", &imgs, None).expect("reuse");
        assert_eq!(reuse.action, "reused");

        let explicit_mismatch =
            inspect_tool_readiness(&conn, &reg, "ngspice", &imgs, Some("99.9")).expect("mismatch");
        assert_eq!(explicit_mismatch.action, "update_required");
    }

    #[test]
    fn v11_tool_installation_record_round_trips_all_columns() {
        let conn = Connection::open_in_memory().expect("sqlite");
        apply_migrations(&conn, None, None).expect("schema");
        let rec = ToolInstallationRecord {
            tool_id: "ovito".to_string(),
            installed_version: Some("3.11.0".to_string()),
            approved_version: Some("3.11.0".to_string()),
            container_image: "localhost/cuprum-tool-ovito:latest".to_string(),
            image_digest: Some("sha256:112233".to_string()),
            dependencies: vec!["ovito".to_string()],
            installation_source: Some("archive".to_string()),
            install_state: "installed".to_string(),
            update_state: "up_to_date".to_string(),
            project_associations: vec!["proj-1".to_string()],
            verified_at: Some(Timestamp::now().to_string()),
            target_architecture: Some("amd64".to_string()),
            image_architecture: Some("amd64".to_string()),
            installed_edition: Some("basic".to_string()),
            host_architecture: Some("amd64".to_string()),
            execution_architecture: Some("amd64".to_string()),
            package_architecture: Some("amd64".to_string()),
            build_target_triple: Some("x86_64-unknown-linux-gnu".to_string()),
            host_distro_id: Some("debian".to_string()),
            host_distro_family: Some("debianlike".to_string()),
            host_libc: Some("glibc".to_string()),
            host_support_tier: Some("tier1_tested".to_string()),
            container_base_distro: Some("debian:trixie-slim".to_string()),
            image_id: Some("sha256:imgid123".to_string()),
            manifest_digest: Some("sha256:man123".to_string()),
            verified_version_output: Some("ovito 3.11.0".to_string()),
            verification_status_json: Some("{\"install\":\"verified\"}".to_string()),
            reconcile_needed: false,
            updated_at: Some("2026-12-20T00:00:00Z".to_string()),
        };
        save_tool_installation(&conn, &rec).expect("save v11");
        let loaded = get_tool_installation(&conn, "ovito").unwrap().unwrap();
        assert_eq!(loaded.installed_edition.as_deref(), Some("basic"));
        assert_eq!(loaded.image_id.as_deref(), Some("sha256:imgid123"));
        assert_eq!(loaded.manifest_digest.as_deref(), Some("sha256:man123"));
        assert_eq!(
            loaded.verified_version_output.as_deref(),
            Some("ovito 3.11.0")
        );
        assert_eq!(loaded.host_distro_id.as_deref(), Some("debian"));
        assert!(!loaded.reconcile_needed);
    }
}
