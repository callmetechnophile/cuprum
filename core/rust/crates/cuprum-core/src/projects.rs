//! Authoritative Rust project lifecycle and SQLite project/tool association manager.

use crate::config::WorkspaceLayoutConfig;
use jiff::Timestamp;
use rusqlite::{params, Connection, OptionalExtension};
use security_manager::validate_relative_path;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error)]
pub enum ProjectError {
    #[error("I/O error in project manager: {0}")]
    Io(#[from] std::io::Error),
    #[error("SQLite error in project manager: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("invalid project name `{0}`: {1}")]
    InvalidName(String, String),
    #[error("project `{0}` not found")]
    NotFound(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectRecord {
    pub project_id: String,
    pub name: String,
    pub root_path: PathBuf,
    pub description: String,
    pub primary_tool_id: Option<String>,
    pub associated_tools: Vec<String>,
    pub created_at: String,
    pub updated_at: String,
}

fn validate_project_name(name: &str) -> Result<String, ProjectError> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err(ProjectError::InvalidName(
            name.to_string(),
            "use alphanumeric characters, `-`, `_`, or `.`".to_string(),
        ));
    }
    validate_relative_path(Path::new(trimmed))
        .map_err(|e| ProjectError::InvalidName(name.to_string(), e.to_string()))?;
    Ok(trimmed.to_string())
}

pub fn create_project(
    conn: &Connection,
    layout: &WorkspaceLayoutConfig,
    name: &str,
    description: &str,
    primary_tool_id: Option<&str>,
) -> Result<ProjectRecord, ProjectError> {
    let safe_name = validate_project_name(name)?;
    let proj_dir = layout.projects_root.join(&safe_name);
    std::fs::create_dir_all(&proj_dir)?;
    std::fs::create_dir_all(proj_dir.join("inputs"))?;
    std::fs::create_dir_all(proj_dir.join("outputs"))?;

    let project_id = Uuid::new_v4().to_string();
    let now = Timestamp::now().to_string();
    conn.execute(
        "
        INSERT INTO projects (project_id, name, root_path, description, primary_tool_id, created_at, updated_at)
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
        ",
        params![
            project_id,
            safe_name,
            proj_dir.display().to_string(),
            description,
            primary_tool_id,
            now,
            now
        ],
    )?;
    if let Some(tool) = primary_tool_id {
        conn.execute(
            "INSERT OR IGNORE INTO project_tools (project_id, tool_id, associated_at) VALUES (?1, ?2, ?3)",
            params![project_id, tool, now],
        )?;
    }

    get_project(conn, &project_id)?.ok_or_else(|| ProjectError::NotFound(project_id))
}

pub fn associate_project_tool(
    conn: &Connection,
    name_or_id: &str,
    tool_id: &str,
) -> Result<ProjectRecord, ProjectError> {
    let proj = get_project(conn, name_or_id)?
        .ok_or_else(|| ProjectError::NotFound(name_or_id.to_string()))?;
    let now = Timestamp::now().to_string();
    conn.execute(
        "INSERT OR IGNORE INTO project_tools (project_id, tool_id, associated_at) VALUES (?1, ?2, ?3)",
        params![proj.project_id, tool_id, now],
    )?;
    conn.execute(
        "UPDATE projects SET updated_at = ?2 WHERE project_id = ?1",
        params![proj.project_id, now],
    )?;
    get_project(conn, &proj.project_id)?.ok_or_else(|| ProjectError::NotFound(proj.project_id))
}

fn load_associated_tools(conn: &Connection, project_id: &str) -> Result<Vec<String>, ProjectError> {
    let mut stmt = conn
        .prepare("SELECT tool_id FROM project_tools WHERE project_id = ?1 ORDER BY tool_id ASC")?;
    let rows = stmt.query_map(params![project_id], |r| r.get::<_, String>(0))?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

pub fn get_project(
    conn: &Connection,
    name_or_id: &str,
) -> Result<Option<ProjectRecord>, ProjectError> {
    let rec = conn
        .query_row(
            "SELECT project_id, name, root_path, description, primary_tool_id, created_at, updated_at FROM projects WHERE project_id = ?1 OR name = ?1",
            params![name_or_id],
            |r| {
                Ok(ProjectRecord {
                    project_id: r.get(0)?,
                    name: r.get(1)?,
                    root_path: PathBuf::from(r.get::<_, String>(2)?),
                    description: r.get(3)?,
                    primary_tool_id: r.get(4)?,
                    associated_tools: Vec::new(),
                    created_at: r.get(5)?,
                    updated_at: r.get(6)?,
                })
            },
        )
        .optional()?;
    match rec {
        Some(mut p) => {
            p.associated_tools = load_associated_tools(conn, &p.project_id)?;
            Ok(Some(p))
        }
        None => Ok(None),
    }
}

pub fn list_projects(conn: &Connection) -> Result<Vec<ProjectRecord>, ProjectError> {
    let mut stmt = conn.prepare(
        "SELECT project_id, name, root_path, description, primary_tool_id, created_at, updated_at FROM projects ORDER BY updated_at DESC",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(ProjectRecord {
            project_id: r.get(0)?,
            name: r.get(1)?,
            root_path: PathBuf::from(r.get::<_, String>(2)?),
            description: r.get(3)?,
            primary_tool_id: r.get(4)?,
            associated_tools: Vec::new(),
            created_at: r.get(5)?,
            updated_at: r.get(6)?,
        })
    })?;
    let mut out = Vec::new();
    for row in rows {
        let mut p = row?;
        p.associated_tools = load_associated_tools(conn, &p.project_id)?;
        out.push(p);
    }
    Ok(out)
}
