//! Persistent SQLite session tracking, activity event journal, and reproducibility provenance.

use jiff::{Timestamp, ZonedDateTime};
use rusqlite::{params, Connection, OptionalExtension};
use security_manager::redact_secrets;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error)]
pub enum SessionError {
    #[error("SQLite error in session manager: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("JSON error in session manager: {0}")]
    Json(#[from] serde_json::Error),
    #[error("session `{0}` not found")]
    NotFound(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionRecord {
    pub session_id: String,
    pub hostname: String,
    pub debian_release: Option<String>,
    #[serde(default)]
    pub os_release: Option<String>,
    pub architecture: String,
    pub timezone: String,
    pub account_email: Option<String>,
    pub started_at: String,
    pub ended_at: Option<String>,
    pub clean_shutdown: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActivityEventRecord {
    pub event_id: i64,
    pub session_id: String,
    pub level: String,
    pub component: String,
    pub event_type: String,
    pub message: String,
    pub payload_json: serde_json::Value,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersistentExecutionProvenance {
    pub job_id: String,
    pub session_id: String,
    #[serde(default)]
    pub os_user_id: String,
    pub tool_id: String,
    pub tool_version: Option<String>,
    pub execution_environment: String,
    pub container_id: Option<String>,
    pub container_image: Option<String>,
    pub image_digest: Option<String>,
    pub podman_version: Option<String>,
    pub dependencies: Vec<String>,
    pub execution_config: serde_json::Value,
    pub hardware: serde_json::Value,
    pub inputs: serde_json::Value,
    pub outputs: serde_json::Value,
    pub exit_code: i32,
    pub completed_at: String,
}

pub fn detect_hostname() -> String {
    if let Ok(h) = std::env::var("HOSTNAME").or_else(|_| std::env::var("COMPUTERNAME")) {
        if !h.trim().is_empty() {
            return h;
        }
    }
    std::fs::read_to_string("/etc/hostname")
        .map(|s| s.trim().to_string())
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "cuprum-workstation".to_string())
}

pub fn start_session(
    conn: &Connection,
    debian_release: Option<&str>,
    account_email: Option<&str>,
) -> Result<SessionRecord, SessionError> {
    start_session_with_os_release(conn, debian_release, debian_release, account_email)
}

pub fn start_session_with_os_release(
    conn: &Connection,
    os_release: Option<&str>,
    debian_release: Option<&str>,
    account_email: Option<&str>,
) -> Result<SessionRecord, SessionError> {
    let sid = Uuid::new_v4().to_string();
    let hostname = detect_hostname();
    let arch = std::env::consts::ARCH.to_string();
    let tz = ZonedDateTime::now().offset().to_string();
    let now = Timestamp::now().to_string();
    let effective_os = os_release.or(debian_release);
    conn.execute(
        "INSERT INTO sessions (session_id, hostname, debian_release, os_release, architecture, timezone, account_email, started_at, ended_at, clean_shutdown) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL, 0)",
        params![sid, hostname, debian_release, effective_os, arch, tz, account_email, now],
    )?;
    Ok(SessionRecord {
        session_id: sid,
        hostname,
        debian_release: debian_release.map(ToString::to_string),
        os_release: effective_os.map(ToString::to_string),
        architecture: arch,
        timezone: tz,
        account_email: account_email.map(ToString::to_string),
        started_at: now,
        ended_at: None,
        clean_shutdown: false,
    })
}

pub fn record_activity_event(
    conn: &Connection,
    session_id: &str,
    level: &str,
    component: &str,
    event_type: &str,
    message: &str,
    payload: &serde_json::Value,
) -> Result<(), SessionError> {
    let sanitized_msg = redact_secrets(message);
    let sanitized_payload = redact_secrets(&serde_json::to_string(payload)?);
    let now = Timestamp::now().to_string();
    conn.execute(
        "INSERT INTO activity_events (session_id, level, component, event_type, message, payload_json, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![session_id, level, component, event_type, sanitized_msg, sanitized_payload, now],
    )?;
    Ok(())
}

pub fn list_session_events(
    conn: &Connection,
    session_id: Option<&str>,
    limit: usize,
) -> Result<Vec<ActivityEventRecord>, SessionError> {
    let safe_limit = limit.min(i64::MAX as usize) as i64;
    let mut out = Vec::new();
    if let Some(sid) = session_id {
        let mut stmt = conn.prepare(
            "SELECT event_id, session_id, level, component, event_type, message, payload_json, created_at FROM activity_events WHERE session_id = ?1 ORDER BY event_id DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![sid, safe_limit], |r| {
            let p_raw: String = r.get(6)?;
            Ok(ActivityEventRecord {
                event_id: r.get(0)?,
                session_id: r.get(1)?,
                level: r.get(2)?,
                component: r.get(3)?,
                event_type: r.get(4)?,
                message: r.get(5)?,
                payload_json: serde_json::from_str(&p_raw).unwrap_or(serde_json::Value::Null),
                created_at: r.get(7)?,
            })
        })?;
        for row in rows {
            out.push(row?);
        }
    } else {
        let mut stmt = conn.prepare(
            "SELECT event_id, session_id, level, component, event_type, message, payload_json, created_at FROM activity_events ORDER BY event_id DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![safe_limit], |r| {
            let p_raw: String = r.get(6)?;
            Ok(ActivityEventRecord {
                event_id: r.get(0)?,
                session_id: r.get(1)?,
                level: r.get(2)?,
                component: r.get(3)?,
                event_type: r.get(4)?,
                message: r.get(5)?,
                payload_json: serde_json::from_str(&p_raw).unwrap_or(serde_json::Value::Null),
                created_at: r.get(7)?,
            })
        })?;
        for row in rows {
            out.push(row?);
        }
    }
    Ok(out)
}

pub fn get_session(
    conn: &Connection,
    session_id: &str,
) -> Result<Option<SessionRecord>, SessionError> {
    conn.query_row(
        "SELECT session_id, hostname, debian_release, COALESCE(os_release, debian_release), architecture, timezone, account_email, started_at, ended_at, clean_shutdown FROM sessions WHERE session_id = ?1",
        params![session_id],
        |r| {
            Ok(SessionRecord {
                session_id: r.get(0)?,
                hostname: r.get(1)?,
                debian_release: r.get(2)?,
                os_release: r.get(3)?,
                architecture: r.get(4)?,
                timezone: r.get(5)?,
                account_email: r.get(6)?,
                started_at: r.get(7)?,
                ended_at: r.get(8)?,
                clean_shutdown: r.get::<_, i64>(9)? != 0,
            })
        },
    )
    .optional()
    .map_err(SessionError::from)
}

pub fn mark_session_clean_shutdown(
    conn: &Connection,
    session_id: &str,
) -> Result<(), SessionError> {
    let now = Timestamp::now().to_string();
    conn.execute(
        "UPDATE sessions SET ended_at = ?2, clean_shutdown = 1 WHERE session_id = ?1",
        params![session_id, now],
    )?;
    Ok(())
}

pub fn save_provenance(
    conn: &Connection,
    prov: &PersistentExecutionProvenance,
) -> Result<(), SessionError> {
    conn.execute(
        "
        INSERT OR REPLACE INTO job_provenance (
            job_id, session_id, os_user_id, tool_id, tool_version, execution_environment,
            container_id, container_image, image_digest, podman_version,
            dependencies_json, execution_config_json, hardware_json,
            inputs_json, outputs_json, exit_code, completed_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)
        ",
        params![
            prov.job_id,
            prov.session_id,
            prov.os_user_id,
            prov.tool_id,
            prov.tool_version,
            prov.execution_environment,
            prov.container_id,
            prov.container_image,
            prov.image_digest,
            prov.podman_version,
            serde_json::to_string(&prov.dependencies)?,
            serde_json::to_string(&prov.execution_config)?,
            serde_json::to_string(&prov.hardware)?,
            serde_json::to_string(&prov.inputs)?,
            serde_json::to_string(&prov.outputs)?,
            prov.exit_code,
            prov.completed_at,
        ],
    )?;
    Ok(())
}

pub fn get_provenance(
    conn: &Connection,
    job_id: &str,
) -> Result<Option<PersistentExecutionProvenance>, SessionError> {
    conn.query_row(
        "SELECT job_id, session_id, os_user_id, tool_id, tool_version, execution_environment, container_id, container_image, image_digest, podman_version, dependencies_json, execution_config_json, hardware_json, inputs_json, outputs_json, exit_code, completed_at FROM job_provenance WHERE job_id = ?1",
        params![job_id],
        |r| {
            let deps_raw: String = r.get(10)?;
            let cfg_raw: String = r.get(11)?;
            let hw_raw: String = r.get(12)?;
            let in_raw: String = r.get(13)?;
            let out_raw: String = r.get(14)?;
            Ok(PersistentExecutionProvenance {
                job_id: r.get(0)?,
                session_id: r.get(1)?,
                os_user_id: r.get(2)?,
                tool_id: r.get(3)?,
                tool_version: r.get(4)?,
                execution_environment: r.get(5)?,
                container_id: r.get(6)?,
                container_image: r.get(7)?,
                image_digest: r.get(8)?,
                podman_version: r.get(9)?,
                dependencies: serde_json::from_str(&deps_raw).unwrap_or_default(),
                execution_config: serde_json::from_str(&cfg_raw).unwrap_or(serde_json::Value::Null),
                hardware: serde_json::from_str(&hw_raw).unwrap_or(serde_json::Value::Null),
                inputs: serde_json::from_str(&in_raw).unwrap_or(serde_json::Value::Null),
                outputs: serde_json::from_str(&out_raw).unwrap_or(serde_json::Value::Null),
                exit_code: r.get(15)?,
                completed_at: r.get(16)?,
            })
        },
    )
    .optional()
    .map_err(SessionError::from)
}
