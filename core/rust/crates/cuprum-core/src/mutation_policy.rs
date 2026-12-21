//! Authoritative Mutation Mode Policy, Authorization & Append-Only Audit Engine (`M1`).
//!
//! Security model:
//! - Normal mode (`normal`): read-only by default; project/remote/destructive mutations fail closed.
//! - Mutation mode (`mutation`): policy-authorized writes scoped to an explicit active project,
//!   least-privilege capability grant, risk ceiling, quota, policy version, and approval.
//! - Restricted mode (`restricted`): hard read-only lock blocking all mutations immediately.
//! - Audit events are append-only (SQLite trigger protected) and secret-redacted before insert.

use crate::projects::{
    get_active_project_for_actor, get_project_for_actor, ProjectLifecycleState, ProjectRole,
};
use jiff::Timestamp;
use rusqlite::{params, Connection, OptionalExtension};
use security_manager::redact_secrets;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

const FORBIDDEN_UNTRUSTED_CAPABILITIES: &[&str] = &[
    "raw_shell",
    "shell_exec",
    "arbitrary_root",
    "sudo_exec",
    "bypass_policy",
];

#[derive(Debug, Error)]
pub enum MutationPolicyError {
    #[error("SQLite error in mutation policy engine: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("JSON error in mutation policy engine: {0}")]
    Json(#[from] serde_json::Error),
    #[error("authentication failed: {0}")]
    AuthenticationRequired(String),
    #[error("policy denied `{action}` in mode `{mode}`: {reason}")]
    Denied {
        action: String,
        mode: String,
        reason: String,
    },
    #[error("approval required for high-risk or gated action `{0}`: {1}")]
    ApprovalRequired(String, String),
    #[error("quota exhausted for `{0}`")]
    QuotaExhausted(String),
    #[error("idempotency conflict for key `{0}`: {1}")]
    IdempotencyConflict(String, String),
    #[error("project `{0}` not found or unauthorized: {1}")]
    ProjectUnavailable(String, String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MutationMode {
    #[default]
    Normal,
    Mutation,
    Restricted,
}

impl MutationMode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Mutation => "mutation",
            Self::Restricted => "restricted",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, MutationPolicyError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "normal" => Ok(Self::Normal),
            "mutation" => Ok(Self::Mutation),
            "restricted" => Ok(Self::Restricted),
            other => Err(MutationPolicyError::Denied {
                action: "mode_parse".into(),
                mode: other.to_string(),
                reason: "unsupported mutation mode".into(),
            }),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionRiskLevel {
    ReadOnly = 0,
    StandardWrite = 1,
    HighImpact = 2,
}

impl ActionRiskLevel {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read_only",
            Self::StandardWrite => "standard_write",
            Self::HighImpact => "high_impact",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, MutationPolicyError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "read_only" => Ok(Self::ReadOnly),
            "standard_write" => Ok(Self::StandardWrite),
            "high_impact" => Ok(Self::HighImpact),
            other => Err(MutationPolicyError::Denied {
                action: "risk_parse".into(),
                mode: "unknown".into(),
                reason: format!("invalid risk level `{other}`"),
            }),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCapabilityDeclaration {
    pub tool_or_op: String,
    pub capability: String,
    pub risk_level: ActionRiskLevel,
    pub requires_strong_approval: bool,
    pub mutating: bool,
}

/// Authoritative declaration table mapping every mutating tool/action to its capability & risk level.
#[must_use]
pub fn declared_tool_capabilities() -> Vec<ToolCapabilityDeclaration> {
    vec![
        ToolCapabilityDeclaration {
            tool_or_op: "project.inspect".into(),
            capability: "project:read".into(),
            risk_level: ActionRiskLevel::ReadOnly,
            requires_strong_approval: false,
            mutating: false,
        },
        ToolCapabilityDeclaration {
            tool_or_op: "project.write_file".into(),
            capability: "project:write".into(),
            risk_level: ActionRiskLevel::StandardWrite,
            requires_strong_approval: false,
            mutating: true,
        },
        ToolCapabilityDeclaration {
            tool_or_op: "project.associate_tool".into(),
            capability: "project:tool_bind".into(),
            risk_level: ActionRiskLevel::StandardWrite,
            requires_strong_approval: false,
            mutating: true,
        },
        ToolCapabilityDeclaration {
            tool_or_op: "remote.github_publish".into(),
            capability: "remote:publish".into(),
            risk_level: ActionRiskLevel::HighImpact,
            requires_strong_approval: true,
            mutating: true,
        },
        ToolCapabilityDeclaration {
            tool_or_op: "account.credential_modify".into(),
            capability: "account:credential_write".into(),
            risk_level: ActionRiskLevel::HighImpact,
            requires_strong_approval: true,
            mutating: true,
        },
        ToolCapabilityDeclaration {
            tool_or_op: "cluster.job_submit".into(),
            capability: "cluster:submit".into(),
            risk_level: ActionRiskLevel::HighImpact,
            requires_strong_approval: true,
            mutating: true,
        },
        ToolCapabilityDeclaration {
            tool_or_op: "project.destructive_purge".into(),
            capability: "project:destructive".into(),
            risk_level: ActionRiskLevel::HighImpact,
            requires_strong_approval: true,
            mutating: true,
        },
    ]
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MutationPolicyStatus {
    pub global_mode: MutationMode,
    pub project_id: Option<String>,
    pub project_name: Option<String>,
    pub project_mode: MutationMode,
    pub effective_mode: MutationMode,
    pub policy_version: u64,
    pub actor: String,
    pub active_grants: Vec<MutationGrantRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MutationGrantRecord {
    pub grant_id: String,
    pub principal_id: String,
    pub project_id: String,
    pub capability: String,
    pub max_risk: ActionRiskLevel,
    pub quota_remaining: u64,
    pub granted_by: String,
    pub policy_version: u64,
    pub revoked_at: Option<String>,
    pub expires_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MutationAuditRecord {
    pub event_id: i64,
    pub correlation_id: String,
    pub actor: String,
    pub project_id: String,
    pub requested_action: String,
    pub capability: String,
    pub risk_level: ActionRiskLevel,
    pub policy_version: u64,
    pub decision: String,
    pub approval_id: Option<String>,
    pub target: String,
    pub idempotency_key: Option<String>,
    pub outcome: String,
    pub created_at: String,
}

#[derive(Debug, Clone)]
pub struct GrantMutationInput<'a> {
    pub grantor: &'a str,
    pub principal_id: &'a str,
    pub project_name_or_id: &'a str,
    pub capability: &'a str,
    pub max_risk: ActionRiskLevel,
    pub quota: u64,
    pub expires_at: Option<&'a str>,
}

#[derive(Debug, Clone)]
pub struct GrantApprovalInput<'a> {
    pub approval_id: &'a str,
    pub principal_id: &'a str,
    pub project_id: &'a str,
    pub capability: &'a str,
    pub target_resource: &'a str,
    pub risk_level: ActionRiskLevel,
    pub approved_by: &'a str,
    pub strong_auth_verified: bool,
    pub expires_at: &'a str,
}

#[derive(Debug, Clone)]
pub struct EvaluateMutationInput<'a> {
    pub actor: &'a str,
    pub auth_verified: bool,
    pub project_name_or_id: Option<&'a str>,
    pub action: &'a str,
    pub capability: &'a str,
    pub risk_level: ActionRiskLevel,
    pub target: &'a str,
    pub approval_id: Option<&'a str>,
    pub idempotency_key: Option<&'a str>,
    pub detail_for_audit: &'a str,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MutationDecisionOutcome {
    pub allowed: bool,
    pub idempotent_replay: bool,
    pub correlation_id: String,
    pub effective_mode: MutationMode,
    pub project_id: String,
    pub policy_version: u64,
    pub decision: String,
    pub audit_event_id: i64,
}

fn scrub_audit_field(raw: &str) -> String {
    let mut cleaned = String::new();
    let mut in_pem = false;
    for line in raw.lines() {
        if line.contains("BEGIN ") && line.contains("PRIVATE KEY") {
            cleaned.push_str("[REDACTED_PRIVATE_KEY]\n");
            if !(line.contains("END ") && line.contains("PRIVATE KEY")) {
                in_pem = true;
            }
            continue;
        }
        if in_pem {
            if line.contains("END ") && line.contains("PRIVATE KEY") {
                in_pem = false;
            }
            continue;
        }
        cleaned.push_str(&redact_secrets(line));
        cleaned.push('\n');
    }
    if !raw.ends_with('\n') && cleaned.ends_with('\n') {
        cleaned.pop();
    }
    cleaned
}

fn read_scope_mode(
    conn: &Connection,
    scope: &str,
) -> Result<(MutationMode, Option<String>, u64), MutationPolicyError> {
    let row: Option<(String, Option<String>, i64)> = conn
        .query_row(
            "SELECT mode, active_project_id, policy_version FROM mutation_policy_state WHERE policy_scope = ?1",
            params![scope],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    match row {
        Some((m, pid, pv)) => Ok((MutationMode::parse(&m)?, pid, pv.max(1) as u64)),
        None => Ok((MutationMode::Normal, None, 1)),
    }
}

#[allow(clippy::too_many_arguments)]
fn write_audit_event(
    conn: &Connection,
    correlation_id: &str,
    actor: &str,
    project_id: &str,
    action: &str,
    capability: &str,
    risk: ActionRiskLevel,
    policy_version: u64,
    decision: &str,
    approval_id: Option<&str>,
    target: &str,
    idempotency_key: Option<&str>,
    outcome: &str,
) -> Result<i64, MutationPolicyError> {
    let now = Timestamp::now().to_string();
    conn.execute(
        "INSERT INTO mutation_audit_events (
            correlation_id, actor, project_id, requested_action, capability, risk_level,
            policy_version, decision, approval_id, target, idempotency_key, outcome, created_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        params![
            correlation_id,
            scrub_audit_field(actor),
            scrub_audit_field(project_id),
            scrub_audit_field(action),
            scrub_audit_field(capability),
            risk.as_str(),
            i64::try_from(policy_version).unwrap_or(i64::MAX),
            decision,
            approval_id,
            scrub_audit_field(target),
            idempotency_key,
            scrub_audit_field(outcome),
            now,
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Returns effective policy status without leaking secrets.
pub fn inspect_mutation_status(
    conn: &Connection,
    actor: &str,
    project_name_or_id: Option<&str>,
) -> Result<MutationPolicyStatus, MutationPolicyError> {
    if actor.trim().is_empty() {
        return Err(MutationPolicyError::AuthenticationRequired(
            "actor cannot be empty".into(),
        ));
    }
    let (global_mode, global_active_pid, global_pv) = read_scope_mode(conn, "global")?;

    let resolved_proj = match project_name_or_id {
        Some(target) => get_project_for_actor(conn, actor, target)
            .map_err(|e| MutationPolicyError::ProjectUnavailable(target.into(), e.to_string()))?,
        None => get_active_project_for_actor(conn, actor)
            .map_err(|e| MutationPolicyError::ProjectUnavailable("active".into(), e.to_string()))?,
    };

    let (pid_opt, pname_opt, proj_mode, proj_pv, active_grants) = match resolved_proj {
        Some(p) => {
            let scope = format!("proj:{}", p.project_id);
            let (pm, _, pv) = read_scope_mode(conn, &scope)?;
            let grants = list_grants_for_principal(conn, actor, &p.project_id)?;
            (Some(p.project_id), Some(p.name), pm, pv, grants)
        }
        None => (
            global_active_pid,
            None,
            MutationMode::Normal,
            global_pv,
            Vec::new(),
        ),
    };

    let effective_mode =
        if global_mode == MutationMode::Restricted || proj_mode == MutationMode::Restricted {
            MutationMode::Restricted
        } else if global_mode == MutationMode::Mutation && proj_mode == MutationMode::Mutation {
            MutationMode::Mutation
        } else {
            MutationMode::Normal
        };

    Ok(MutationPolicyStatus {
        global_mode,
        project_id: pid_opt,
        project_name: pname_opt,
        project_mode: proj_mode,
        effective_mode,
        policy_version: proj_pv.max(global_pv),
        actor: actor.to_string(),
        active_grants,
    })
}

/// Activates Mutation Mode for an authenticated project owner/maintainer and records audit event.
pub fn activate_mutation_mode(
    conn: &Connection,
    actor: &str,
    auth_verified: bool,
    project_name_or_id: &str,
    reason: &str,
) -> Result<MutationPolicyStatus, MutationPolicyError> {
    if !auth_verified || actor.trim().is_empty() {
        return Err(MutationPolicyError::AuthenticationRequired(
            "verified actor identity required (username-as-secret forbidden)".into(),
        ));
    }
    let proj = get_project_for_actor(conn, actor, project_name_or_id)
        .map_err(|e| {
            MutationPolicyError::ProjectUnavailable(project_name_or_id.into(), e.to_string())
        })?
        .ok_or_else(|| {
            MutationPolicyError::ProjectUnavailable(
                project_name_or_id.into(),
                "project not found".into(),
            )
        })?;
    if proj.lifecycle_state != ProjectLifecycleState::Active {
        return Err(MutationPolicyError::ProjectUnavailable(
            proj.name,
            "project is not active".into(),
        ));
    }
    if proj.caller_role == Some(ProjectRole::Viewer) {
        return Err(MutationPolicyError::Denied {
            action: "activate_mutation_mode".into(),
            mode: "normal".into(),
            reason: "viewer role cannot activate mutation mode".into(),
        });
    }

    let (g_mode, _, g_pv) = read_scope_mode(conn, "global")?;
    if g_mode == MutationMode::Restricted {
        return Err(MutationPolicyError::Denied {
            action: "activate_mutation_mode".into(),
            mode: "restricted".into(),
            reason: "global restricted mode lock must be lifted first".into(),
        });
    }

    let now = Timestamp::now().to_string();
    let scope = format!("proj:{}", proj.project_id);
    let (_, _, p_pv) = read_scope_mode(conn, &scope)?;
    let next_pv = g_pv.max(p_pv);
    let tx = conn.unchecked_transaction()?;
    tx.execute(
        "INSERT INTO mutation_policy_state (policy_scope, mode, active_project_id, policy_version, activated_by, reason, updated_at)
         VALUES ('global', 'mutation', ?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(policy_scope) DO UPDATE SET
           mode = 'mutation',
           active_project_id = excluded.active_project_id,
           policy_version = excluded.policy_version,
           activated_by = excluded.activated_by,
           reason = excluded.reason,
           updated_at = excluded.updated_at",
        params![
            proj.project_id,
            i64::try_from(next_pv).unwrap_or(1),
            actor,
            scrub_audit_field(reason),
            now,
        ],
    )?;
    tx.execute(
        "INSERT INTO mutation_policy_state (policy_scope, mode, active_project_id, policy_version, activated_by, reason, updated_at)
         VALUES (?1, 'mutation', ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(policy_scope) DO UPDATE SET
           mode = 'mutation',
           policy_version = excluded.policy_version,
           activated_by = excluded.activated_by,
           reason = excluded.reason,
           updated_at = excluded.updated_at",
        params![
            scope,
            proj.project_id,
            i64::try_from(next_pv).unwrap_or(1),
            actor,
            scrub_audit_field(reason),
            now,
        ],
    )?;
    write_audit_event(
        &tx,
        &Uuid::new_v4().to_string(),
        actor,
        &proj.project_id,
        "mutation_mode_activate",
        "policy:mode",
        ActionRiskLevel::HighImpact,
        next_pv,
        "allow",
        None,
        &proj.name,
        None,
        reason,
    )?;
    tx.commit()?;
    inspect_mutation_status(conn, actor, Some(&proj.project_id))
}

/// Switches global or project mode back to `normal` (read-only) or `restricted` (locked read-only).
pub fn set_mutation_mode_safeguard(
    conn: &Connection,
    actor: &str,
    project_name_or_id: Option<&str>,
    target_mode: MutationMode,
    reason: &str,
) -> Result<MutationPolicyStatus, MutationPolicyError> {
    if target_mode == MutationMode::Mutation {
        return Err(MutationPolicyError::Denied {
            action: "set_mutation_mode_safeguard".into(),
            mode: "normal".into(),
            reason: "use activate_mutation_mode with project + verified auth".into(),
        });
    }
    let now = Timestamp::now().to_string();
    let mut scope = "global".to_string();
    let mut audit_pid = "global".to_string();
    if let Some(target) = project_name_or_id {
        let proj = get_project_for_actor(conn, actor, target)
            .map_err(|e| MutationPolicyError::ProjectUnavailable(target.into(), e.to_string()))?
            .ok_or_else(|| {
                MutationPolicyError::ProjectUnavailable(target.into(), "not found".into())
            })?;
        scope = format!("proj:{}", proj.project_id);
        audit_pid = proj.project_id;
    }

    let (_, _, pv) = read_scope_mode(conn, &scope)?;
    let tx = conn.unchecked_transaction()?;
    tx.execute(
        "INSERT INTO mutation_policy_state (policy_scope, mode, active_project_id, policy_version, activated_by, reason, updated_at)
         VALUES (?1, ?2, NULL, ?3, ?4, ?5, ?6)
         ON CONFLICT(policy_scope) DO UPDATE SET
           mode = excluded.mode,
           activated_by = excluded.activated_by,
           reason = excluded.reason,
           updated_at = excluded.updated_at",
        params![
            scope,
            target_mode.as_str(),
            i64::try_from(pv).unwrap_or(1),
            actor,
            scrub_audit_field(reason),
            now,
        ],
    )?;
    if scope == "global" {
        tx.execute(
            "UPDATE mutation_policy_state SET mode = ?1, updated_at = ?2 WHERE policy_scope != 'global'",
            params![target_mode.as_str(), now],
        )?;
    }
    write_audit_event(
        &tx,
        &Uuid::new_v4().to_string(),
        actor,
        &audit_pid,
        "mutation_mode_transition",
        "policy:mode",
        ActionRiskLevel::StandardWrite,
        pv,
        "allow",
        None,
        &scope,
        None,
        reason,
    )?;
    tx.commit()?;
    inspect_mutation_status(conn, actor, project_name_or_id)
}

/// Grants least-privilege capability & quota scoped strictly to one project (`no wildcards`).
pub fn grant_project_capability(
    conn: &Connection,
    input: &GrantMutationInput<'_>,
) -> Result<MutationGrantRecord, MutationPolicyError> {
    if FORBIDDEN_UNTRUSTED_CAPABILITIES.contains(&input.capability)
        || input.capability.contains('*')
    {
        return Err(MutationPolicyError::Denied {
            action: "grant_capability".into(),
            mode: "policy".into(),
            reason: format!(
                "wildcard or prohibited shell/root capability `{}` forbidden",
                input.capability
            ),
        });
    }
    let proj = get_project_for_actor(conn, input.grantor, input.project_name_or_id)
        .map_err(|e| {
            MutationPolicyError::ProjectUnavailable(input.project_name_or_id.into(), e.to_string())
        })?
        .ok_or_else(|| {
            MutationPolicyError::ProjectUnavailable(
                input.project_name_or_id.into(),
                "not found".into(),
            )
        })?;
    if proj.caller_role != Some(ProjectRole::Owner) {
        return Err(MutationPolicyError::Denied {
            action: "grant_capability".into(),
            mode: "policy".into(),
            reason: "only project owner may grant mutation capabilities".into(),
        });
    }

    let (_, _, pv) = read_scope_mode(conn, &format!("proj:{}", proj.project_id))?;
    let grant_id = Uuid::new_v4().to_string();
    let now = Timestamp::now().to_string();
    conn.execute(
        "INSERT INTO mutation_grants (
            grant_id, principal_id, project_id, capability, max_risk, quota_remaining,
            granted_by, policy_version, revoked_at, revocation_reason, expires_at, created_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL, NULL, ?9, ?10)",
        params![
            grant_id,
            input.principal_id,
            proj.project_id,
            input.capability,
            input.max_risk.as_str(),
            i64::try_from(input.quota).unwrap_or(0),
            input.grantor,
            i64::try_from(pv).unwrap_or(1),
            input.expires_at,
            now,
        ],
    )?;

    Ok(MutationGrantRecord {
        grant_id,
        principal_id: input.principal_id.to_string(),
        project_id: proj.project_id,
        capability: input.capability.to_string(),
        max_risk: input.max_risk,
        quota_remaining: input.quota,
        granted_by: input.grantor.to_string(),
        policy_version: pv,
        revoked_at: None,
        expires_at: input.expires_at.map(ToString::to_string),
    })
}

/// Immediately revokes a capability grant OR bumps policy_version to invalidate stale grants.
pub fn revoke_project_grant(
    conn: &Connection,
    actor: &str,
    grant_id: &str,
    reason: &str,
) -> Result<(), MutationPolicyError> {
    let now = Timestamp::now().to_string();
    let updated = conn.execute(
        "UPDATE mutation_grants SET revoked_at = ?2, revocation_reason = ?3 WHERE grant_id = ?1",
        params![grant_id, now, scrub_audit_field(reason)],
    )?;
    if updated == 0 {
        return Err(MutationPolicyError::Denied {
            action: "revoke_grant".into(),
            mode: "policy".into(),
            reason: format!("unknown grant `{grant_id}`"),
        });
    }
    write_audit_event(
        conn,
        &Uuid::new_v4().to_string(),
        actor,
        "policy",
        "grant_revoked",
        "policy:grant",
        ActionRiskLevel::HighImpact,
        1,
        "allow",
        None,
        grant_id,
        None,
        reason,
    )?;
    Ok(())
}

/// Bumps policy_version for a project, forcing re-authorization of old-version grants.
pub fn bump_project_policy_version(
    conn: &Connection,
    actor: &str,
    project_id: &str,
) -> Result<u64, MutationPolicyError> {
    let scope = format!("proj:{project_id}");
    let (mode, _, pv) = read_scope_mode(conn, &scope)?;
    let next = pv + 1;
    let now = Timestamp::now().to_string();
    conn.execute(
        "INSERT INTO mutation_policy_state (policy_scope, mode, active_project_id, policy_version, activated_by, reason, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, 'policy version bump', ?6)
         ON CONFLICT(policy_scope) DO UPDATE SET policy_version = excluded.policy_version, updated_at = excluded.updated_at",
        params![scope, mode.as_str(), project_id, i64::try_from(next).unwrap_or(i64::MAX), actor, now],
    )?;
    Ok(next)
}

pub fn grant_mutation_approval(
    conn: &Connection,
    input: &GrantApprovalInput<'_>,
) -> Result<(), MutationPolicyError> {
    if input.approval_id.trim().is_empty() || input.target_resource == "*" {
        return Err(MutationPolicyError::ApprovalRequired(
            input.capability.into(),
            "wildcard target `*` and empty approval_id are forbidden".into(),
        ));
    }
    conn.execute(
        "INSERT INTO mutation_approvals (
            approval_id, principal_id, project_id, capability, target_resource,
            risk_level, approved_by, strong_auth_verified, expires_at, consumed_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, NULL)",
        params![
            input.approval_id,
            input.principal_id,
            input.project_id,
            input.capability,
            input.target_resource,
            input.risk_level.as_str(),
            input.approved_by,
            if input.strong_auth_verified {
                1i64
            } else {
                0i64
            },
            input.expires_at,
        ],
    )?;
    Ok(())
}

pub fn list_grants_for_principal(
    conn: &Connection,
    principal_id: &str,
    project_id: &str,
) -> Result<Vec<MutationGrantRecord>, MutationPolicyError> {
    let mut stmt = conn.prepare(
        "SELECT grant_id, principal_id, project_id, capability, max_risk, quota_remaining,
                granted_by, policy_version, revoked_at, expires_at
         FROM mutation_grants
         WHERE principal_id = ?1 AND project_id = ?2 AND revoked_at IS NULL
         ORDER BY created_at ASC",
    )?;
    let rows = stmt
        .query_map(params![principal_id, project_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, i64>(7)?,
                r.get::<_, Option<String>>(8)?,
                r.get::<_, Option<String>>(9)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;

    let mut out = Vec::with_capacity(rows.len());
    for (gid, pid, proj_id, cap, risk_s, quota, by, pv, rev, exp) in rows {
        out.push(MutationGrantRecord {
            grant_id: gid,
            principal_id: pid,
            project_id: proj_id,
            capability: cap,
            max_risk: ActionRiskLevel::parse(&risk_s)?,
            quota_remaining: quota.max(0) as u64,
            granted_by: by,
            policy_version: pv.max(1) as u64,
            revoked_at: rev,
            expires_at: exp,
        });
    }
    Ok(out)
}

/// Fail-closed policy evaluation, quota decrement, approval verification, idempotency check,
/// and append-only secret-redacted audit persistence (`M1`).
pub fn evaluate_and_record_mutation(
    conn: &Connection,
    req: &EvaluateMutationInput<'_>,
) -> Result<MutationDecisionOutcome, MutationPolicyError> {
    let correlation_id = Uuid::new_v4().to_string();
    if !req.auth_verified || req.actor.trim().is_empty() {
        return Err(MutationPolicyError::AuthenticationRequired(
            "verified actor identity required before evaluating policy".into(),
        ));
    }

    if FORBIDDEN_UNTRUSTED_CAPABILITIES.contains(&req.capability)
        || FORBIDDEN_UNTRUSTED_CAPABILITIES.contains(&req.action)
    {
        let _ = write_audit_event(
            conn,
            &correlation_id,
            req.actor,
            req.project_name_or_id.unwrap_or("global"),
            req.action,
            req.capability,
            ActionRiskLevel::HighImpact,
            1,
            "deny",
            req.approval_id,
            req.target,
            req.idempotency_key,
            "untrusted shell/root capability forbidden",
        );
        return Err(MutationPolicyError::Denied {
            action: req.action.into(),
            mode: "fail_closed".into(),
            reason: "unrestricted shell or root capability is forbidden".into(),
        });
    }

    let proj = match req.project_name_or_id {
        Some(target) => get_project_for_actor(conn, req.actor, target),
        None => get_active_project_for_actor(conn, req.actor),
    }
    .map_err(|e| {
        let _ = write_audit_event(
            conn,
            &correlation_id,
            req.actor,
            req.project_name_or_id.unwrap_or("none"),
            req.action,
            req.capability,
            req.risk_level,
            1,
            "deny",
            req.approval_id,
            req.target,
            req.idempotency_key,
            &e.to_string(),
        );
        MutationPolicyError::ProjectUnavailable(
            req.project_name_or_id.unwrap_or("active").into(),
            e.to_string(),
        )
    })?
    .ok_or_else(|| {
        let _ = write_audit_event(
            conn,
            &correlation_id,
            req.actor,
            "none",
            req.action,
            req.capability,
            req.risk_level,
            1,
            "deny",
            req.approval_id,
            req.target,
            req.idempotency_key,
            "active project required for project-scoped mutation",
        );
        MutationPolicyError::ProjectUnavailable(
            req.project_name_or_id.unwrap_or("active").into(),
            "no active authorized project".into(),
        )
    })?;

    if let Some(idem_key) = req.idempotency_key {
        let existing: Option<(String, String, String, String)> = conn
            .query_row(
                "SELECT principal_id, project_id, capability, outcome_json
                 FROM mutation_idempotency WHERE idempotency_key = ?1",
                params![idem_key],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        if let Some((prev_actor, prev_pid, prev_cap, prev_json)) = existing {
            if prev_actor != req.actor || prev_pid != proj.project_id || prev_cap != req.capability
            {
                return Err(MutationPolicyError::IdempotencyConflict(
                    idem_key.into(),
                    "idempotency_key already claimed for a different actor/project/capability"
                        .into(),
                ));
            }
            let mut prev: MutationDecisionOutcome = serde_json::from_str(&prev_json)?;
            prev.idempotent_replay = true;
            return Ok(prev);
        }
    }

    let (global_mode, global_active_pid, global_pv) = read_scope_mode(conn, "global")?;
    let (proj_mode, _, proj_pv) = read_scope_mode(conn, &format!("proj:{}", proj.project_id))?;
    let effective_pv = global_pv.max(proj_pv);
    let effective_mode =
        if global_mode == MutationMode::Restricted || proj_mode == MutationMode::Restricted {
            MutationMode::Restricted
        } else if global_mode == MutationMode::Mutation
            && proj_mode == MutationMode::Mutation
            && global_active_pid.as_deref() == Some(&proj.project_id)
        {
            MutationMode::Mutation
        } else {
            MutationMode::Normal
        };

    if req.risk_level == ActionRiskLevel::ReadOnly && effective_mode != MutationMode::Restricted {
        let audit_id = write_audit_event(
            conn,
            &correlation_id,
            req.actor,
            &proj.project_id,
            req.action,
            req.capability,
            req.risk_level,
            effective_pv,
            "allow",
            req.approval_id,
            req.target,
            req.idempotency_key,
            req.detail_for_audit,
        )?;
        return Ok(MutationDecisionOutcome {
            allowed: true,
            idempotent_replay: false,
            correlation_id,
            effective_mode,
            project_id: proj.project_id,
            policy_version: effective_pv,
            decision: "allow".into(),
            audit_event_id: audit_id,
        });
    }

    if effective_mode != MutationMode::Mutation {
        let _ = write_audit_event(
            conn,
            &correlation_id,
            req.actor,
            &proj.project_id,
            req.action,
            req.capability,
            req.risk_level,
            effective_pv,
            "deny",
            req.approval_id,
            req.target,
            req.idempotency_key,
            &format!(
                "effective mode `{}` denies mutation",
                effective_mode.as_str()
            ),
        );
        return Err(MutationPolicyError::Denied {
            action: req.action.into(),
            mode: effective_mode.as_str().into(),
            reason: format!(
                "mutations require active mutation mode for project `{}`",
                proj.name
            ),
        });
    }

    if proj.caller_role == Some(ProjectRole::Viewer) {
        let _ = write_audit_event(
            conn,
            &correlation_id,
            req.actor,
            &proj.project_id,
            req.action,
            req.capability,
            req.risk_level,
            effective_pv,
            "deny",
            req.approval_id,
            req.target,
            req.idempotency_key,
            "viewer role denied mutation",
        );
        return Err(MutationPolicyError::Denied {
            action: req.action.into(),
            mode: effective_mode.as_str().into(),
            reason: "viewer role cannot perform mutations".into(),
        });
    }

    let now_ts = Timestamp::now();
    let now_str = now_ts.to_string();
    let grants = list_grants_for_principal(conn, req.actor, &proj.project_id)?;
    let matching_grant = grants.into_iter().find(|g| {
        g.capability == req.capability
            && g.policy_version == effective_pv
            && g.max_risk >= req.risk_level
            && g.expires_at
                .as_deref()
                .and_then(|s| s.parse::<Timestamp>().ok())
                .is_none_or(|exp| now_ts < exp)
    });

    let Some(grant) = matching_grant else {
        let _ = write_audit_event(
            conn,
            &correlation_id,
            req.actor,
            &proj.project_id,
            req.action,
            req.capability,
            req.risk_level,
            effective_pv,
            "deny",
            req.approval_id,
            req.target,
            req.idempotency_key,
            "missing, revoked, expired, version-stale, or risk-insufficient grant",
        );
        return Err(MutationPolicyError::Denied {
            action: req.action.into(),
            mode: effective_mode.as_str().into(),
            reason: format!(
                "actor `{}` lacks matching grant for `{}` (risk `{}`, policy_v={effective_pv})",
                req.actor,
                req.capability,
                req.risk_level.as_str()
            ),
        });
    };

    if grant.quota_remaining == 0 {
        let _ = write_audit_event(
            conn,
            &correlation_id,
            req.actor,
            &proj.project_id,
            req.action,
            req.capability,
            req.risk_level,
            effective_pv,
            "deny",
            req.approval_id,
            req.target,
            req.idempotency_key,
            "grant quota exhausted",
        );
        return Err(MutationPolicyError::QuotaExhausted(req.capability.into()));
    }

    let tx = conn.unchecked_transaction()?;

    if req.risk_level == ActionRiskLevel::HighImpact {
        let apr_id = req.approval_id.ok_or_else(|| {
            MutationPolicyError::ApprovalRequired(
                req.action.into(),
                "high_impact actions require explicit single-use approval_id".into(),
            )
        })?;
        type ApprovalDbRow = (String, String, String, String, i64, String, Option<String>);
        let apr_row: Option<ApprovalDbRow> = tx
            .query_row(
                "SELECT principal_id, project_id, capability, target_resource,
                        strong_auth_verified, expires_at, consumed_at
                 FROM mutation_approvals WHERE approval_id = ?1",
                params![apr_id],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                    ))
                },
            )
            .optional()?;
        let Some((ap_actor, ap_pid, ap_cap, ap_target, strong, exp_s, consumed)) = apr_row else {
            return Err(MutationPolicyError::ApprovalRequired(
                req.action.into(),
                format!("unknown approval_id `{apr_id}`"),
            ));
        };
        if consumed.is_some()
            || strong == 0
            || ap_actor != req.actor
            || ap_pid != proj.project_id
            || ap_cap != req.capability
            || ap_target != req.target
        {
            return Err(MutationPolicyError::ApprovalRequired(
                req.action.into(),
                format!("approval `{apr_id}` mismatched, consumed, or lacks strong auth"),
            ));
        }
        let exp: Timestamp = exp_s.parse().map_err(|_| {
            MutationPolicyError::ApprovalRequired(req.action.into(), "bad expires_at".into())
        })?;
        if now_ts >= exp {
            return Err(MutationPolicyError::ApprovalRequired(
                req.action.into(),
                format!("approval `{apr_id}` expired"),
            ));
        }
        tx.execute(
            "UPDATE mutation_approvals SET consumed_at = ?2 WHERE approval_id = ?1",
            params![apr_id, now_str],
        )?;
    }

    tx.execute(
        "UPDATE mutation_grants SET quota_remaining = quota_remaining - 1 WHERE grant_id = ?1",
        params![grant.grant_id],
    )?;

    let audit_id = write_audit_event(
        &tx,
        &correlation_id,
        req.actor,
        &proj.project_id,
        req.action,
        req.capability,
        req.risk_level,
        effective_pv,
        "allow",
        req.approval_id,
        req.target,
        req.idempotency_key,
        req.detail_for_audit,
    )?;

    let outcome = MutationDecisionOutcome {
        allowed: true,
        idempotent_replay: false,
        correlation_id,
        effective_mode,
        project_id: proj.project_id.clone(),
        policy_version: effective_pv,
        decision: "allow".into(),
        audit_event_id: audit_id,
    };

    if let Some(idem_key) = req.idempotency_key {
        tx.execute(
            "INSERT INTO mutation_idempotency (idempotency_key, principal_id, project_id, capability, decision, outcome_json, created_at)
             VALUES (?1, ?2, ?3, ?4, 'allow', ?5, ?6)",
            params![
                idem_key,
                req.actor,
                proj.project_id,
                req.capability,
                serde_json::to_string(&outcome)?,
                now_str,
            ],
        )?;
    }

    tx.commit()?;
    Ok(outcome)
}

pub fn list_mutation_audit_events(
    conn: &Connection,
    project_id: Option<&str>,
    limit: usize,
) -> Result<Vec<MutationAuditRecord>, MutationPolicyError> {
    let cap = i64::try_from(limit.clamp(1, 500)).unwrap_or(500);
    let mapper = |r: &rusqlite::Row<'_>| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, String>(5)?,
            r.get::<_, String>(6)?,
            r.get::<_, i64>(7)?,
            r.get::<_, String>(8)?,
            r.get::<_, Option<String>>(9)?,
            r.get::<_, String>(10)?,
            r.get::<_, Option<String>>(11)?,
            r.get::<_, String>(12)?,
            r.get::<_, String>(13)?,
        ))
    };

    let rows = match project_id {
        Some(pid) => {
            let mut stmt = conn.prepare(
                "SELECT event_id, correlation_id, actor, project_id, requested_action, capability,
                        risk_level, policy_version, decision, approval_id, target, idempotency_key, outcome, created_at
                 FROM mutation_audit_events WHERE project_id = ?1 ORDER BY event_id DESC LIMIT ?2",
            )?;
            let r = stmt
                .query_map(params![pid, cap], mapper)?
                .collect::<Result<Vec<_>, _>>()?;
            r
        }
        None => {
            let mut stmt = conn.prepare(
                "SELECT event_id, correlation_id, actor, project_id, requested_action, capability,
                        risk_level, policy_version, decision, approval_id, target, idempotency_key, outcome, created_at
                 FROM mutation_audit_events ORDER BY event_id DESC LIMIT ?1",
            )?;
            let r = stmt
                .query_map(params![cap], mapper)?
                .collect::<Result<Vec<_>, _>>()?;
            r
        }
    };

    let mut out = Vec::with_capacity(rows.len());
    for (eid, cid, actor, pid, act, cap_s, risk_s, pv, dec, apr, tgt, idem, outcome, created) in
        rows
    {
        out.push(MutationAuditRecord {
            event_id: eid,
            correlation_id: cid,
            actor,
            project_id: pid,
            requested_action: act,
            capability: cap_s,
            risk_level: ActionRiskLevel::parse(&risk_s)?,
            policy_version: pv.max(1) as u64,
            decision: dec,
            approval_id: apr,
            target: tgt,
            idempotency_key: idem,
            outcome,
            created_at: created,
        });
    }
    Ok(out)
}
