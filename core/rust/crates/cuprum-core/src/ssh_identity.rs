//! M6 — Immutable Cuprum Identities, Host-Verified SSH User Mapping & Remote Sessions.
//!
//! Security & separation model (`docs/architecture/ssh-identity-sessions.md`):
//! - Immutable `cuprum_user_id` paired with unique `username` authenticated via a trusted local
//!   mechanism — `--user <username>` selects an authorized mapping ONLY and NEVER bypasses auth.
//! - Rejects arbitrary root mappings (`remote_os_user == "root"`), username-derived secrets,
//!   cross-user shared credentials, and unsafe SSH option injection (`-oProxyCommand=`, metacharacters).
//! - Strict pinned host-key trust (`HostKeyTrustPolicy::StrictPinned`): mismatched or missing host
//!   keys fail closed and emit an auditable security event; silent TOFU is forbidden.
//! - Preserves local UDS IPC strictly locally; remote sessions carry `remote_protocol_version = "cuprum-ssh-v1"`
//!   and `connectivity_mode = "ssh_interactive_session"` (distinct from OpenPBS allocations).

use crate::graph_context::{
    FactKind, GraphContextBackend, GraphEntityKind, SqliteGraphContextStore, UpsertGraphNodeInput,
};
use crate::projects::get_project_for_actor;
use jiff::Timestamp;
use rusqlite::{params, Connection, OptionalExtension};
use security_manager::redact_secrets;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

pub const REMOTE_SSH_PROTOCOL_VERSION: &str = "cuprum-ssh-v1";
pub const SSH_CONNECTIVITY_MODE: &str = "ssh_interactive_session";

