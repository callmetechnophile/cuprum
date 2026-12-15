use crate::discovery_store::{
    latest_discovery_run, load_prior_state, record_discovery_run, save_check_outcome,
    DiscoveryRunRecord, DiscoveryStoreError,
};
use crate::release_checker::{
    check_tool_release, CheckOptions, ReleaseCheckOutcome, ReleaseCheckStatus,
};
use crate::repository_client::{ToolSourceSpec, UpstreamTransport};
use jiff::{SignedDuration, Timestamp};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;
use thiserror::Error;
use uuid::Uuid;

pub const DEFAULT_DISCOVERY_INTERVAL_HOURS: i64 = 336; // 14 days

#[derive(Debug, Error)]
pub enum SchedulerError {
    #[error("discovery store error: {0}")]
    Store(#[from] DiscoveryStoreError),
    #[error("version discovery check already running (lock held at {0})")]
    AlreadyRunning(String),
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleStatus {
    pub interval_hours: i64,
    pub never_checked: bool,
    pub is_overdue: bool,
    pub catch_up_required: bool,
    pub last_run_at: Option<String>,
    pub last_successful_run_at: Option<String>,
    pub last_run_status: Option<String>,
    pub next_scheduled_check_at: Option<String>,
    pub systemd_timer_unit: String,
    pub metadata_only_enforced: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveryCycleReport {
    pub run_id: String,
    pub started_at: String,
    pub completed_at: String,
    pub trigger: String,
    pub tools_checked: u32,
    pub updates_found: u32,
    pub failures: u32,
    pub rate_limited: u32,
    pub not_modified: u32,
    pub partial_failure: bool,
    pub metadata_only: bool,
    pub installation_changed: bool,
    pub outcomes: Vec<ReleaseCheckOutcome>,
}

pub struct DiscoveryLockGuard {
    lock_path: std::path::PathBuf,
}

impl Drop for DiscoveryLockGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.lock_path);
    }
}

fn is_pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(unix)]
    {
        Path::new(&format!("/proc/{pid}")).exists()
    }
    #[cfg(windows)]
    {
        let out = std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH"])
            .output();
        match out {
            Ok(o) => String::from_utf8_lossy(&o.stdout).contains(&pid.to_string()),
            Err(_) => false,
        }
    }
}

fn parse_lock_pid(lock_path: &Path) -> Option<u32> {
    let raw = std::fs::read_to_string(lock_path).ok()?;
    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("pid=") {
            if let Ok(pid) = rest.trim().parse::<u32>() {
                return Some(pid);
            }
        }
    }
    None
}

pub fn acquire_discovery_lock(state_dir: &Path) -> Result<DiscoveryLockGuard, SchedulerError> {
    std::fs::create_dir_all(state_dir)?;
    let lock_path = state_dir.join("version-discovery.lock");
    for attempt in 0..2 {
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&lock_path)
        {
            Ok(mut f) => {
                let _ = writeln!(f, "pid={}", std::process::id());
                let _ = writeln!(f, "started_at={}", Timestamp::now());
                return Ok(DiscoveryLockGuard { lock_path });
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                if attempt == 0 {
                    let stale = match parse_lock_pid(&lock_path) {
                        Some(pid) => !is_pid_alive(pid),
                        None => false,
                    };
                    if stale {
                        let _ = std::fs::remove_file(&lock_path);
                        continue;
                    }
                }
                return Err(SchedulerError::AlreadyRunning(
                    lock_path.display().to_string(),
                ));
            }
            Err(e) => return Err(SchedulerError::Io(e)),
        }
    }
    Err(SchedulerError::AlreadyRunning(
        lock_path.display().to_string(),
    ))
}

