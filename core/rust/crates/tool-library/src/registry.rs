use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use version_discovery_engine::{ensure_discovery_schema, DiscoveryStoreError};

#[derive(Debug, Error)]
pub enum LibraryRegistryError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Discovery(#[from] DiscoveryStoreError),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledToolRow {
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
    pub installed_edition: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_architecture: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_architecture: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_architecture: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package_architecture: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_architecture: Option<String>,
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolUpdateHistoryRow {
    pub id: String,
    pub tool_id: String,
    pub previous_version: Option<String>,
    pub target_version: Option<String>,
    pub previous_digest: Option<String>,
    pub new_digest: Option<String>,
    pub status: String,
    pub confirmation_required: bool,
    pub confirmed_at: Option<String>,
    pub completed_at: Option<String>,
    pub notes: Option<String>,
}

pub fn ensure_library_schema(conn: &Connection) -> Result<(), LibraryRegistryError> {
    ensure_discovery_schema(conn)?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS tool_installations (
           tool_id TEXT PRIMARY KEY,
           installed_version TEXT,
           approved_version TEXT,
           container_image TEXT NOT NULL,
           image_digest TEXT,
           dependencies_json TEXT NOT NULL DEFAULT '[]',
           installation_source TEXT,
           install_state TEXT NOT NULL,
           update_state TEXT NOT NULL DEFAULT 'unknown',
           project_associations_json TEXT NOT NULL DEFAULT '[]',
           verified_at TEXT,
           installed_edition TEXT,
           host_architecture TEXT,
           execution_architecture TEXT,
           target_architecture TEXT,
           package_architecture TEXT,
           image_architecture TEXT,
           build_target_triple TEXT,
           host_distro_id TEXT,
           host_distro_family TEXT,
           host_libc TEXT,
           host_support_tier TEXT,
           container_base_distro TEXT,
           image_id TEXT,
           manifest_digest TEXT,
           verified_version_output TEXT,
           verification_status_json TEXT,
           reconcile_needed INTEGER NOT NULL DEFAULT 0,
           updated_at TEXT
         );
         CREATE TABLE IF NOT EXISTS tool_update_history (
           id TEXT PRIMARY KEY,
           tool_id TEXT NOT NULL,
           previous_version TEXT,
           target_version TEXT,
           previous_digest TEXT,
           new_digest TEXT,
           status TEXT NOT NULL,
           confirmation_required INTEGER NOT NULL DEFAULT 1,
           confirmed_at TEXT,
           completed_at TEXT,
           notes TEXT
         );
         CREATE TABLE IF NOT EXISTS installed_tools (
           tool_id TEXT PRIMARY KEY,
           installed_version TEXT NOT NULL,
           updated_at TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS container_images (
           image_name TEXT NOT NULL,
           tag TEXT NOT NULL,
           digest TEXT NOT NULL,
           podman_version TEXT,
           size_bytes INTEGER,
           built_at TEXT NOT NULL,
           image_id TEXT,
           manifest_digest TEXT,
           architecture TEXT,
           os TEXT,
           PRIMARY KEY (image_name, tag)
         );",
    )?;
    let existing_cols: std::collections::HashSet<String> = conn
        .prepare("PRAGMA table_info(tool_installations)")?
        .query_map([], |r| r.get::<_, String>(1))?
        .filter_map(Result::ok)
        .collect();
    for (col, decl) in [
        ("installed_edition", "TEXT"),
        ("host_architecture", "TEXT"),
        ("execution_architecture", "TEXT"),
        ("target_architecture", "TEXT"),
        ("package_architecture", "TEXT"),
        ("image_architecture", "TEXT"),
        ("build_target_triple", "TEXT"),
        ("host_distro_id", "TEXT"),
        ("host_distro_family", "TEXT"),
        ("host_libc", "TEXT"),
        ("host_support_tier", "TEXT"),
        ("container_base_distro", "TEXT"),
        ("image_id", "TEXT"),
        ("manifest_digest", "TEXT"),
        ("verified_version_output", "TEXT"),
        ("verification_status_json", "TEXT"),
        ("reconcile_needed", "INTEGER NOT NULL DEFAULT 0"),
        ("updated_at", "TEXT"),
    ] {
        if !existing_cols.contains(col) {
            conn.execute_batch(&format!(
                "ALTER TABLE tool_installations ADD COLUMN {col} {decl};"
            ))?;
        }
    }
    let img_cols: std::collections::HashSet<String> = conn
        .prepare("PRAGMA table_info(container_images)")?
        .query_map([], |r| r.get::<_, String>(1))?
        .filter_map(Result::ok)
        .collect();
    for (col, decl) in [
        ("image_id", "TEXT"),
        ("manifest_digest", "TEXT"),
        ("architecture", "TEXT"),
        ("os", "TEXT"),
    ] {
        if !img_cols.contains(col) {
            conn.execute_batch(&format!(
                "ALTER TABLE container_images ADD COLUMN {col} {decl};"
            ))?;
        }
    }
    Ok(())
}

fn map_installed_row(r: &rusqlite::Row<'_>) -> Result<InstalledToolRow, rusqlite::Error> {
    let deps_raw: String = r.get(5)?;
    let proj_raw: String = r.get(9)?;
    let reconcile_int: i64 = r.get::<_, i64>(27).unwrap_or(0);
    Ok(InstalledToolRow {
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
        installed_edition: r.get(11)?,
        host_architecture: r.get(12)?,
        execution_architecture: r.get(13)?,
        target_architecture: r.get(14)?,
        package_architecture: r.get(15)?,
        image_architecture: r.get(16)?,
        build_target_triple: r.get(17)?,
        host_distro_id: r.get(18)?,
        host_distro_family: r.get(19)?,
        host_libc: r.get(20)?,
        host_support_tier: r.get(21)?,
        container_base_distro: r.get(22)?,
        image_id: r.get(23).ok().flatten(),
        manifest_digest: r.get(24).ok().flatten(),
        verified_version_output: r.get(25).ok().flatten(),
        verification_status_json: r.get(26).ok().flatten(),
        reconcile_needed: reconcile_int != 0,
        updated_at: r.get(28).ok().flatten(),
    })
}

const SELECT_TOOL_COLS: &str =
    "tool_id, installed_version, approved_version, container_image, image_digest,
                dependencies_json, installation_source, install_state, update_state,
                project_associations_json, verified_at, installed_edition,
                host_architecture, execution_architecture, target_architecture,
                package_architecture, image_architecture, build_target_triple,
                host_distro_id, host_distro_family, host_libc, host_support_tier,
                container_base_distro, image_id, manifest_digest,
                verified_version_output, verification_status_json, reconcile_needed, updated_at";

pub fn get_installed_tool(
    conn: &Connection,
    tool_id: &str,
) -> Result<Option<InstalledToolRow>, LibraryRegistryError> {
    conn.query_row(
        &format!("SELECT {SELECT_TOOL_COLS} FROM tool_installations WHERE tool_id = ?1"),
        params![tool_id],
        map_installed_row,
    )
    .optional()
    .map_err(LibraryRegistryError::from)
}

pub fn list_installed_tools(
    conn: &Connection,
) -> Result<Vec<InstalledToolRow>, LibraryRegistryError> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {SELECT_TOOL_COLS} FROM tool_installations
         WHERE install_state = 'installed' AND COALESCE(reconcile_needed, 0) = 0
         ORDER BY tool_id ASC"
    ))?;
    let rows = stmt.query_map([], map_installed_row)?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