#[derive(Debug, Error)]
pub enum SshIdentityError {
    #[error("SQLite error in SSH identity engine: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("JSON error in SSH identity engine: {0}")]
    Json(#[from] serde_json::Error),
    #[error("SSH access denied: {0}")]
    AccessDenied(String),
    #[error("SSH host-key verification failed for `{profile}`: expected `{expected}`, got `{presented}`")]
    HostKeyMismatch {
        profile: String,
        expected: String,
        presented: String,
    },
    #[error("invalid SSH identity, mapping, or option input: {0}")]
    InvalidInput(String),
    #[error("SSH quota or session lifecycle error: {0}")]
    SessionState(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SshCredentialMode {
    SshAgent,
    ShortLivedCert,
    DelegatedCredential,
}

impl SshCredentialMode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SshAgent => "ssh_agent",
            Self::ShortLivedCert => "short_lived_cert",
            Self::DelegatedCredential => "delegated_credential",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, SshIdentityError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "ssh_agent" | "agent" => Ok(Self::SshAgent),
            "short_lived_cert" | "cert" => Ok(Self::ShortLivedCert),
            "delegated_credential" | "delegated" => Ok(Self::DelegatedCredential),
            other => Err(SshIdentityError::InvalidInput(format!(
                "unsupported credential_mode `{other}`"
            ))),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CuprumIdentityRecord {
    pub cuprum_user_id: String,
    pub username: String,
    pub os_actor_id: String,
    pub auth_source: String,
    pub status: String,
    pub expires_at: Option<String>,
    pub revoked_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SshHostProfileRecord {
    pub profile_name: String,
    pub hostname: String,
    pub port: u16,
    pub pinned_host_key_sha256: String,
    pub trust_policy: String,
    pub allowed_capabilities: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SshUserMappingRecord {
    pub mapping_id: String,
    pub cuprum_user_id: String,
    pub profile_name: String,
    pub remote_os_user: String,
    pub credential_mode: SshCredentialMode,
    pub credential_ref: String,
    pub quota_max_sessions: u32,
    pub expires_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SshRemoteSessionRecord {
    pub session_id: String,
    pub cuprum_user_id: String,
    pub project_id: Option<String>,
    pub profile_name: String,
    pub remote_os_user: String,
    pub remote_workdir: String,
    pub credential_ref: String,
    pub audit_correlation_id: String,
    pub remote_protocol_version: String,
    pub connectivity_mode: String,
    pub state: String,
    pub expires_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SshAuditEventRecord {
    pub event_id: i64,
    pub correlation_id: String,
    pub cuprum_user_id: String,
    pub project_id: String,
    pub profile_name: String,
    pub event_kind: String,
    pub outcome: String,
    pub detail: String,
    pub created_at: String,
}

pub fn validate_safe_ssh_token(label: &str, value: &str) -> Result<(), SshIdentityError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(SshIdentityError::InvalidInput(format!(
            "{label} cannot be empty"
        )));
    }
    if trimmed.starts_with('-')
        || trimmed.chars().any(|c| {
            matches!(
                c,
                ';' | '|' | '&' | '$' | '`' | '>' | '<' | '\n' | '\r' | '\0' | ' '
            )
        })
    {
        return Err(SshIdentityError::InvalidInput(format!(
            "{label} contains forbidden option prefix or shell metacharacters"
        )));
    }
    Ok(())
}

pub fn validate_safe_remote_workdir(path: &str) -> Result<(), SshIdentityError> {
    let t = path.trim();
    if t.is_empty()
        || !t.starts_with('/')
        || t.contains("..")
        || t.chars()
            .any(|c| matches!(c, ';' | '|' | '&' | '$' | '`' | '\n' | '\0'))
    {
        return Err(SshIdentityError::InvalidInput(
            "remote_workdir must be a normalized absolute Linux path without traversal or metacharacters"
                .into(),
        ));
    }
    Ok(())
}

struct SshAuditEntry<'a> {
    corr: &'a str,
    cuprum_user_id: &'a str,
    project_id: &'a str,
    profile_name: &'a str,
    event_kind: &'a str,
    outcome: &'a str,
    detail: &'a str,
}

fn write_ssh_audit(conn: &Connection, entry: &SshAuditEntry<'_>) -> Result<(), SshIdentityError> {
    let now = Timestamp::now().to_string();
    conn.execute(
        "INSERT INTO ssh_audit_events (correlation_id, cuprum_user_id, project_id, profile_name, event_kind, outcome, detail, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            entry.corr,
            entry.cuprum_user_id,
            entry.project_id,
            entry.profile_name,
            entry.event_kind,
            entry.outcome,
            redact_secrets(entry.detail),
            now,
        ],
    )?;
    Ok(())
}

pub fn register_cuprum_identity(
    conn: &Connection,
    username: &str,
    os_actor_id: &str,
    auth_source: &str,
    expires_at: Option<&str>,
) -> Result<CuprumIdentityRecord, SshIdentityError> {
    validate_safe_ssh_token("username", username)?;
    if os_actor_id.trim().is_empty() || auth_source.trim().is_empty() {
        return Err(SshIdentityError::InvalidInput(
            "os_actor_id and auth_source are required".into(),
        ));
    }
    let user_id = format!("cuid_{}", Uuid::new_v4().simple());
    let now = Timestamp::now().to_string();
    conn.execute(
        "INSERT INTO cuprum_identities (cuprum_user_id, username, os_actor_id, auth_source, status, expires_at, revoked_at, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, 'active', ?5, NULL, ?6, ?6)",
        params![user_id, username.trim(), os_actor_id, auth_source, expires_at, now],
    )
    .map_err(|e| SshIdentityError::InvalidInput(format!("identity conflict or SQLite error: {e}")))?;

    Ok(CuprumIdentityRecord {
        cuprum_user_id: user_id,
        username: username.trim().into(),
        os_actor_id: os_actor_id.into(),
        auth_source: auth_source.into(),
        status: "active".into(),
        expires_at: expires_at.map(ToString::to_string),
        revoked_at: None,
    })
}

pub fn revoke_cuprum_identity(
    conn: &Connection,
    username_or_id: &str,
) -> Result<(), SshIdentityError> {
    let now = Timestamp::now().to_string();
    let updated = conn.execute(
        "UPDATE cuprum_identities SET status = 'revoked', revoked_at = ?2, updated_at = ?2
         WHERE cuprum_user_id = ?1 OR username = ?1",
        params![username_or_id, now],
    )?;
    if updated == 0 {
        return Err(SshIdentityError::AccessDenied(format!(
            "identity `{username_or_id}` not found"
        )));
    }
    Ok(())
}

pub fn register_ssh_host_profile(
    conn: &Connection,
    profile_name: &str,
    hostname: &str,
    port: u16,
    pinned_host_key_sha256: &str,
    allowed_capabilities: Vec<String>,
) -> Result<SshHostProfileRecord, SshIdentityError> {
    validate_safe_ssh_token("profile_name", profile_name)?;
    validate_safe_ssh_token("hostname", hostname)?;
    if !pinned_host_key_sha256.starts_with("SHA256:") || pinned_host_key_sha256.len() < 16 {
        return Err(SshIdentityError::InvalidInput(
            "pinned_host_key_sha256 must be a `SHA256:...` fingerprint (silent TOFU forbidden)"
                .into(),
        ));
    }
    let now = Timestamp::now().to_string();
    let caps_json = serde_json::to_string(&allowed_capabilities)?;
    conn.execute(
        "INSERT INTO ssh_host_profiles (profile_name, hostname, port, pinned_host_key_sha256, trust_policy, allowed_capabilities_json, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, 'strict_pinned', ?5, ?6, ?6)
         ON CONFLICT(profile_name) DO UPDATE SET
            hostname = excluded.hostname,
            port = excluded.port,
            pinned_host_key_sha256 = excluded.pinned_host_key_sha256,
            allowed_capabilities_json = excluded.allowed_capabilities_json,
            updated_at = excluded.updated_at",
        params![
            profile_name,
            hostname,
            i64::from(port.max(1)),
            pinned_host_key_sha256,
            caps_json,
            now
        ],
    )?;
    Ok(SshHostProfileRecord {
        profile_name: profile_name.into(),
        hostname: hostname.into(),
        port: port.max(1),
        pinned_host_key_sha256: pinned_host_key_sha256.into(),
        trust_policy: "strict_pinned".into(),
        allowed_capabilities,
    })
}

#[derive(Debug, Clone)]
pub struct SshUserMappingInput<'a> {
    pub username_or_id: &'a str,
    pub profile_name: &'a str,
    pub remote_os_user: &'a str,
    pub credential_mode: SshCredentialMode,
    pub credential_ref: &'a str,
    pub quota_max_sessions: u32,
    pub expires_at: Option<&'a str>,
}

pub fn set_ssh_user_mapping(
    conn: &Connection,
    input: &SshUserMappingInput<'_>,
) -> Result<SshUserMappingRecord, SshIdentityError> {
    validate_safe_ssh_token("profile_name", input.profile_name)?;
    validate_safe_ssh_token("remote_os_user", input.remote_os_user)?;
    if input.remote_os_user.eq_ignore_ascii_case("root") {
        return Err(SshIdentityError::AccessDenied(
            "mapping directly to `root` is forbidden".into(),
        ));
    }
    if input.credential_ref.trim().is_empty()
        || input
            .credential_ref
            .eq_ignore_ascii_case(input.username_or_id)
    {
        return Err(SshIdentityError::InvalidInput(
            "credential_ref must reference an agent key/cert and never equal username".into(),
        ));
    }

    let ident = resolve_active_identity(conn, input.username_or_id, None)?;
    // Prevent shared cluster credential across distinct Cuprum users
    let shared_owner: Option<String> = conn
        .query_row(
            "SELECT cuprum_user_id FROM ssh_user_mappings
             WHERE profile_name = ?1 AND remote_os_user = ?2 AND cuprum_user_id != ?3 AND revoked_at IS NULL",
            params![input.profile_name, input.remote_os_user, ident.cuprum_user_id],
            |r| r.get(0),
        )
        .optional()?;
    if shared_owner.is_some() {
        return Err(SshIdentityError::AccessDenied(
            "sharing one remote cluster OS account/credential across distinct Cuprum users is forbidden"
                .into(),
        ));
    }

    let map_id = format!("sshm_{}", Uuid::new_v4().simple());
    let now = Timestamp::now().to_string();
    conn.execute(
        "INSERT INTO ssh_user_mappings (
            mapping_id, cuprum_user_id, profile_name, remote_os_user, credential_mode,
            credential_ref, quota_max_sessions, revoked_at, expires_at, created_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, ?8, ?9)",
        params![
            map_id,
            ident.cuprum_user_id,
            input.profile_name,
            input.remote_os_user,
            input.credential_mode.as_str(),
            input.credential_ref,
            i64::from(input.quota_max_sessions.clamp(1, 32)),
            input.expires_at,
            now,
        ],
    )?;

    Ok(SshUserMappingRecord {
        mapping_id: map_id,
        cuprum_user_id: ident.cuprum_user_id,
        profile_name: input.profile_name.into(),
        remote_os_user: input.remote_os_user.into(),
        credential_mode: input.credential_mode,
        credential_ref: input.credential_ref.into(),
        quota_max_sessions: input.quota_max_sessions.clamp(1, 32),
        expires_at: input.expires_at.map(ToString::to_string),
    })
}

fn resolve_active_identity(
    conn: &Connection,
    username_or_id: &str,
    caller_os_actor: Option<&str>,
) -> Result<CuprumIdentityRecord, SshIdentityError> {
    let row: Option<CuprumIdentityRecord> = conn
        .query_row(
            "SELECT cuprum_user_id, username, os_actor_id, auth_source, status, expires_at, revoked_at
             FROM cuprum_identities WHERE cuprum_user_id = ?1 OR username = ?1",
            params![username_or_id],
            |r| {
                Ok(CuprumIdentityRecord {
                    cuprum_user_id: r.get(0)?,
                    username: r.get(1)?,
                    os_actor_id: r.get(2)?,
                    auth_source: r.get(3)?,
                    status: r.get(4)?,
                    expires_at: r.get(5)?,
                    revoked_at: r.get(6)?,
                })
            },
        )
        .optional()?;
    let Some(ident) = row else {
        return Err(SshIdentityError::AccessDenied(format!(
            "unknown Cuprum identity `{username_or_id}`"
        )));
    };
    if ident.revoked_at.is_some() || ident.status != "active" {
        return Err(SshIdentityError::AccessDenied(format!(
            "Cuprum identity `{}` is revoked or inactive",
            ident.username
        )));
    }
    if let Some(caller) = caller_os_actor {
        if ident.os_actor_id != caller {
            return Err(SshIdentityError::AccessDenied(format!(
                "caller OS actor `{caller}` is not authorized to impersonate `{}`",
                ident.username
            )));
        }
    }
    let now = Timestamp::now().to_string();
    if let Some(ref exp) = ident.expires_at {
        if !exp.trim().is_empty() && exp.as_str() <= now.as_str() {
            return Err(SshIdentityError::AccessDenied(format!(
                "Cuprum identity `{}` has expired",
                ident.username
            )));
        }
    }
    Ok(ident)
}

pub struct OpenSshSessionInput<'a> {
    pub caller_os_actor: &'a str,
    pub selected_username: Option<&'a str>,
    pub project_name_or_id: Option<&'a str>,
    pub profile_name: &'a str,
    pub presented_host_key_sha256: &'a str,
    pub remote_workdir: &'a str,
    pub session_expires_at: Option<&'a str>,
}

