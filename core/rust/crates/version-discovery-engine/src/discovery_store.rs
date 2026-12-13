use crate::release_checker::{PriorVersionState, ReleaseCheckOutcome, ReleaseCheckStatus};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum DiscoveryStoreError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolVersionStateRecord {
    pub tool_id: String,
    pub installed_version: Option<String>,
    pub latest_available_version: Option<String>,
    pub last_verified_upstream_version: Option<String>,
    pub last_checked_at: Option<String>,
    pub last_successful_check_at: Option<String>,
    pub release_url: Option<String>,
    pub release_date: Option<String>,
    pub checksum_sha256: Option<String>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub update_available: bool,
    pub check_status: String,
    pub check_message: Option<String>,
    pub ignored_version: Option<String>,
    pub deferred_until: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveryRunRecord {
    pub run_id: String,
    pub started_at: String,
    pub completed_at: Option<String>,
    pub trigger: String,
    pub tools_checked: u32,
    pub updates_found: u32,
    pub failures: u32,
    pub status: String,
    pub details_json: String,
}

pub fn ensure_discovery_schema(conn: &Connection) -> Result<(), DiscoveryStoreError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS tool_version_state (
           tool_id TEXT PRIMARY KEY,
           latest_available_version TEXT,
           last_verified_upstream_version TEXT,
           last_checked_at TEXT,
           last_successful_check_at TEXT,
           release_url TEXT,
           release_date TEXT,
           checksum_sha256 TEXT,
           etag TEXT,
           last_modified TEXT,
           update_available INTEGER NOT NULL DEFAULT 0,
           check_status TEXT NOT NULL DEFAULT 'never_checked',
           check_message TEXT,
           ignored_version TEXT,
           deferred_until TEXT
         );
         CREATE TABLE IF NOT EXISTS version_discovery_runs (
           run_id TEXT PRIMARY KEY,
           started_at TEXT NOT NULL,
           completed_at TEXT,
           trigger TEXT NOT NULL,
           tools_checked INTEGER NOT NULL DEFAULT 0,
           updates_found INTEGER NOT NULL DEFAULT 0,
           failures INTEGER NOT NULL DEFAULT 0,
           status TEXT NOT NULL,
           details_json TEXT NOT NULL
         );",
    )?;
    Ok(())
}

pub fn load_prior_state(
    conn: &Connection,
    tool_id: &str,
) -> Result<PriorVersionState, DiscoveryStoreError> {
    let installed_version: Option<String> = conn
        .query_row(
            "SELECT installed_version FROM tool_installations WHERE tool_id = ?1",
            params![tool_id],
            |row| row.get(0),
        )
        .optional()
        .unwrap_or(None)
        .flatten()
        .or_else(|| {
            conn.query_row(
                "SELECT installed_version FROM installed_tools WHERE tool_id = ?1",
                params![tool_id],
                |row| row.get(0),
            )
            .optional()
            .unwrap_or(None)
        });

    let stored = conn
        .query_row(
            "SELECT latest_available_version, last_verified_upstream_version, last_checked_at,
                    last_successful_check_at, release_url, release_date, checksum_sha256,
                    etag, last_modified
             FROM tool_version_state WHERE tool_id = ?1",
            params![tool_id],
            |row| {
                Ok(PriorVersionState {
                    installed_version: installed_version.clone(),
                    latest_available_version: row.get(0)?,
                    last_verified_upstream_version: row.get(1)?,
                    last_checked_at: row.get(2)?,
                    last_successful_check_at: row.get(3)?,
                    release_url: row.get(4)?,
                    release_date: row.get(5)?,
                    checksum_sha256: row.get(6)?,
                    etag: row.get(7)?,
                    last_modified: row.get(8)?,
                })
            },
        )
        .optional()?;

    Ok(stored.unwrap_or(PriorVersionState {
        installed_version,
        latest_available_version: None,
        last_verified_upstream_version: None,
        last_checked_at: None,
        last_successful_check_at: None,
        release_url: None,
        release_date: None,
        checksum_sha256: None,
        etag: None,
        last_modified: None,
    }))
}