pub fn list_all_installed_tool_records(
    conn: &Connection,
) -> Result<Vec<InstalledToolRow>, LibraryRegistryError> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {SELECT_TOOL_COLS} FROM tool_installations ORDER BY tool_id ASC"
    ))?;
    let rows = stmt.query_map([], map_installed_row)?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

pub fn upsert_installed_tool(
    conn: &Connection,
    row: &InstalledToolRow,
) -> Result<(), LibraryRegistryError> {
    conn.execute(
        "INSERT INTO tool_installations (
           tool_id, installed_version, approved_version, container_image, image_digest,
           dependencies_json, installation_source, install_state, update_state,
           project_associations_json, verified_at, installed_edition,
           host_architecture, execution_architecture, target_architecture,
           package_architecture, image_architecture, build_target_triple,
           host_distro_id, host_distro_family, host_libc, host_support_tier,
           container_base_distro, image_id, manifest_digest,
           verified_version_output, verification_status_json, reconcile_needed, updated_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28, ?29)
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
           installed_edition = excluded.installed_edition,
           host_architecture = excluded.host_architecture,
           execution_architecture = excluded.execution_architecture,
           target_architecture = excluded.target_architecture,
           package_architecture = excluded.package_architecture,
           image_architecture = excluded.image_architecture,
           build_target_triple = excluded.build_target_triple,
           host_distro_id = excluded.host_distro_id,
           host_distro_family = excluded.host_distro_family,
           host_libc = excluded.host_libc,
           host_support_tier = excluded.host_support_tier,
           container_base_distro = excluded.container_base_distro,
           image_id = excluded.image_id,
           manifest_digest = excluded.manifest_digest,
           verified_version_output = excluded.verified_version_output,
           verification_status_json = excluded.verification_status_json,
           reconcile_needed = excluded.reconcile_needed,
           updated_at = excluded.updated_at",
        params![
            row.tool_id,
            row.installed_version,
            row.approved_version,
            row.container_image,
            row.image_digest,
            serde_json::to_string(&row.dependencies)?,
            row.installation_source,
            row.install_state,
            row.update_state,
            serde_json::to_string(&row.project_associations)?,
            row.verified_at,
            row.installed_edition,
            row.host_architecture,
            row.execution_architecture,
            row.target_architecture,
            row.package_architecture,
            row.image_architecture,
            row.build_target_triple,
            row.host_distro_id,
            row.host_distro_family,
            row.host_libc,
            row.host_support_tier,
            row.container_base_distro,
            row.image_id,
            row.manifest_digest,
            row.verified_version_output,
            row.verification_status_json,
            if row.reconcile_needed { 1i64 } else { 0i64 },
            row.updated_at,
        ],
    )?;
    Ok(())
}