pub fn open_ssh_session(
    conn: &Connection,
    input: &OpenSshSessionInput<'_>,
) -> Result<SshRemoteSessionRecord, SshIdentityError> {
    validate_safe_ssh_token("profile_name", input.profile_name)?;
    validate_safe_remote_workdir(input.remote_workdir)?;

    let ident = match input.selected_username {
        Some(uname) => resolve_active_identity(conn, uname, Some(input.caller_os_actor))?,
        None => {
            let found_id: Option<String> = conn
                .query_row(
                    "SELECT cuprum_user_id FROM cuprum_identities WHERE os_actor_id = ?1 AND status = 'active' AND revoked_at IS NULL LIMIT 1",
                    params![input.caller_os_actor],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(cid) = found_id else {
                return Err(SshIdentityError::AccessDenied(format!(
                    "no active Cuprum identity bound to OS actor `{}`",
                    input.caller_os_actor
                )));
            };
            resolve_active_identity(conn, &cid, Some(input.caller_os_actor))?
        }
    };

    let project_id = match input.project_name_or_id {
        Some(p) => {
            let rec = get_project_for_actor(conn, input.caller_os_actor, p)
                .map_err(|e| SshIdentityError::AccessDenied(e.to_string()))?
                .ok_or_else(|| {
                    SshIdentityError::AccessDenied(format!("project `{p}` not accessible"))
                })?;
            Some(rec.project_id)
        }
        None => None,
    };
    let proj_audit = project_id.as_deref().unwrap_or("global");
    let corr = format!("sshc_{}", Uuid::new_v4().simple());

    // Strict pinned host-key verification
    let expected_fp: Option<String> = conn
        .query_row(
            "SELECT pinned_host_key_sha256 FROM ssh_host_profiles WHERE profile_name = ?1",
            params![input.profile_name],
            |r| r.get(0),
        )
        .optional()?;
    let Some(expected) = expected_fp else {
        let _ = write_ssh_audit(
            conn,
            &SshAuditEntry {
                corr: &corr,
                cuprum_user_id: &ident.cuprum_user_id,
                project_id: proj_audit,
                profile_name: input.profile_name,
                event_kind: "ssh_host_key_check",
                outcome: "deny",
                detail: "host profile not in pinned allowlist",
            },
        );
        return Err(SshIdentityError::AccessDenied(format!(
            "host profile `{}` is not registered in allowlist",
            input.profile_name
        )));
    };
    if expected != input.presented_host_key_sha256 {
        let _ = write_ssh_audit(
            conn,
            &SshAuditEntry {
                corr: &corr,
                cuprum_user_id: &ident.cuprum_user_id,
                project_id: proj_audit,
                profile_name: input.profile_name,
                event_kind: "ssh_host_key_mismatch",
                outcome: "deny",
                detail: "presented host key failed pinned fingerprint verification",
            },
        );
        return Err(SshIdentityError::HostKeyMismatch {
            profile: input.profile_name.into(),
            expected,
            presented: input.presented_host_key_sha256.into(),
        });
    }

    let now = Timestamp::now().to_string();
    let mapping_row: Option<(String, String, i64, Option<String>)> = conn
        .query_row(
            "SELECT remote_os_user, credential_ref, quota_max_sessions, expires_at
             FROM ssh_user_mappings
             WHERE cuprum_user_id = ?1 AND profile_name = ?2 AND revoked_at IS NULL
             ORDER BY created_at DESC LIMIT 1",
            params![ident.cuprum_user_id, input.profile_name],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let Some((remote_os_user, cred_ref, quota_max, map_exp)) = mapping_row else {
        let _ = write_ssh_audit(
            conn,
            &SshAuditEntry {
                corr: &corr,
                cuprum_user_id: &ident.cuprum_user_id,
                project_id: proj_audit,
                profile_name: input.profile_name,
                event_kind: "ssh_mapping_missing",
                outcome: "deny",
                detail: "no authorized user mapping for profile",
            },
        );
        return Err(SshIdentityError::AccessDenied(format!(
            "user `{}` lacks SSH mapping to profile `{}`",
            ident.username, input.profile_name
        )));
    };
    if let Some(ref exp) = map_exp {
        if !exp.trim().is_empty() && exp.as_str() <= now.as_str() {
            return Err(SshIdentityError::AccessDenied(
                "SSH user mapping/certificate has expired".into(),
            ));
        }
    }

    let live_count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM ssh_remote_sessions
         WHERE cuprum_user_id = ?1 AND profile_name = ?2 AND state IN ('active', 'attached', 'detached')
           AND (expires_at IS NULL OR expires_at > ?3)",
        params![ident.cuprum_user_id, input.profile_name, now],
        |r| r.get(0),
    )?;
    if live_count >= quota_max {
        return Err(SshIdentityError::SessionState(format!(
            "session quota reached ({live_count}/{quota_max})"
        )));
    }

    let session_id = format!("sshs_{}", Uuid::new_v4().simple());
    conn.execute(
        "INSERT INTO ssh_remote_sessions (
            session_id, cuprum_user_id, project_id, profile_name, remote_os_user,
            remote_workdir, credential_ref, audit_correlation_id, remote_protocol_version,
            connectivity_mode, state, expires_at, created_at, updated_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 'active', ?11, ?12, ?12)",
        params![
            session_id,
            ident.cuprum_user_id,
            project_id,
            input.profile_name,
            remote_os_user,
            input.remote_workdir,
            cred_ref,
            corr,
            REMOTE_SSH_PROTOCOL_VERSION,
            SSH_CONNECTIVITY_MODE,
            input.session_expires_at,
            now,
        ],
    )?;

    let detail = format!(
        "opened session {session_id} for `{remote_os_user}` at `{}`",
        input.remote_workdir
    );
    write_ssh_audit(
        conn,
        &SshAuditEntry {
            corr: &corr,
            cuprum_user_id: &ident.cuprum_user_id,
            project_id: proj_audit,
            profile_name: input.profile_name,
            event_kind: "ssh_session_opened",
            outcome: "allow",
            detail: &detail,
        },
    )?;

    if let Some(ref pid) = project_id {
        let gstore = SqliteGraphContextStore::new(conn);
        let _ = gstore.upsert_node(
            input.caller_os_actor,
            pid,
            &UpsertGraphNodeInput {
                entity_kind: GraphEntityKind::Event,
                external_key: &session_id,
                label: &format!("SSH session {} -> {}", ident.username, input.profile_name),
                fact_kind: FactKind::Observed,
                provenance_source: "ssh_identity",
                provenance_record_id: &corr,
                confidence: 1.0,
                properties: serde_json::json!({
                    "cuprum_user_id": ident.cuprum_user_id,
                    "connectivity_mode": SSH_CONNECTIVITY_MODE,
                    "remote_protocol_version": REMOTE_SSH_PROTOCOL_VERSION,
                }),
                expires_at: input.session_expires_at,
            },
        );
    }

    get_ssh_session(conn, input.caller_os_actor, &session_id)
}