pub fn save_check_outcome(
    conn: &Connection,
    outcome: &ReleaseCheckOutcome,
) -> Result<(), DiscoveryStoreError> {
    // STRICT INVARIANT: This function writes ONLY to `tool_version_state`.
    // It NEVER modifies `tool_installations` or `installed_tools`.
    let status_str = serde_json::to_value(outcome.status)
        .ok()
        .and_then(|v| v.as_str().map(String::from))
        .unwrap_or_else(|| "source_unavailable".to_string());

    conn.execute(
        "INSERT INTO tool_version_state (
           tool_id, latest_available_version, last_verified_upstream_version,
           last_checked_at, last_successful_check_at, release_url, release_date,
           checksum_sha256, etag, last_modified, update_available, check_status, check_message
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
         ON CONFLICT(tool_id) DO UPDATE SET
           latest_available_version = excluded.latest_available_version,
           last_verified_upstream_version = excluded.last_verified_upstream_version,
           last_checked_at = excluded.last_checked_at,
           last_successful_check_at = excluded.last_successful_check_at,
           release_url = excluded.release_url,
           release_date = excluded.release_date,
           checksum_sha256 = excluded.checksum_sha256,
           etag = excluded.etag,
           last_modified = excluded.last_modified,
           update_available = excluded.update_available,
           check_status = excluded.check_status,
           check_message = excluded.check_message",
        params![
            outcome.tool_id,
            outcome.latest_available_version,
            outcome.last_verified_upstream_version,
            outcome.checked_at,
            outcome.last_successful_check_at,
            outcome.release_url,
            outcome.release_date,
            outcome.checksum_sha256,
            outcome.etag,
            outcome.last_modified,
            if outcome.update_available { 1 } else { 0 },
            status_str,
            outcome.message,
        ],
    )?;

    if outcome.status == ReleaseCheckStatus::NewVersionFound {
        let _ = conn.execute(
            "UPDATE tool_version_state SET deferred_until = NULL
             WHERE tool_id = ?1 AND ignored_version IS NOT NULL AND ignored_version != ?2",
            params![outcome.tool_id, outcome.latest_available_version],
        );
    }

    Ok(())
}

pub fn set_ignored_version(
    conn: &Connection,
    tool_id: &str,
    version: Option<&str>,
) -> Result<(), DiscoveryStoreError> {
    conn.execute(
        "INSERT INTO tool_version_state (tool_id, ignored_version)
         VALUES (?1, ?2)
         ON CONFLICT(tool_id) DO UPDATE SET ignored_version = excluded.ignored_version",
        params![tool_id, version],
    )?;
    Ok(())
}

pub fn set_deferred_until(
    conn: &Connection,
    tool_id: &str,
    deferred_until: Option<&str>,
) -> Result<(), DiscoveryStoreError> {
    conn.execute(
        "INSERT INTO tool_version_state (tool_id, deferred_until)
         VALUES (?1, ?2)
         ON CONFLICT(tool_id) DO UPDATE SET deferred_until = excluded.deferred_until",
        params![tool_id, deferred_until],
    )?;
    Ok(())
}

pub fn get_version_state(
    conn: &Connection,
    tool_id: &str,
) -> Result<Option<ToolVersionStateRecord>, DiscoveryStoreError> {
    let installed_version: Option<String> = conn
        .query_row(
            "SELECT installed_version FROM tool_installations WHERE tool_id = ?1",
            params![tool_id],
            |row| row.get(0),
        )
        .optional()
        .unwrap_or(None)
        .flatten();

    let rec = conn
        .query_row(
            "SELECT tool_id, latest_available_version, last_verified_upstream_version,
                    last_checked_at, last_successful_check_at, release_url, release_date,
                    checksum_sha256, etag, last_modified, update_available, check_status,
                    check_message, ignored_version, deferred_until
             FROM tool_version_state WHERE tool_id = ?1",
            params![tool_id],
            |row| {
                let upd: i64 = row.get(10)?;
                Ok(ToolVersionStateRecord {
                    tool_id: row.get(0)?,
                    installed_version: installed_version.clone(),
                    latest_available_version: row.get(1)?,
                    last_verified_upstream_version: row.get(2)?,
                    last_checked_at: row.get(3)?,
                    last_successful_check_at: row.get(4)?,
                    release_url: row.get(5)?,
                    release_date: row.get(6)?,
                    checksum_sha256: row.get(7)?,
                    etag: row.get(8)?,
                    last_modified: row.get(9)?,
                    update_available: upd != 0,
                    check_status: row.get(11)?,
                    check_message: row.get(12)?,
                    ignored_version: row.get(13)?,
                    deferred_until: row.get(14)?,
                })
            },
        )
        .optional()?;
    Ok(rec)
}

