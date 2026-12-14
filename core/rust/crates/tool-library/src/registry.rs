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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
    #[serde(default)]
    pub installed_edition: Option<String>,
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
           installed_edition TEXT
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
         );",
    )?;
    let has_edition: bool = conn
        .prepare("PRAGMA table_info(tool_installations)")?
        .query_map([], |r| r.get::<_, String>(1))?
        .filter_map(Result::ok)
        .any(|col| col == "installed_edition");
    if !has_edition {
        conn.execute_batch("ALTER TABLE tool_installations ADD COLUMN installed_edition TEXT;")?;
    }
    Ok(())
}

pub fn get_installed_tool(
    conn: &Connection,
    tool_id: &str,
) -> Result<Option<InstalledToolRow>, LibraryRegistryError> {
    conn.query_row(
        "SELECT tool_id, installed_version, approved_version, container_image, image_digest,
                dependencies_json, installation_source, install_state, update_state,
                project_associations_json, verified_at, installed_edition
         FROM tool_installations
         WHERE tool_id = ?1",
        params![tool_id],
        |r| {
            let deps_raw: String = r.get(5)?;
            let proj_raw: String = r.get(9)?;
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
            })
        },
    )
    .optional()
    .map_err(LibraryRegistryError::from)
}

pub fn list_installed_tools(
    conn: &Connection,
) -> Result<Vec<InstalledToolRow>, LibraryRegistryError> {
    let mut stmt = conn.prepare(
        "SELECT tool_id, installed_version, approved_version, container_image, image_digest,
                dependencies_json, installation_source, install_state, update_state,
                project_associations_json, verified_at, installed_edition
         FROM tool_installations
         WHERE install_state = 'installed'
         ORDER BY tool_id ASC",
    )?;
    let rows = stmt.query_map([], |r| {
        let deps_raw: String = r.get(5)?;
        let proj_raw: String = r.get(9)?;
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
        })
    })?;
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
        "INSERT OR REPLACE INTO tool_installations (
           tool_id, installed_version, approved_version, container_image, image_digest,
           dependencies_json, installation_source, install_state, update_state,
           project_associations_json, verified_at, installed_edition
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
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