pub fn get_ssh_session(
    conn: &Connection,
    caller_os_actor: &str,
    session_id: &str,
) -> Result<SshRemoteSessionRecord, SshIdentityError> {
    conn.query_row(
        "SELECT s.session_id, s.cuprum_user_id, s.project_id, s.profile_name, s.remote_os_user,
                s.remote_workdir, s.credential_ref, s.audit_correlation_id, s.remote_protocol_version,
                s.connectivity_mode, s.state, s.expires_at, s.created_at, s.updated_at
         FROM ssh_remote_sessions s
         JOIN cuprum_identities i ON i.cuprum_user_id = s.cuprum_user_id
         WHERE s.session_id = ?1 AND i.os_actor_id = ?2",
        params![session_id, caller_os_actor],
        |r| {
            Ok(SshRemoteSessionRecord {
                session_id: r.get(0)?,
                cuprum_user_id: r.get(1)?,
                project_id: r.get(2)?,
                profile_name: r.get(3)?,
                remote_os_user: r.get(4)?,
                remote_workdir: r.get(5)?,
                credential_ref: r.get(6)?,
                audit_correlation_id: r.get(7)?,
                remote_protocol_version: r.get(8)?,
                connectivity_mode: r.get(9)?,
                state: r.get(10)?,
                expires_at: r.get(11)?,
                created_at: r.get(12)?,
                updated_at: r.get(13)?,
            })
        },
    )
    .optional()?
    .ok_or_else(|| {
        SshIdentityError::AccessDenied(format!(
            "SSH session `{session_id}` not found for caller"
        ))
    })
}