pub fn list_all_version_states(
    conn: &Connection,
) -> Result<Vec<ToolVersionStateRecord>, DiscoveryStoreError> {
    let mut stmt = conn.prepare(
        "SELECT s.tool_id,
                (SELECT ti.installed_version FROM tool_installations ti WHERE ti.tool_id = s.tool_id),
                s.latest_available_version, s.last_verified_upstream_version,
                s.last_checked_at, s.last_successful_check_at, s.release_url, s.release_date,
                s.checksum_sha256, s.etag, s.last_modified, s.update_available, s.check_status,
                s.check_message, s.ignored_version, s.deferred_until
         FROM tool_version_state s
         ORDER BY s.tool_id ASC",
    )?;
    let rows = stmt.query_map([], |row| {
        let upd: i64 = row.get(11)?;
        Ok(ToolVersionStateRecord {
            tool_id: row.get(0)?,
            installed_version: row.get(1)?,
            latest_available_version: row.get(2)?,
            last_verified_upstream_version: row.get(3)?,
            last_checked_at: row.get(4)?,
            last_successful_check_at: row.get(5)?,
            release_url: row.get(6)?,
            release_date: row.get(7)?,
            checksum_sha256: row.get(8)?,
            etag: row.get(9)?,
            last_modified: row.get(10)?,
            update_available: upd != 0,
            check_status: row.get(12)?,
            check_message: row.get(13)?,
            ignored_version: row.get(14)?,
            deferred_until: row.get(15)?,
        })
    })?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

pub fn record_discovery_run(
    conn: &Connection,
    run: &DiscoveryRunRecord,
) -> Result<(), DiscoveryStoreError> {
    conn.execute(
        "INSERT INTO version_discovery_runs (
           run_id, started_at, completed_at, trigger, tools_checked,
           updates_found, failures, status, details_json
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT(run_id) DO UPDATE SET
           completed_at = excluded.completed_at,
           tools_checked = excluded.tools_checked,
           updates_found = excluded.updates_found,
           failures = excluded.failures,
           status = excluded.status,
           details_json = excluded.details_json",
        params![
            run.run_id,
            run.started_at,
            run.completed_at,
            run.trigger,
            run.tools_checked,
            run.updates_found,
            run.failures,
            run.status,
            run.details_json,
        ],
    )?;
    Ok(())
}

pub fn latest_discovery_run(
    conn: &Connection,
) -> Result<Option<DiscoveryRunRecord>, DiscoveryStoreError> {
    let rec = conn
        .query_row(
            "SELECT run_id, started_at, completed_at, trigger, tools_checked,
                    updates_found, failures, status, details_json
             FROM version_discovery_runs
             ORDER BY started_at DESC
             LIMIT 1",
            [],
            |row| {
                Ok(DiscoveryRunRecord {
                    run_id: row.get(0)?,
                    started_at: row.get(1)?,
                    completed_at: row.get(2)?,
                    trigger: row.get(3)?,
                    tools_checked: row.get(4)?,
                    updates_found: row.get(5)?,
                    failures: row.get(6)?,
                    status: row.get(7)?,
                    details_json: row.get(8)?,
                })
            },
        )
        .optional()?;
    Ok(rec)
}