pub fn evaluate_schedule(
    conn: &Connection,
    now: Timestamp,
    interval_hours: i64,
) -> Result<ScheduleStatus, DiscoveryStoreError> {
    let latest = latest_discovery_run(conn)?;
    let mut stmt = conn.prepare(
        "SELECT run_id, started_at, completed_at, trigger, tools_checked, updates_found, failures, status, details_json
         FROM version_discovery_runs
         WHERE status IN ('completed', 'partial_failure')
         ORDER BY started_at DESC
         LIMIT 1",
    )?;
    let mut rows = stmt.query([])?;
    let last_ok = if let Some(row) = rows.next()? {
        Some(row.get::<_, String>(1)?)
    } else {
        None
    };

    let (never_checked, is_overdue, catch_up_required, next_scheduled_check_at) =
        match last_ok.as_deref().and_then(|s| s.parse::<Timestamp>().ok()) {
            None => (true, true, true, None),
            Some(dt_utc) => {
                let next = dt_utc
                    .checked_add(SignedDuration::from_hours(interval_hours))
                    .unwrap_or(Timestamp::MAX);
                let overdue = now >= next;
                (false, overdue, overdue, Some(next.to_string()))
            }
        };

    Ok(ScheduleStatus {
        interval_hours,
        never_checked,
        is_overdue,
        catch_up_required,
        last_run_at: latest.as_ref().map(|r| r.started_at.clone()),
        last_successful_run_at: last_ok,
        last_run_status: latest.map(|r| r.status),
        next_scheduled_check_at,
        systemd_timer_unit: "cuprum-version-check.timer".to_string(),
        metadata_only_enforced: true,
    })
}

pub fn run_discovery_cycle<T: UpstreamTransport>(
    conn: &Connection,
    state_dir: &Path,
    transport: &T,
    specs: &[ToolSourceSpec],
    trigger: &str,
    opts: CheckOptions,
) -> Result<DiscoveryCycleReport, SchedulerError> {
    let _lock = acquire_discovery_lock(state_dir)?;
    let run_id = Uuid::new_v4().to_string();
    let started_at = Timestamp::now().to_string();

    record_discovery_run(
        conn,
        &DiscoveryRunRecord {
            run_id: run_id.clone(),
            started_at: started_at.clone(),
            completed_at: None,
            trigger: trigger.to_string(),
            tools_checked: 0,
            updates_found: 0,
            failures: 0,
            status: "running".to_string(),
            details_json: "{}".to_string(),
        },
    )?;

    let mut outcomes = Vec::with_capacity(specs.len());
    let mut updates_found = 0u32;
    let mut failures = 0u32;
    let mut rate_limited = 0u32;
    let mut not_modified = 0u32;

    for spec in specs {
        let prior = load_prior_state(conn, &spec.tool_id)?;
        let outcome = check_tool_release(transport, spec, &prior, opts);
        match outcome.status {
            ReleaseCheckStatus::NewVersionFound => {
                if outcome.update_available {
                    updates_found += 1;
                }
            }
            ReleaseCheckStatus::NotModified => {
                not_modified += 1;
            }
            ReleaseCheckStatus::RateLimited => {
                rate_limited += 1;
                failures += 1;
            }
            ReleaseCheckStatus::SourceUnavailable => {
                failures += 1;
            }
            ReleaseCheckStatus::NoNewVersion
            | ReleaseCheckStatus::VersionInconclusive
            | ReleaseCheckStatus::ToolDeprecated
            | ReleaseCheckStatus::ToolUnsupported => {}
        }
        save_check_outcome(conn, &outcome)?;
        outcomes.push(outcome);
    }

    let completed_at = Timestamp::now().to_string();
    let tools_checked = outcomes.len() as u32;
    let partial_failure = failures > 0;
    let status = if tools_checked > 0 && failures == tools_checked {
        "failed"
    } else if partial_failure {
        "partial_failure"
    } else {
        "completed"
    };

    let summary_json = serde_json::json!({
        "tools_checked": tools_checked,
        "updates_found": updates_found,
        "failures": failures,
        "rate_limited": rate_limited,
        "not_modified": not_modified,
        "metadata_only": true
    })
    .to_string();

    record_discovery_run(
        conn,
        &DiscoveryRunRecord {
            run_id: run_id.clone(),
            started_at: started_at.clone(),
            completed_at: Some(completed_at.clone()),
            trigger: trigger.to_string(),
            tools_checked,
            updates_found,
            failures,
            status: status.to_string(),
            details_json: summary_json,
        },
    )?;

    Ok(DiscoveryCycleReport {
        run_id,
        started_at,
        completed_at,
        trigger: trigger.to_string(),
        tools_checked,
        updates_found,
        failures,
        rate_limited,
        not_modified,
        partial_failure,
        metadata_only: true,
        installation_changed: false,
        outcomes,
    })
}