pub fn transition_ssh_session(
    conn: &Connection,
    caller_os_actor: &str,
    session_id: &str,
    target_state: &str,
) -> Result<SshRemoteSessionRecord, SshIdentityError> {
    if !matches!(target_state, "attached" | "detached" | "terminated") {
        return Err(SshIdentityError::InvalidInput(format!(
            "unsupported target_state `{target_state}`"
        )));
    }
    let cur = get_ssh_session(conn, caller_os_actor, session_id)?;
    if cur.state == "terminated" || cur.state == "expired" {
        return Err(SshIdentityError::SessionState(format!(
            "cannot transition `{}` session",
            cur.state
        )));
    }
    let now = Timestamp::now().to_string();
    conn.execute(
        "UPDATE ssh_remote_sessions SET state = ?2, updated_at = ?3 WHERE session_id = ?1",
        params![session_id, target_state, now],
    )?;
    let event_kind = format!("ssh_session_{target_state}");
    let detail = format!("session {session_id} -> {target_state}");
    write_ssh_audit(
        conn,
        &SshAuditEntry {
            corr: &cur.audit_correlation_id,
            cuprum_user_id: &cur.cuprum_user_id,
            project_id: cur.project_id.as_deref().unwrap_or("global"),
            profile_name: &cur.profile_name,
            event_kind: &event_kind,
            outcome: "allow",
            detail: &detail,
        },
    )?;
    get_ssh_session(conn, caller_os_actor, session_id)
}

