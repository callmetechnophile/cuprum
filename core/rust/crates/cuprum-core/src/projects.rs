//! Authoritative Rust project identity, isolation, membership, and lifecycle manager (`M0`).

use crate::config::WorkspaceLayoutConfig;
use jiff::Timestamp;
use rusqlite::{params, Connection, OptionalExtension};
use security_manager::{current_os_user_id, redact_secrets, validate_relative_path};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use thiserror::Error;
use uuid::Uuid;

const RESERVED_PROJECT_NAMES: &[&str] = &[
    "default", "global", "system", "root", "none", "null", "all", ".", "..",
];

#[derive(Debug, Error)]
pub enum ProjectError {
    #[error("I/O error in project manager: {0}")]
    Io(#[from] std::io::Error),
    #[error("SQLite error in project manager: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("invalid project name `{0}`: {1}")]
    InvalidName(String, String),
    #[error("project `{0}` already exists")]
    AlreadyExists(String),
    #[error("project `{0}` not found")]
    NotFound(String),
    #[error("unauthorized project operation for `{0}`: {1}")]
    Unauthorized(String, String),
    #[error("project `{0}` is in invalid lifecycle state `{1}` for this operation")]
    InvalidLifecycleState(String, String),
    #[error("deleting project `{0}` requires explicit confirmation (`--confirm`)")]
    DeletionRequiresConfirmation(String),
    #[error("cannot delete project `{0}` while active dependencies remain: {1}")]
    DeletionBlocked(String, String),
    #[error("plaintext secrets or private keys are forbidden inside project metadata")]
    SecretPayloadForbidden,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectLifecycleState {
    #[default]
    Active,
    DeletingPending,
    DeletedTombstone,
}

impl ProjectLifecycleState {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::DeletingPending => "deleting_pending",
            Self::DeletedTombstone => "deleted_tombstone",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw {
            "deleting_pending" => Self::DeletingPending,
            "deleted_tombstone" => Self::DeletedTombstone,
            _ => Self::Active,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectRole {
    Owner,
    Maintainer,
    Viewer,
}

impl ProjectRole {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Maintainer => "maintainer",
            Self::Viewer => "viewer",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "owner" => Some(Self::Owner),
            "maintainer" => Some(Self::Maintainer),
            "viewer" => Some(Self::Viewer),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectRecord {
    pub project_id: String,
    pub name: String,
    pub root_path: PathBuf,
    pub description: String,
    pub primary_tool_id: Option<String>,
    pub associated_tools: Vec<String>,
    pub owner_user_id: String,
    pub lifecycle_state: ProjectLifecycleState,
    pub isolation_namespace: String,
    pub deleted_at: Option<String>,
    pub caller_role: Option<ProjectRole>,
    pub active: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectDeletionOutcome {
    pub project_id: String,
    pub name: String,
    pub lifecycle_state: ProjectLifecycleState,
    pub deleted_at: String,
    pub local_dir_removed: bool,
    pub preserved_remote_resources: usize,
}

/// Validates a project slug: non-empty, 1..=64 ASCII `[A-Za-z0-9._-]`, starts alphanumeric,
/// not reserved, and free of path traversal.
pub fn validate_project_name(name: &str) -> Result<String, ProjectError> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed != name {
        return Err(ProjectError::InvalidName(
            name.to_string(),
            "project name cannot be empty or have leading/trailing whitespace".to_string(),
        ));
    }
    if trimmed.len() > 64 {
        return Err(ProjectError::InvalidName(
            name.to_string(),
            "project name must be <= 64 characters".to_string(),
        ));
    }
    if RESERVED_PROJECT_NAMES.contains(&trimmed.to_ascii_lowercase().as_str()) {
        return Err(ProjectError::InvalidName(
            name.to_string(),
            "reserved project identifier cannot be used".to_string(),
        ));
    }
    let first = trimmed.bytes().next().unwrap_or(b'-');
    if !first.is_ascii_alphanumeric() {
        return Err(ProjectError::InvalidName(
            name.to_string(),
            "project name must start with an ASCII letter or digit".to_string(),
        ));
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        || trimmed.contains("..")
    {
        return Err(ProjectError::InvalidName(
            name.to_string(),
            "use ASCII alphanumeric characters, `-`, `_`, or single `.`".to_string(),
        ));
    }
    validate_relative_path(Path::new(trimmed))
        .map_err(|e| ProjectError::InvalidName(name.to_string(), e.to_string()))?;
    Ok(trimmed.to_string())
}

fn ensure_no_secret_in_text(text: &str) -> Result<(), ProjectError> {
    if text.contains("BEGIN ") && text.contains("PRIVATE KEY") {
        return Err(ProjectError::SecretPayloadForbidden);
    }
    let redacted = redact_secrets(text);
    if redacted != text {
        return Err(ProjectError::SecretPayloadForbidden);
    }
    Ok(())
}

/// Atomically creates a project for an authenticated actor with isolated filesystem namespace
/// and idempotency support, rolling back directory creation if SQLite insertion fails.
pub fn create_project_for_actor(
    conn: &Connection,
    layout: &WorkspaceLayoutConfig,
    actor: &str,
    name: &str,
    description: &str,
    primary_tool_id: Option<&str>,
    idempotency_key: Option<&str>,
) -> Result<ProjectRecord, ProjectError> {
    let safe_actor = actor.trim();
    if safe_actor.is_empty() {
        return Err(ProjectError::Unauthorized(
            name.to_string(),
            "authenticated actor identity required".to_string(),
        ));
    }
    let safe_name = validate_project_name(name)?;
    ensure_no_secret_in_text(description)?;

    if let Some(key) = idempotency_key {
        let existing_id: Option<String> = conn
            .query_row(
                "SELECT project_id FROM projects WHERE owner_user_id = ?1 AND idempotency_key = ?2",
                params![safe_actor, key],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(pid) = existing_id {
            return get_project_for_actor(conn, safe_actor, &pid)?
                .ok_or_else(|| ProjectError::NotFound(pid));
        }
    }

    let collision: Option<(String, String)> = conn
        .query_row(
            "SELECT project_id, lifecycle_state FROM projects WHERE LOWER(name) = LOWER(?1)",
            params![&safe_name],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if let Some((_, st)) = collision {
        return Err(ProjectError::AlreadyExists(format!(
            "{safe_name} (state={st})"
        )));
    }

    let project_id = Uuid::new_v4().to_string();
    let isolation_namespace = format!("proj-{project_id}");
    let proj_dir = layout.projects_root.join(&safe_name);
    let now = Timestamp::now().to_string();

    std::fs::create_dir_all(&proj_dir)?;
    for sub in ["inputs", "outputs", "metadata", "logs"] {
        std::fs::create_dir_all(proj_dir.join(sub))?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&proj_dir, std::fs::Permissions::from_mode(0o700));
    }

    let tx_res = (|| -> Result<(), ProjectError> {
        let tx = conn.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO projects (
                project_id, name, root_path, description, primary_tool_id,
                owner_user_id, lifecycle_state, isolation_namespace, deleted_at, idempotency_key,
                created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'active', ?7, NULL, ?8, ?9, ?9)",
            params![
                project_id,
                safe_name,
                proj_dir.display().to_string(),
                description,
                primary_tool_id,
                safe_actor,
                isolation_namespace,
                idempotency_key,
                now,
            ],
        )?;
        tx.execute(
            "INSERT INTO project_memberships (project_id, principal_id, role, granted_at, revoked_at)
             VALUES (?1, ?2, 'owner', ?3, NULL)",
            params![project_id, safe_actor, now],
        )?;
        if let Some(tool) = primary_tool_id {
            tx.execute(
                "INSERT OR IGNORE INTO project_tools (project_id, tool_id, associated_at)
                 VALUES (?1, ?2, ?3)",
                params![project_id, tool, now],
            )?;
        }
        tx.commit()?;
        Ok(())
    })();

    if let Err(err) = tx_res {
        let _ = std::fs::remove_dir_all(&proj_dir);
        return Err(err);
    }

    get_project_for_actor(conn, safe_actor, &project_id)?
        .ok_or_else(|| ProjectError::NotFound(project_id))
}

/// Backward-compatible wrapper defaulting actor to current OS user identity.
pub fn create_project(
    conn: &Connection,
    layout: &WorkspaceLayoutConfig,
    name: &str,
    description: &str,
    primary_tool_id: Option<&str>,
) -> Result<ProjectRecord, ProjectError> {
    create_project_for_actor(
        conn,
        layout,
        &current_os_user_id(),
        name,
        description,
        primary_tool_id,
        None,
    )
}

pub fn grant_project_membership(
    conn: &Connection,
    grantor: &str,
    name_or_id: &str,
    principal_id: &str,
    role: ProjectRole,
) -> Result<(), ProjectError> {
    let proj = get_project_raw(conn, name_or_id)?
        .ok_or_else(|| ProjectError::NotFound(name_or_id.to_string()))?;
    if proj.owner_user_id != grantor {
        return Err(ProjectError::Unauthorized(
            proj.name,
            "only project owner can manage membership".to_string(),
        ));
    }
    if proj.lifecycle_state != ProjectLifecycleState::Active {
        return Err(ProjectError::InvalidLifecycleState(
            proj.name,
            proj.lifecycle_state.as_str().to_string(),
        ));
    }
    let now = Timestamp::now().to_string();
    conn.execute(
        "INSERT INTO project_memberships (project_id, principal_id, role, granted_at, revoked_at)
         VALUES (?1, ?2, ?3, ?4, NULL)
         ON CONFLICT(project_id, principal_id) DO UPDATE SET
           role = excluded.role,
           granted_at = excluded.granted_at,
           revoked_at = NULL",
        params![proj.project_id, principal_id, role.as_str(), now],
    )?;
    Ok(())
}

pub fn register_project_resource(
    conn: &Connection,
    project_id: &str,
    resource_id: &str,
    resource_kind: &str,
    state: &str,
    is_remote: bool,
    detail: &str,
) -> Result<(), ProjectError> {
    let now = Timestamp::now().to_string();
    conn.execute(
        "INSERT INTO project_resources (resource_id, project_id, resource_kind, state, is_remote, detail, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(resource_id) DO UPDATE SET
           state = excluded.state,
           detail = excluded.detail",
        params![
            resource_id,
            project_id,
            resource_kind,
            state,
            if is_remote { 1i64 } else { 0i64 },
            detail,
            now
        ],
    )?;
    Ok(())
}

pub fn associate_project_tool(
    conn: &Connection,
    name_or_id: &str,
    tool_id: &str,
) -> Result<ProjectRecord, ProjectError> {
    let proj = get_project_raw(conn, name_or_id)?
        .ok_or_else(|| ProjectError::NotFound(name_or_id.to_string()))?;
    if proj.lifecycle_state != ProjectLifecycleState::Active {
        return Err(ProjectError::InvalidLifecycleState(
            proj.name,
            proj.lifecycle_state.as_str().to_string(),
        ));
    }
    let now = Timestamp::now().to_string();
    conn.execute(
        "INSERT OR IGNORE INTO project_tools (project_id, tool_id, associated_at) VALUES (?1, ?2, ?3)",
        params![proj.project_id, tool_id, now],
    )?;
    conn.execute(
        "UPDATE projects SET updated_at = ?2 WHERE project_id = ?1",
        params![proj.project_id, now],
    )?;
    get_project_raw(conn, &proj.project_id)?.ok_or_else(|| ProjectError::NotFound(proj.project_id))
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

fn lookup_caller_role(
    conn: &Connection,
    project_id: &str,
    owner_user_id: &str,
    actor: &str,
) -> Result<Option<ProjectRole>, ProjectError> {
    let role_s: Option<String> = conn
        .query_row(
            "SELECT role FROM project_memberships
             WHERE project_id = ?1 AND principal_id = ?2 AND revoked_at IS NULL",
            params![project_id, actor],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(r) = role_s {
        return Ok(ProjectRole::parse(&r));
    }
    if owner_user_id == actor {
        return Ok(Some(ProjectRole::Owner));
    }
    Ok(None)
}

fn active_project_id_for_user(
    conn: &Connection,
    actor: &str,
) -> Result<Option<String>, ProjectError> {
    Ok(conn
        .query_row(
            "SELECT active_project_id FROM project_context WHERE os_user_id = ?1",
            params![actor],
            |r| r.get::<_, Option<String>>(0),
        )
        .optional()?
        .flatten())
}

fn get_project_raw(
    conn: &Connection,
    name_or_id: &str,
) -> Result<Option<ProjectRecord>, ProjectError> {
    let rec = conn
        .query_row(
            "SELECT project_id, name, root_path, description, primary_tool_id,
                    owner_user_id, lifecycle_state, isolation_namespace, deleted_at,
                    created_at, updated_at
             FROM projects WHERE project_id = ?1 OR name = ?1",
            params![name_or_id],
            |r| {
                Ok(ProjectRecord {
                    project_id: r.get(0)?,
                    name: r.get(1)?,
                    root_path: PathBuf::from(r.get::<_, String>(2)?),
                    description: r.get(3)?,
                    primary_tool_id: r.get(4)?,
                    associated_tools: Vec::new(),
                    owner_user_id: r.get(5)?,
                    lifecycle_state: ProjectLifecycleState::parse(&r.get::<_, String>(6)?),
                    isolation_namespace: r.get(7)?,
                    deleted_at: r.get(8)?,
                    caller_role: None,
                    active: false,
                    created_at: r.get(9)?,
                    updated_at: r.get(10)?,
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

pub fn get_project(
    conn: &Connection,
    name_or_id: &str,
) -> Result<Option<ProjectRecord>, ProjectError> {
    let Some(mut p) = get_project_raw(conn, name_or_id)? else {
        return Ok(None);
    };
    if p.lifecycle_state == ProjectLifecycleState::DeletedTombstone {
        return Ok(None);
    }
    let actor = current_os_user_id();
    p.caller_role = lookup_caller_role(conn, &p.project_id, &p.owner_user_id, &actor)?;
    p.active = active_project_id_for_user(conn, &actor)?.as_deref() == Some(&p.project_id);
    Ok(Some(p))
}

pub fn get_project_for_actor(
    conn: &Connection,
    actor: &str,
    name_or_id: &str,
) -> Result<Option<ProjectRecord>, ProjectError> {
    let Some(mut p) = get_project_raw(conn, name_or_id)? else {
        return Ok(None);
    };
    let Some(role) = lookup_caller_role(conn, &p.project_id, &p.owner_user_id, actor)? else {
        return Err(ProjectError::Unauthorized(
            name_or_id.to_string(),
            format!("actor `{actor}` is not a member of project `{}`", p.name),
        ));
    };
    p.caller_role = Some(role);
    p.active = active_project_id_for_user(conn, actor)?.as_deref() == Some(&p.project_id);
    Ok(Some(p))
}

/// Opens an active authorized project and binds it as the caller's active isolated context.
pub fn open_project_for_actor(
    conn: &Connection,
    actor: &str,
    name_or_id: &str,
) -> Result<ProjectRecord, ProjectError> {
    let mut proj = get_project_raw(conn, name_or_id)?
        .ok_or_else(|| ProjectError::NotFound(name_or_id.to_string()))?;
    let Some(role) = lookup_caller_role(conn, &proj.project_id, &proj.owner_user_id, actor)? else {
        return Err(ProjectError::Unauthorized(
            proj.name,
            format!("actor `{actor}` lacks membership to open project"),
        ));
    };
    if proj.lifecycle_state != ProjectLifecycleState::Active {
        return Err(ProjectError::InvalidLifecycleState(
            proj.name,
            proj.lifecycle_state.as_str().to_string(),
        ));
    }
    let now = Timestamp::now().to_string();
    conn.execute(
        "INSERT INTO project_context (os_user_id, active_project_id, updated_at)
         VALUES (?1, ?2, ?3)
         ON CONFLICT(os_user_id) DO UPDATE SET
           active_project_id = excluded.active_project_id,
           updated_at = excluded.updated_at",
        params![actor, proj.project_id, now],
    )?;
    proj.caller_role = Some(role);
    proj.active = true;
    Ok(proj)
}

/// Returns the caller's currently active project, or `None` when in `global` scope.
pub fn get_active_project_for_actor(
    conn: &Connection,
    actor: &str,
) -> Result<Option<ProjectRecord>, ProjectError> {
    let Some(pid) = active_project_id_for_user(conn, actor)? else {
        return Ok(None);
    };
    let Some(proj) = get_project_raw(conn, &pid)? else {
        return Ok(None);
    };
    if proj.lifecycle_state != ProjectLifecycleState::Active {
        return Ok(None);
    }
    match lookup_caller_role(conn, &proj.project_id, &proj.owner_user_id, actor)? {
        Some(role) => {
            let mut out = proj;
            out.caller_role = Some(role);
            out.active = true;
            Ok(Some(out))
        }
        None => Ok(None),
    }
}

/// Lists all active projects visible to `actor` with ownership, role, state, and active flag.
pub fn list_projects_for_actor(
    conn: &Connection,
    actor: &str,
) -> Result<Vec<ProjectRecord>, ProjectError> {
    let active_id = active_project_id_for_user(conn, actor)?;
    let mut stmt = conn.prepare(
        "SELECT project_id, name, root_path, description, primary_tool_id,
                owner_user_id, lifecycle_state, isolation_namespace, deleted_at,
                created_at, updated_at
         FROM projects
         WHERE lifecycle_state != 'deleted_tombstone'
         ORDER BY updated_at DESC",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(ProjectRecord {
            project_id: r.get(0)?,
            name: r.get(1)?,
            root_path: PathBuf::from(r.get::<_, String>(2)?),
            description: r.get(3)?,
            primary_tool_id: r.get(4)?,
            associated_tools: Vec::new(),
            owner_user_id: r.get(5)?,
            lifecycle_state: ProjectLifecycleState::parse(&r.get::<_, String>(6)?),
            isolation_namespace: r.get(7)?,
            deleted_at: r.get(8)?,
            caller_role: None,
            active: false,
            created_at: r.get(9)?,
            updated_at: r.get(10)?,
        })
    })?;
    let mut out = Vec::new();
    for row in rows {
        let mut p = row?;
        let Some(role) = lookup_caller_role(conn, &p.project_id, &p.owner_user_id, actor)? else {
            continue;
        };
        p.associated_tools = load_associated_tools(conn, &p.project_id)?;
        p.caller_role = Some(role);
        p.active = active_id.as_deref() == Some(&p.project_id);
        out.push(p);
    }
    Ok(out)
}

pub fn list_projects(conn: &Connection) -> Result<Vec<ProjectRecord>, ProjectError> {
    list_projects_for_actor(conn, &current_os_user_id())
}

/// Staged project deletion (`M0`):
/// 1. Requires explicit confirmation (`confirmed == true`) and `Owner` authorization.
/// 2. Transitions to `deleting_pending` (idempotently resuming if a previous delete was interrupted).
/// 3. Inspects `project_resources` for active local jobs/sessions; reverts to `active` and blocks if any remain.
/// 4. Cleans only local project files (`root_path`), never deleting remote resources (`is_remote = 1`).
/// 5. Clears `project_context` & `project_tools` and tombstones metadata (`deleted_tombstone`).
pub fn delete_project_staged(
    conn: &Connection,
    layout: &WorkspaceLayoutConfig,
    actor: &str,
    name_or_id: &str,
    confirmed: bool,
) -> Result<ProjectDeletionOutcome, ProjectError> {
    let proj = get_project_raw(conn, name_or_id)?
        .ok_or_else(|| ProjectError::NotFound(name_or_id.to_string()))?;

    let role = lookup_caller_role(conn, &proj.project_id, &proj.owner_user_id, actor)?;
    if role != Some(ProjectRole::Owner) {
        return Err(ProjectError::Unauthorized(
            proj.name,
            "only project owner may delete project".to_string(),
        ));
    }
    if proj.lifecycle_state == ProjectLifecycleState::DeletedTombstone {
        return Err(ProjectError::InvalidLifecycleState(
            proj.name,
            "deleted_tombstone".to_string(),
        ));
    }
    if !confirmed {
        return Err(ProjectError::DeletionRequiresConfirmation(proj.name));
    }

    // Stage 1: mark deleting_pending
    let now = Timestamp::now().to_string();
    conn.execute(
        "UPDATE projects SET lifecycle_state = 'deleting_pending', updated_at = ?2 WHERE project_id = ?1",
        params![proj.project_id, now],
    )?;

    // Stage 2: inspect blocking active dependencies (`is_remote = 0 AND state = 'active'`)
    let blockers: Vec<(String, String)> = {
        let mut stmt = conn.prepare(
            "SELECT resource_kind, detail FROM project_resources
             WHERE project_id = ?1 AND is_remote = 0 AND state = 'active'",
        )?;
        let rows: Vec<(String, String)> = stmt
            .query_map(params![proj.project_id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        rows
    };
    if !blockers.is_empty() {
        let summary = blockers
            .iter()
            .map(|(k, d)| format!("{k}({d})"))
            .collect::<Vec<_>>()
            .join(", ");
        // Only revert to active if it wasn't already deleting_pending before this request, or revert safely so project stays usable
        let _ = conn.execute(
            "UPDATE projects SET lifecycle_state = 'active', updated_at = ?2 WHERE project_id = ?1",
            params![proj.project_id, Timestamp::now().to_string()],
        );
        return Err(ProjectError::DeletionBlocked(proj.name, summary));
    }

    // Count remote resources preserved intact without remote deletion
    let preserved_remote_count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM project_resources WHERE project_id = ?1 AND is_remote = 1",
        params![proj.project_id],
        |r| r.get(0),
    )?;

    // Stage 3: clean ONLY local project directory bounded inside projects_root
    let mut local_dir_removed = false;
    if proj.root_path.exists() {
        if let (Ok(canon_root), Ok(canon_proj)) = (
            layout.projects_root.canonicalize(),
            proj.root_path.canonicalize(),
        ) {
            if canon_proj.starts_with(&canon_root) && canon_proj != canon_root {
                std::fs::remove_dir_all(&canon_proj)?;
                local_dir_removed = true;
            }
        }
    }

    // Stage 4: clear active context pointers, detach local tools, record deleted_tombstone
    let deleted_at = Timestamp::now().to_string();
    let tx = conn.unchecked_transaction()?;
    tx.execute(
        "UPDATE project_context SET active_project_id = NULL, updated_at = ?2 WHERE active_project_id = ?1",
        params![proj.project_id, deleted_at],
    )?;
    tx.execute(
        "DELETE FROM project_tools WHERE project_id = ?1",
        params![proj.project_id],
    )?;
    tx.execute(
        "UPDATE projects
         SET lifecycle_state = 'deleted_tombstone', deleted_at = ?2, updated_at = ?2
         WHERE project_id = ?1",
        params![proj.project_id, deleted_at],
    )?;
    tx.commit()?;

    Ok(ProjectDeletionOutcome {
        project_id: proj.project_id,
        name: proj.name,
        lifecycle_state: ProjectLifecycleState::DeletedTombstone,
        deleted_at,
        local_dir_removed,
        preserved_remote_resources: usize::try_from(preserved_remote_count).unwrap_or(0),
    })
}