pub fn record_update_history(
    conn: &Connection,
    entry: &ToolUpdateHistoryRow,
) -> Result<(), LibraryRegistryError> {
    conn.execute(
        "INSERT OR REPLACE INTO tool_update_history (
           id, tool_id, previous_version, target_version, previous_digest, new_digest,
           status, confirmation_required, confirmed_at, completed_at, notes
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            entry.id,
            entry.tool_id,
            entry.previous_version,
            entry.target_version,
            entry.previous_digest,
            entry.new_digest,
            entry.status,
            if entry.confirmation_required { 1 } else { 0 },
            entry.confirmed_at,
            entry.completed_at,
            entry.notes,
        ],
    )?;
    Ok(())
}

pub fn list_update_history(
    conn: &Connection,
    limit: usize,
) -> Result<Vec<ToolUpdateHistoryRow>, LibraryRegistryError> {
    let mut stmt = conn.prepare(
        "SELECT id, tool_id, previous_version, target_version, previous_digest, new_digest,
                status, confirmation_required, confirmed_at, completed_at, notes
         FROM tool_update_history
         ORDER BY COALESCE(completed_at, confirmed_at) DESC
         LIMIT ?1",
    )?;
    let rows = stmt.query_map(params![limit as i64], |r| {
        let req: i64 = r.get(7)?;
        Ok(ToolUpdateHistoryRow {
            id: r.get(0)?,
            tool_id: r.get(1)?,
            previous_version: r.get(2)?,
            target_version: r.get(3)?,
            previous_digest: r.get(4)?,
            new_digest: r.get(5)?,
            status: r.get(6)?,
            confirmation_required: req != 0,
            confirmed_at: r.get(8)?,
            completed_at: r.get(9)?,
            notes: r.get(10)?,
        })
    })?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

pub fn delete_installed_tool(
    conn: &Connection,
    tool_id: &str,
    container_image_opt: Option<&str>,
) -> Result<bool, LibraryRegistryError> {
    let deleted = conn.execute(
        "DELETE FROM tool_installations WHERE tool_id = ?1",
        params![tool_id],
    )?;
    let _ = conn.execute(
        "DELETE FROM installed_tools WHERE tool_id = ?1",
        params![tool_id],
    );
    if let Some(img_ref) = container_image_opt {
        let (base, tag) = match img_ref.rsplit_once(':') {
            Some((b, t)) if !b.is_empty() && !t.contains('/') => (b, t),
            _ => (img_ref, "latest"),
        };
        let _ = conn.execute(
            "DELETE FROM container_images WHERE image_name = ?1 AND tag = ?2",
            params![base, tag],
        );
    }
    Ok(deleted > 0)
}

pub fn latest_rollback_candidate(
    conn: &Connection,
    tool_id: &str,
) -> Result<Option<ToolUpdateHistoryRow>, LibraryRegistryError> {
    let mut stmt = conn.prepare(
        "SELECT id, tool_id, previous_version, target_version, previous_digest, new_digest,
                status, confirmation_required, confirmed_at, completed_at, notes
         FROM tool_update_history
         WHERE tool_id = ?1
           AND status = 'completed'
           AND (previous_version IS NOT NULL OR previous_digest IS NOT NULL)
         ORDER BY COALESCE(completed_at, confirmed_at) DESC
         LIMIT 1",
    )?;
    let mut rows = stmt.query_map(params![tool_id], |r| {
        let req: i64 = r.get(7)?;
        Ok(ToolUpdateHistoryRow {
            id: r.get(0)?,
            tool_id: r.get(1)?,
            previous_version: r.get(2)?,
            target_version: r.get(3)?,
            previous_digest: r.get(4)?,
            new_digest: r.get(5)?,
            status: r.get(6)?,
            confirmation_required: req != 0,
            confirmed_at: r.get(8)?,
            completed_at: r.get(9)?,
            notes: r.get(10)?,
        })
    })?;
    Ok(rows.next().transpose()?)
}