pub fn cleanup_expired_ssh_sessions(conn: &Connection) -> Result<u64, SshIdentityError> {
    let now = Timestamp::now().to_string();
    let updated = conn.execute(
        "UPDATE ssh_remote_sessions SET state = 'expired', updated_at = ?1
         WHERE state IN ('active', 'attached', 'detached') AND expires_at IS NOT NULL AND expires_at <= ?1",
        params![now],
    )?;
    Ok(u64::try_from(updated).unwrap_or(0))
}

pub fn list_ssh_audit_events(
    conn: &Connection,
    cuprum_user_id: Option<&str>,
    limit: usize,
) -> Result<Vec<SshAuditEventRecord>, SshIdentityError> {
    let cap = i64::try_from(limit.clamp(1, 200)).unwrap_or(200);
    let mut stmt = conn.prepare(
        "SELECT event_id, correlation_id, cuprum_user_id, project_id, profile_name, event_kind, outcome, detail, created_at
         FROM ssh_audit_events
         WHERE (?1 IS NULL OR cuprum_user_id = ?1)
         ORDER BY event_id DESC LIMIT ?2",
    )?;
    let rows = stmt
        .query_map(params![cuprum_user_id, cap], |r| {
            Ok(SshAuditEventRecord {
                event_id: r.get(0)?,
                correlation_id: r.get(1)?,
                cuprum_user_id: r.get(2)?,
                project_id: r.get(3)?,
                profile_name: r.get(4)?,
                event_kind: r.get(5)?,
                outcome: r.get(6)?,
                detail: r.get(7)?,
                created_at: r.get(8)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}
