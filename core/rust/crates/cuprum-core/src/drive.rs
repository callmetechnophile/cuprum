//! Authoritative Rust controller and SQLite store for Google Drive accounts, folders, sync, and conflicts.
//!
//! Strictly stores non-secret account/folder metadata and checksums only; OAuth access/refresh tokens
//! and client secrets are never stored in Rust SQLite or returned through IPC responses.

use jiff::Timestamp;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error)]
pub enum DriveControlError {
    #[error("SQLite error in Drive control store: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("JSON serialization error in Drive control store: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Drive security policy violation: {0}")]
    PolicyViolation(String),
    #[error("Drive account is not authenticated in environment `{0}`")]
    NotAuthenticated(String),
    #[error("Drive folder error: {0}")]
    FolderError(String),
    #[error("Drive conflict `{0}` not found")]
    ConflictNotFound(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DriveAccountStatus {
    pub connected: bool,
    #[serde(default)]
    pub os_user_id: String,
    #[serde(default)]
    pub provider_sub: Option<String>,
    pub account_email: Option<String>,
    #[serde(default)]
    pub email_verified: bool,
    pub display_name: Option<String>,
    pub environment: String,
    pub auth_status: String,
    pub scopes: Vec<String>,
    pub token_expires_at: Option<String>,
    pub has_refresh_token: bool,
    pub credential_store_backend: String,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DriveFolderBinding {
    #[serde(default)]
    pub os_user_id: String,
    #[serde(default)]
    pub provider_sub: Option<String>,
    pub account_email: String,
    pub environment: String,
    pub folder_id: String,
    pub folder_name: String,
    pub folder_url: String,
    pub selection_method: String,
    pub cuprum_root_id: Option<String>,
    pub subfolders: HashMap<String, String>,
    pub can_read: bool,
    pub can_create: bool,
    pub can_update: bool,
    pub can_delete: bool,
    pub sync_projects: bool,
    pub sync_results: bool,
    pub validated: bool,
    pub initialized: bool,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DriveSyncAuditRecord {
    pub sync_id: Uuid,
    pub direction: String,
    pub folder_id: Option<String>,
    #[serde(default)]
    pub os_user_id: String,
    #[serde(default)]
    pub provider_sub: Option<String>,
    pub account_email: Option<String>,
    pub uploaded_count: usize,
    pub downloaded_count: usize,
    pub conflict_count: usize,
    pub sync_status: String,
    pub error_message: Option<String>,
    pub recorded_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DriveConflictRecord {
    pub conflict_id: String,
    #[serde(default)]
    pub os_user_id: String,
    #[serde(default)]
    pub provider_sub: Option<String>,
    pub account_email: String,
    pub logical_path: String,
    pub drive_file_id: Option<String>,
    pub local_sha256: Option<String>,
    pub remote_sha256: Option<String>,
    pub preserved_remote_path: String,
    pub resolution: Option<String>,
    pub resolved: bool,
    pub detected_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DriveSyncStatusReport {
    pub connected: bool,
    #[serde(default)]
    pub os_user_id: String,
    #[serde(default)]
    pub provider_sub: Option<String>,
    pub account_email: Option<String>,
    pub environment: String,
    pub auth_status: String,
    pub folder_id: Option<String>,
    pub folder_name: Option<String>,
    pub folder_validated: bool,
    pub folder_initialized: bool,
    pub last_sync_at: Option<String>,
    pub last_sync_status: Option<String>,
    pub local_pending_count: usize,
    pub remote_pending_count: usize,
    pub unresolved_conflicts: usize,
    pub last_error: Option<String>,
    pub sync_projects: bool,
    pub sync_results: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IncomingConflictInput {
    pub logical_path: String,
    pub drive_file_id: Option<String>,
    pub local_sha256: Option<String>,
    pub remote_sha256: Option<String>,
    pub preserved_remote_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DriveSyncEntryRecord {
    pub environment: String,
    #[serde(default)]
    pub account_email: String,
    pub logical_path: String,
    pub drive_file_id: Option<String>,
    pub parent_folder_id: Option<String>,
    pub local_sha256: Option<String>,
    pub remote_sha256: Option<String>,
    pub local_mtime: Option<String>,
    pub remote_mtime: Option<String>,
    pub last_sync_at: Option<String>,
    pub sync_status: String,
    pub file_version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DriveSyncCheckpointRecord {
    pub environment: String,
    #[serde(default)]
    pub account_email: String,
    pub target_subfolder: String,
    pub logical_path: String,
    pub operation: String,
    pub status: String,
    pub updated_at: String,
}

pub fn ensure_no_secret_fields(val: &serde_json::Value) -> Result<(), DriveControlError> {
    match val {
        serde_json::Value::Object(map) => {
            for (k, v) in map {
                let lower = k.to_ascii_lowercase();
                if matches!(
                    lower.as_str(),
                    "access_token"
                        | "refresh_token"
                        | "client_secret"
                        | "id_token"
                        | "oauth_token"
                        | "code_verifier"
                        | "authorization_code"
                        | "api_key"
                        | "picker_api_key"
                ) && !v.is_null()
                {
                    return Err(DriveControlError::PolicyViolation(format!(
                        "Secret field `{k}` must never cross Rust IPC."
                    )));
                }
                ensure_no_secret_fields(v)?;
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                ensure_no_secret_fields(item)?;
            }
        }
        _ => {}
    }
    Ok(())
}

pub fn current_rust_os_user_id() -> String {
    security_manager::current_os_user_id()
}

pub struct DriveControlStore {
    conn: Connection,
    os_user_id: String,
}

impl DriveControlStore {
    pub fn open(db_path: Option<&Path>) -> Result<Self, DriveControlError> {
        Self::open_for_os_user(db_path, &current_rust_os_user_id())
    }

    pub fn open_for_os_user(
        db_path: Option<&Path>,
        os_user_id: &str,
    ) -> Result<Self, DriveControlError> {
        let conn = match db_path {
            Some(path) => {
                if let Some(parent) = path.parent() {
                    if !parent.as_os_str().is_empty() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                }
                let had_data = path.metadata().map(|m| m.len() > 0).unwrap_or(false);
                let c = Connection::open(path)?;
                if had_data {
                    let status: String = c.query_row("PRAGMA quick_check(1)", [], |r| r.get(0))?;
                    if !status.eq_ignore_ascii_case("ok") {
                        return Err(DriveControlError::PolicyViolation(format!(
                            "Drive SQLite integrity check failed: {status}"
                        )));
                    }
                }
                c
            }
            None => Connection::open_in_memory()?,
        };
        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;
             PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;",
        )?;
        let mut store = Self {
            conn,
            os_user_id: os_user_id.trim().to_string(),
        };
        store.init_schema()?;
        Ok(store)
    }

    pub fn os_user_id(&self) -> &str {
        &self.os_user_id
    }

    fn init_schema(&mut self) -> Result<(), DriveControlError> {
        self.conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS drive_pending_sessions (
                session_id TEXT PRIMARY KEY,
                environment TEXT NOT NULL,
                os_user_id TEXT NOT NULL DEFAULT '',
                state TEXT NOT NULL,
                scopes_json TEXT NOT NULL,
                created_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS drive_accounts (
                environment TEXT NOT NULL,
                os_user_id TEXT NOT NULL DEFAULT '',
                account_email TEXT NOT NULL,
                provider_sub TEXT,
                email_verified INTEGER NOT NULL DEFAULT 0,
                display_name TEXT,
                auth_status TEXT NOT NULL,
                scopes_json TEXT NOT NULL,
                token_expires_at TEXT,
                has_refresh_token INTEGER NOT NULL DEFAULT 0,
                credential_store_backend TEXT NOT NULL,
                is_active INTEGER NOT NULL DEFAULT 0,
                updated_at TEXT NOT NULL,
                PRIMARY KEY (environment, os_user_id, account_email)
            );
            CREATE TABLE IF NOT EXISTS drive_folders (
                environment TEXT NOT NULL,
                os_user_id TEXT NOT NULL DEFAULT '',
                account_email TEXT NOT NULL,
                provider_sub TEXT,
                folder_id TEXT NOT NULL,
                folder_name TEXT NOT NULL,
                folder_url TEXT NOT NULL,
                selection_method TEXT NOT NULL,
                cuprum_root_id TEXT,
                subfolders_json TEXT NOT NULL,
                can_read INTEGER NOT NULL DEFAULT 0,
                can_create INTEGER NOT NULL DEFAULT 0,
                can_update INTEGER NOT NULL DEFAULT 0,
                can_delete INTEGER NOT NULL DEFAULT 0,
                sync_projects INTEGER NOT NULL DEFAULT 0,
                sync_results INTEGER NOT NULL DEFAULT 0,
                validated INTEGER NOT NULL DEFAULT 0,
                initialized INTEGER NOT NULL DEFAULT 0,
                updated_at TEXT NOT NULL,
                PRIMARY KEY (environment, os_user_id, account_email)
            );
            CREATE TABLE IF NOT EXISTS drive_sync_history (
                sync_id TEXT PRIMARY KEY,
                environment TEXT NOT NULL,
                os_user_id TEXT NOT NULL DEFAULT '',
                provider_sub TEXT,
                account_email TEXT,
                direction TEXT NOT NULL,
                folder_id TEXT,
                uploaded_count INTEGER NOT NULL DEFAULT 0,
                downloaded_count INTEGER NOT NULL DEFAULT 0,
                conflict_count INTEGER NOT NULL DEFAULT 0,
                local_pending_count INTEGER NOT NULL DEFAULT 0,
                remote_pending_count INTEGER NOT NULL DEFAULT 0,
                sync_status TEXT NOT NULL,
                error_message TEXT,
                recorded_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS drive_conflicts (
                conflict_id TEXT PRIMARY KEY,
                environment TEXT NOT NULL,
                os_user_id TEXT NOT NULL DEFAULT '',
                provider_sub TEXT,
                account_email TEXT NOT NULL,
                logical_path TEXT NOT NULL,
                drive_file_id TEXT,
                local_sha256 TEXT,
                remote_sha256 TEXT,
                preserved_remote_path TEXT NOT NULL,
                resolution TEXT,
                resolved INTEGER NOT NULL DEFAULT 0,
                detected_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS drive_sync_entries (
                environment TEXT NOT NULL,
                account_email TEXT NOT NULL DEFAULT '',
                logical_path TEXT NOT NULL,
                drive_file_id TEXT,
                parent_folder_id TEXT,
                local_sha256 TEXT,
                remote_sha256 TEXT,
                local_mtime TEXT,
                remote_mtime TEXT,
                last_sync_at TEXT,
                sync_status TEXT NOT NULL,
                file_version TEXT NOT NULL,
                PRIMARY KEY (environment, account_email, logical_path)
            );
            CREATE TABLE IF NOT EXISTS drive_sync_checkpoints (
                environment TEXT NOT NULL,
                account_email TEXT NOT NULL DEFAULT '',
                target_subfolder TEXT NOT NULL,
                logical_path TEXT NOT NULL,
                operation TEXT NOT NULL,
                status TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                PRIMARY KEY (environment, account_email, target_subfolder, logical_path)
            );
            ",
        )?;
        self.migrate_sync_tables_to_account_scope()?;
        self.migrate_identity_columns()?;
        Ok(())
    }

    fn has_column(&self, table: &str, col: &str) -> Result<bool, DriveControlError> {
        let sql = format!("PRAGMA table_info({table})");
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
        for row in rows {
            if row?.eq_ignore_ascii_case(col) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn migrate_sync_tables_to_account_scope(&mut self) -> Result<(), DriveControlError> {
        if !self.has_column("drive_sync_entries", "account_email")? {
            self.conn.execute_batch(
                "
                BEGIN TRANSACTION;
                ALTER TABLE drive_sync_entries RENAME TO drive_sync_entries_legacy;
                CREATE TABLE drive_sync_entries (
                    environment TEXT NOT NULL,
                    account_email TEXT NOT NULL DEFAULT '',
                    logical_path TEXT NOT NULL,
                    drive_file_id TEXT,
                    parent_folder_id TEXT,
                    local_sha256 TEXT,
                    remote_sha256 TEXT,
                    local_mtime TEXT,
                    remote_mtime TEXT,
                    last_sync_at TEXT,
                    sync_status TEXT NOT NULL,
                    file_version TEXT NOT NULL,
                    PRIMARY KEY (environment, account_email, logical_path)
                );
                INSERT INTO drive_sync_entries (
                    environment, account_email, logical_path, drive_file_id, parent_folder_id,
                    local_sha256, remote_sha256, local_mtime, remote_mtime, last_sync_at,
                    sync_status, file_version
                )
                SELECT environment, '', logical_path, drive_file_id, parent_folder_id,
                       local_sha256, remote_sha256, local_mtime, remote_mtime, last_sync_at,
                       sync_status, file_version
                FROM drive_sync_entries_legacy;
                DROP TABLE drive_sync_entries_legacy;
                COMMIT;
                ",
            )?;
        }
        if !self.has_column("drive_sync_checkpoints", "account_email")? {
            self.conn.execute_batch(
                "
                BEGIN TRANSACTION;
                ALTER TABLE drive_sync_checkpoints RENAME TO drive_sync_checkpoints_legacy;
                CREATE TABLE drive_sync_checkpoints (
                    environment TEXT NOT NULL,
                    account_email TEXT NOT NULL DEFAULT '',
                    target_subfolder TEXT NOT NULL,
                    logical_path TEXT NOT NULL,
                    operation TEXT NOT NULL,
                    status TEXT NOT NULL,
                    updated_at TEXT NOT NULL,
                    PRIMARY KEY (environment, account_email, target_subfolder, logical_path)
                );
                INSERT INTO drive_sync_checkpoints (
                    environment, account_email, target_subfolder, logical_path,
                    operation, status, updated_at
                )
                SELECT environment, '', target_subfolder, logical_path,
                       operation, status, updated_at
                FROM drive_sync_checkpoints_legacy;
                DROP TABLE drive_sync_checkpoints_legacy;
                COMMIT;
                ",
            )?;
        }
        Ok(())
    }

    fn migrate_identity_columns(&mut self) -> Result<(), DriveControlError> {
        let uid = self.os_user_id.replace('\'', "''");
        if !self.has_column("drive_accounts", "os_user_id")? {
            self.conn.execute_batch(&format!(
                "
                BEGIN TRANSACTION;
                ALTER TABLE drive_accounts RENAME TO drive_accounts_legacy;
                CREATE TABLE drive_accounts (
                    environment TEXT NOT NULL,
                    os_user_id TEXT NOT NULL DEFAULT '',
                    account_email TEXT NOT NULL,
                    provider_sub TEXT,
                    email_verified INTEGER NOT NULL DEFAULT 0,
                    display_name TEXT,
                    auth_status TEXT NOT NULL,
                    scopes_json TEXT NOT NULL,
                    token_expires_at TEXT,
                    has_refresh_token INTEGER NOT NULL DEFAULT 0,
                    credential_store_backend TEXT NOT NULL,
                    is_active INTEGER NOT NULL DEFAULT 0,
                    updated_at TEXT NOT NULL,
                    PRIMARY KEY (environment, os_user_id, account_email)
                );
                INSERT INTO drive_accounts (
                    environment, os_user_id, account_email, provider_sub, email_verified,
                    display_name, auth_status, scopes_json, token_expires_at,
                    has_refresh_token, credential_store_backend, is_active, updated_at
                )
                SELECT environment, '{uid}', account_email, NULL, 1,
                       display_name, auth_status, scopes_json, token_expires_at,
                       has_refresh_token, credential_store_backend, is_active, updated_at
                FROM drive_accounts_legacy;
                DROP TABLE drive_accounts_legacy;
                COMMIT;
                "
            ))?;
        }
        if !self.has_column("drive_folders", "os_user_id")? {
            self.conn.execute_batch(&format!(
                "
                BEGIN TRANSACTION;
                ALTER TABLE drive_folders RENAME TO drive_folders_legacy;
                CREATE TABLE drive_folders (
                    environment TEXT NOT NULL,
                    os_user_id TEXT NOT NULL DEFAULT '',
                    account_email TEXT NOT NULL,
                    provider_sub TEXT,
                    folder_id TEXT NOT NULL,
                    folder_name TEXT NOT NULL,
                    folder_url TEXT NOT NULL,
                    selection_method TEXT NOT NULL,
                    cuprum_root_id TEXT,
                    subfolders_json TEXT NOT NULL,
                    can_read INTEGER NOT NULL DEFAULT 0,
                    can_create INTEGER NOT NULL DEFAULT 0,
                    can_update INTEGER NOT NULL DEFAULT 0,
                    can_delete INTEGER NOT NULL DEFAULT 0,
                    sync_projects INTEGER NOT NULL DEFAULT 0,
                    sync_results INTEGER NOT NULL DEFAULT 0,
                    validated INTEGER NOT NULL DEFAULT 0,
                    initialized INTEGER NOT NULL DEFAULT 0,
                    updated_at TEXT NOT NULL,
                    PRIMARY KEY (environment, os_user_id, account_email)
                );
                INSERT INTO drive_folders (
                    environment, os_user_id, account_email, provider_sub, folder_id,
                    folder_name, folder_url, selection_method, cuprum_root_id, subfolders_json,
                    can_read, can_create, can_update, can_delete, sync_projects, sync_results,
                    validated, initialized, updated_at
                )
                SELECT environment, '{uid}', account_email, NULL, folder_id,
                       folder_name, folder_url, selection_method, cuprum_root_id, subfolders_json,
                       can_read, can_create, can_update, can_delete, sync_projects, sync_results,
                       validated, initialized, updated_at
                FROM drive_folders_legacy;
                DROP TABLE drive_folders_legacy;
                COMMIT;
                "
            ))?;
        }
        for (table, col, def_sql) in [
            (
                "drive_pending_sessions",
                "os_user_id",
                "TEXT NOT NULL DEFAULT ''",
            ),
            ("drive_accounts", "provider_sub", "TEXT"),
            (
                "drive_accounts",
                "email_verified",
                "INTEGER NOT NULL DEFAULT 0",
            ),
            ("drive_folders", "provider_sub", "TEXT"),
            (
                "drive_sync_history",
                "os_user_id",
                "TEXT NOT NULL DEFAULT ''",
            ),
            ("drive_sync_history", "provider_sub", "TEXT"),
            ("drive_conflicts", "os_user_id", "TEXT NOT NULL DEFAULT ''"),
            ("drive_conflicts", "provider_sub", "TEXT"),
        ] {
            if !self.has_column(table, col)? {
                let sql = format!("ALTER TABLE {table} ADD COLUMN {col} {def_sql}");
                self.conn.execute(&sql, [])?;
            }
        }
        Ok(())
    }

    pub fn auth_start(
        &mut self,
        environment: &str,
        scopes: &[String],
        client_id_configured: bool,
    ) -> Result<serde_json::Value, DriveControlError> {
        if !client_id_configured {
            return Err(DriveControlError::PolicyViolation(
                "CUPRUM_GOOGLE_CLIENT_ID / Desktop OAuth config is not configured.".to_string(),
            ));
        }
        let session_id = Uuid::new_v4().to_string();
        let now = Timestamp::now().to_string();
        let scopes_json = serde_json::to_string(scopes)?;
        self.conn.execute(
            "INSERT INTO drive_pending_sessions (session_id, environment, os_user_id, state, scopes_json, created_at) VALUES (?1, ?2, ?3, 'pending', ?4, ?5)",
            params![session_id, environment, self.os_user_id, scopes_json, now],
        )?;
        Ok(serde_json::json!({
            "session_id": session_id,
            "environment": environment,
            "os_user_id": self.os_user_id,
            "scopes": scopes,
            "pkce_required": true,
            "loopback_required": true,
        }))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn auth_complete(
        &mut self,
        environment: &str,
        session_id: Option<&str>,
        account_email: &str,
        display_name: Option<&str>,
        scopes: &[String],
        token_expires_at: Option<&str>,
        has_refresh_token: bool,
        credential_store_backend: &str,
    ) -> Result<DriveAccountStatus, DriveControlError> {
        self.auth_complete_with_identity(
            environment,
            session_id,
            account_email,
            None,
            true,
            display_name,
            scopes,
            token_expires_at,
            has_refresh_token,
            credential_store_backend,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn auth_complete_with_identity(
        &mut self,
        environment: &str,
        session_id: Option<&str>,
        account_email: &str,
        provider_sub: Option<&str>,
        email_verified: bool,
        display_name: Option<&str>,
        scopes: &[String],
        token_expires_at: Option<&str>,
        has_refresh_token: bool,
        credential_store_backend: &str,
    ) -> Result<DriveAccountStatus, DriveControlError> {
        let email = account_email.trim().to_ascii_lowercase();
        if email.is_empty() || email == "default" || !email.contains('@') {
            return Err(DriveControlError::PolicyViolation(
                "Valid verified Google account_email is required ('default' is forbidden)."
                    .to_string(),
            ));
        }
        if !email_verified {
            return Err(DriveControlError::PolicyViolation(
                "Google account email must be provider-verified (`email_verified=true`)."
                    .to_string(),
            ));
        }
        let cleaned_sub = provider_sub
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        if let Some(sid) = session_id {
            let updated = self.conn.execute(
                "UPDATE drive_pending_sessions SET state = 'completed' WHERE session_id = ?1 AND environment = ?2",
                params![sid, environment],
            )?;
            if updated == 0 {
                return Err(DriveControlError::PolicyViolation(format!(
                    "OAuth session `{sid}` does not exist for environment `{environment}`."
                )));
            }
        }

        let now = Timestamp::now().to_string();
        let scopes_json = serde_json::to_string(scopes)?;
        let os_user = self.os_user_id.clone();
        let tx = self.conn.transaction()?;
        tx.execute(
            "UPDATE drive_accounts SET is_active = 0 WHERE environment = ?1 AND os_user_id = ?2",
            params![environment, os_user],
        )?;
        // If `provider_sub` matches an existing account whose email changed, migrate email cleanly
        if let Some(sub) = cleaned_sub.as_deref() {
            let existing_email: Option<String> = tx
                .query_row(
                    "SELECT account_email FROM drive_accounts WHERE environment = ?1 AND os_user_id = ?2 AND provider_sub = ?3 LIMIT 1",
                    params![environment, os_user, sub],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(old_email) = existing_email {
                if old_email != email {
                    tx.execute(
                        "UPDATE drive_accounts SET account_email = ?4 WHERE environment = ?1 AND os_user_id = ?2 AND account_email = ?3",
                        params![environment, os_user, old_email, email],
                    )?;
                    tx.execute(
                        "UPDATE drive_folders SET account_email = ?4, provider_sub = ?5 WHERE environment = ?1 AND os_user_id = ?2 AND account_email = ?3",
                        params![environment, os_user, old_email, email, sub],
                    )?;
                    tx.execute(
                        "UPDATE drive_sync_history SET account_email = ?4, provider_sub = ?5 WHERE environment = ?1 AND os_user_id = ?2 AND account_email = ?3",
                        params![environment, os_user, old_email, email, sub],
                    )?;
                    tx.execute(
                        "UPDATE drive_conflicts SET account_email = ?4, provider_sub = ?5 WHERE environment = ?1 AND os_user_id = ?2 AND account_email = ?3",
                        params![environment, os_user, old_email, email, sub],
                    )?;
                    tx.execute(
                        "UPDATE drive_sync_entries SET account_email = ?3 WHERE environment = ?1 AND account_email = ?2",
                        params![environment, old_email, email],
                    )?;
                    tx.execute(
                        "UPDATE drive_sync_checkpoints SET account_email = ?3 WHERE environment = ?1 AND account_email = ?2",
                        params![environment, old_email, email],
                    )?;
                }
            }
        }
        tx.execute(
            "
            INSERT INTO drive_accounts (
                environment, os_user_id, account_email, provider_sub, email_verified,
                display_name, auth_status, scopes_json, token_expires_at,
                has_refresh_token, credential_store_backend, is_active, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'authenticated', ?7, ?8, ?9, ?10, 1, ?11)
            ON CONFLICT(environment, os_user_id, account_email) DO UPDATE SET
                provider_sub = COALESCE(excluded.provider_sub, drive_accounts.provider_sub),
                email_verified = excluded.email_verified,
                display_name = excluded.display_name,
                auth_status = 'authenticated',
                scopes_json = excluded.scopes_json,
                token_expires_at = excluded.token_expires_at,
                has_refresh_token = excluded.has_refresh_token,
                credential_store_backend = excluded.credential_store_backend,
                is_active = 1,
                updated_at = excluded.updated_at
            ",
            params![
                environment,
                os_user,
                email,
                cleaned_sub,
                if email_verified { 1 } else { 0 },
                display_name,
                scopes_json,
                token_expires_at,
                if has_refresh_token { 1 } else { 0 },
                credential_store_backend,
                now
            ],
        )?;
        tx.commit()?;
        self.account_status(environment)
    }

    pub fn list_accounts(
        &self,
        environment: &str,
    ) -> Result<Vec<DriveAccountStatus>, DriveControlError> {
        let mut stmt = self.conn.prepare(
            "
            SELECT account_email, provider_sub, email_verified, display_name, auth_status,
                   scopes_json, token_expires_at, has_refresh_token, credential_store_backend, updated_at
            FROM drive_accounts
            WHERE environment = ?1 AND os_user_id = ?2
            ORDER BY is_active DESC, updated_at DESC
            ",
        )?;
        let rows = stmt.query_map(params![environment, self.os_user_id], |r| {
            let scopes_raw: String = r.get(5)?;
            let scopes: Vec<String> = serde_json::from_str(&scopes_raw).unwrap_or_default();
            let auth_status: String = r.get(4)?;
            Ok(DriveAccountStatus {
                connected: auth_status == "authenticated",
                os_user_id: self.os_user_id.clone(),
                provider_sub: r.get(1)?,
                account_email: Some(r.get(0)?),
                email_verified: r.get::<_, i64>(2)? != 0,
                display_name: r.get(3)?,
                environment: environment.to_string(),
                auth_status,
                scopes,
                token_expires_at: r.get(6)?,
                has_refresh_token: r.get::<_, i64>(7)? != 0,
                credential_store_backend: r.get(8)?,
                updated_at: r.get(9)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn switch_account(
        &mut self,
        environment: &str,
        account_identifier: &str,
    ) -> Result<DriveAccountStatus, DriveControlError> {
        let target = account_identifier.trim();
        if target.is_empty() || target.eq_ignore_ascii_case("default") {
            return Err(DriveControlError::PolicyViolation(
                "Valid account email or provider `sub` is required to switch accounts.".to_string(),
            ));
        }
        let found: Option<(String, String)> = self
            .conn
            .query_row(
                "
                SELECT account_email, auth_status
                FROM drive_accounts
                WHERE environment = ?1 AND os_user_id = ?2 AND (account_email = ?3 OR provider_sub = ?4)
                LIMIT 1
                ",
                params![environment, self.os_user_id, target.to_ascii_lowercase(), target],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((email, auth_status)) = found else {
            return Err(DriveControlError::NotAuthenticated(format!(
                "{environment} (account `{target}` not found for current OS user)"
            )));
        };
        if auth_status != "authenticated" {
            return Err(DriveControlError::NotAuthenticated(format!(
                "{environment} (account `{email}` is `{auth_status}`; re-authenticate with `cuprum auth login`)"
            )));
        }
        let now = Timestamp::now().to_string();
        let tx = self.conn.transaction()?;
        tx.execute(
            "UPDATE drive_accounts SET is_active = 0 WHERE environment = ?1 AND os_user_id = ?2",
            params![environment, self.os_user_id],
        )?;
        tx.execute(
            "UPDATE drive_accounts SET is_active = 1, updated_at = ?4 WHERE environment = ?1 AND os_user_id = ?2 AND account_email = ?3",
            params![environment, self.os_user_id, email, now],
        )?;
        tx.commit()?;
        self.account_status(environment)
    }

    pub fn account_status(
        &self,
        environment: &str,
    ) -> Result<DriveAccountStatus, DriveControlError> {
        let row = self
            .conn
            .query_row(
                "
                SELECT account_email, provider_sub, email_verified, display_name, auth_status,
                       scopes_json, token_expires_at, has_refresh_token, credential_store_backend, updated_at
                FROM drive_accounts
                WHERE environment = ?1 AND os_user_id = ?2 AND is_active = 1
                LIMIT 1
                ",
                params![environment, self.os_user_id],
                |r| {
                    let scopes_raw: String = r.get(5)?;
                    let scopes: Vec<String> = serde_json::from_str(&scopes_raw).unwrap_or_default();
                    let auth_status: String = r.get(4)?;
                    Ok(DriveAccountStatus {
                        connected: auth_status == "authenticated",
                        os_user_id: self.os_user_id.clone(),
                        provider_sub: r.get(1)?,
                        account_email: Some(r.get(0)?),
                        email_verified: r.get::<_, i64>(2)? != 0,
                        display_name: r.get(3)?,
                        environment: environment.to_string(),
                        auth_status,
                        scopes,
                        token_expires_at: r.get(6)?,
                        has_refresh_token: r.get::<_, i64>(7)? != 0,
                        credential_store_backend: r.get(8)?,
                        updated_at: r.get(9)?,
                    })
                },
            )
            .optional()?;

        Ok(row.unwrap_or_else(|| DriveAccountStatus {
            connected: false,
            os_user_id: self.os_user_id.clone(),
            provider_sub: None,
            account_email: None,
            email_verified: false,
            display_name: None,
            environment: environment.to_string(),
            auth_status: "disconnected".to_string(),
            scopes: vec![],
            token_expires_at: None,
            has_refresh_token: false,
            credential_store_backend: "none".to_string(),
            updated_at: None,
        }))
    }

    pub fn require_active_account(
        &self,
        environment: &str,
        requested_email: Option<&str>,
    ) -> Result<String, DriveControlError> {
        self.require_active_identity(environment, requested_email, None)
            .map(|(email, _sub)| email)
    }

    pub fn require_active_identity(
        &self,
        environment: &str,
        requested_email: Option<&str>,
        requested_sub: Option<&str>,
    ) -> Result<(String, Option<String>), DriveControlError> {
        let status = self.account_status(environment)?;
        let Some(active) = status.account_email else {
            return Err(DriveControlError::NotAuthenticated(environment.to_string()));
        };
        if !status.connected {
            return Err(DriveControlError::NotAuthenticated(environment.to_string()));
        }
        if let Some(req_email) = requested_email {
            if !req_email.trim().eq_ignore_ascii_case(&active) {
                return Err(DriveControlError::PolicyViolation(format!(
                    "Cross-account operation blocked: active account is `{active}`, request specified `{req_email}`."
                )));
            }
        }
        if let Some(req_sub) = requested_sub.filter(|s| !s.trim().is_empty()) {
            match status.provider_sub.as_deref() {
                Some(active_sub) if req_sub.trim() != active_sub => {
                    return Err(DriveControlError::PolicyViolation(format!(
                        "Cross-account operation blocked: active provider subject `{active_sub}` does not match `{req_sub}`."
                    )));
                }
                None => {
                    return Err(DriveControlError::PolicyViolation(format!(
                        "Cross-account operation blocked: active account lacks verified provider subject `{}`.",
                        req_sub.trim()
                    )));
                }
                _ => {}
            }
        }
        Ok((active, status.provider_sub))
    }

    pub fn resolve_account_identity(
        &self,
        environment: &str,
        target: Option<&str>,
    ) -> Result<Option<(String, Option<String>)>, DriveControlError> {
        if let Some(raw) = target.map(str::trim).filter(|s| !s.is_empty()) {
            return self
                .conn
                .query_row(
                    "SELECT account_email, provider_sub FROM drive_accounts WHERE environment = ?1 AND os_user_id = ?2 AND (LOWER(account_email) = LOWER(?3) OR provider_sub = ?3) LIMIT 1",
                    params![environment, self.os_user_id, raw],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)),
                )
                .optional()
                .map_err(DriveControlError::from);
        }
        let st = self.account_status(environment)?;
        Ok(st.account_email.map(|e| (e, st.provider_sub)))
    }

    pub fn disconnect(
        &mut self,
        environment: &str,
        account_email: Option<&str>,
    ) -> Result<DriveAccountStatus, DriveControlError> {
        let now = Timestamp::now().to_string();
        if let Some(raw) = account_email.map(str::trim).filter(|s| !s.is_empty()) {
            self.conn.execute(
                "UPDATE drive_accounts SET auth_status = 'disconnected', is_active = 0, updated_at = ?4 WHERE environment = ?1 AND os_user_id = ?2 AND (LOWER(account_email) = LOWER(?3) OR provider_sub = ?3)",
                params![environment, self.os_user_id, raw, now],
            )?;
        } else {
            self.conn.execute(
                "UPDATE drive_accounts SET auth_status = 'disconnected', is_active = 0, updated_at = ?3 WHERE environment = ?1 AND os_user_id = ?2 AND is_active = 1",
                params![environment, self.os_user_id, now],
            )?;
        }
        self.account_status(environment)
    }

    pub fn revoke_access(
        &mut self,
        environment: &str,
        account_email: Option<&str>,
    ) -> Result<DriveAccountStatus, DriveControlError> {
        let now = Timestamp::now().to_string();
        let target = if let Some(raw) = account_email.map(str::trim).filter(|s| !s.is_empty()) {
            Some(raw.to_string())
        } else {
            self.account_status(environment)?.account_email
        };
        if let Some(ident) = target {
            self.conn.execute(
                "UPDATE drive_accounts SET auth_status = 'revoked', has_refresh_token = 0, is_active = 0, updated_at = ?4 WHERE environment = ?1 AND os_user_id = ?2 AND (LOWER(account_email) = LOWER(?3) OR provider_sub = ?3)",
                params![environment, self.os_user_id, ident, now],
            )?;
            self.conn.execute(
                "UPDATE drive_folders SET validated = 0, updated_at = ?4 WHERE environment = ?1 AND os_user_id = ?2 AND (LOWER(account_email) = LOWER(?3) OR provider_sub = ?3)",
                params![environment, self.os_user_id, ident, now],
            )?;
        }
        self.account_status(environment)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn select_folder(
        &mut self,
        environment: &str,
        account_email: Option<&str>,
        folder_id: &str,
        folder_name: &str,
        folder_url: &str,
        selection_method: &str,
    ) -> Result<DriveFolderBinding, DriveControlError> {
        let (active, active_sub) =
            self.require_active_identity(environment, account_email, None)?;
        let existing_other: Option<String> = self
            .conn
            .query_row(
                "SELECT account_email FROM drive_folders WHERE environment = ?1 AND os_user_id = ?2 AND folder_id = ?3 AND account_email != ?4 LIMIT 1",
                params![environment, self.os_user_id, folder_id, active],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(other) = existing_other {
            return Err(DriveControlError::PolicyViolation(format!(
                "Folder `{folder_id}` is already bound to another builder account (`{other}`) on this workstation."
            )));
        }

        let now = Timestamp::now().to_string();
        self.conn.execute(
            "
            INSERT INTO drive_folders (
                environment, os_user_id, account_email, provider_sub, folder_id, folder_name, folder_url, selection_method,
                cuprum_root_id, subfolders_json, can_read, can_create, can_update, can_delete,
                sync_projects, sync_results, validated, initialized, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL, '{}', 0, 0, 0, 0, 0, 0, 0, 0, ?9)
            ON CONFLICT(environment, os_user_id, account_email) DO UPDATE SET
                provider_sub = COALESCE(excluded.provider_sub, drive_folders.provider_sub),
                folder_id = excluded.folder_id,
                folder_name = excluded.folder_name,
                folder_url = excluded.folder_url,
                selection_method = excluded.selection_method,
                validated = 0,
                initialized = 0,
                updated_at = excluded.updated_at
            ",
            params![
                environment,
                self.os_user_id,
                active,
                active_sub,
                folder_id,
                folder_name,
                folder_url,
                selection_method,
                now
            ],
        )?;
        self.get_folder_binding(environment, &active)?
            .ok_or_else(|| {
                DriveControlError::FolderError(
                    "Failed reading back selected folder binding".to_string(),
                )
            })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn validate_folder(
        &mut self,
        environment: &str,
        account_email: Option<&str>,
        folder_id: &str,
        can_read: bool,
        can_create: bool,
        can_update: bool,
        can_delete: bool,
        trashed: bool,
    ) -> Result<DriveFolderBinding, DriveControlError> {
        let active = self.require_active_account(environment, account_email)?;
        if trashed {
            return Err(DriveControlError::FolderError(format!(
                "Drive folder `{folder_id}` is trashed; select or restore a non-trashed folder."
            )));
        }
        if !can_read {
            return Err(DriveControlError::FolderError(format!(
                "Account `{active}` lacks read access on folder `{folder_id}`."
            )));
        }
        let now = Timestamp::now().to_string();
        let updated = self.conn.execute(
            "
            UPDATE drive_folders
            SET can_read = ?4, can_create = ?5, can_update = ?6, can_delete = ?7, validated = 1, updated_at = ?8
            WHERE environment = ?1 AND os_user_id = ?2 AND account_email = ?3 AND folder_id = ?9
            ",
            params![
                environment,
                self.os_user_id,
                active,
                if can_read { 1 } else { 0 },
                if can_create { 1 } else { 0 },
                if can_update { 1 } else { 0 },
                if can_delete { 1 } else { 0 },
                now,
                folder_id
            ],
        )?;
        if updated == 0 {
            return Err(DriveControlError::FolderError(format!(
                "Folder `{folder_id}` must be selected via google_select_folder before validation."
            )));
        }
        self.get_folder_binding(environment, &active)?
            .ok_or_else(|| {
                DriveControlError::FolderError("Missing validated folder binding".to_string())
            })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn initialize_folder(
        &mut self,
        environment: &str,
        account_email: Option<&str>,
        folder_id: &str,
        cuprum_root_id: &str,
        subfolders: &HashMap<String, String>,
        sync_projects: bool,
        sync_results: bool,
    ) -> Result<DriveFolderBinding, DriveControlError> {
        let active = self.require_active_account(environment, account_email)?;
        let binding = self
            .get_folder_binding(environment, &active)?
            .ok_or_else(|| DriveControlError::FolderError("No folder selected".to_string()))?;
        if binding.folder_id != folder_id || !binding.validated {
            return Err(DriveControlError::FolderError(format!(
                "Folder `{folder_id}` must be validated before initializing Cuprum structure."
            )));
        }
        let now = Timestamp::now().to_string();
        let sub_json = serde_json::to_string(subfolders)?;
        self.conn.execute(
            "
            UPDATE drive_folders
            SET cuprum_root_id = ?4, subfolders_json = ?5, sync_projects = ?6, sync_results = ?7, initialized = 1, updated_at = ?8
            WHERE environment = ?1 AND os_user_id = ?2 AND account_email = ?3 AND folder_id = ?9
            ",
            params![
                environment,
                self.os_user_id,
                active,
                cuprum_root_id,
                sub_json,
                if sync_projects { 1 } else { 0 },
                if sync_results { 1 } else { 0 },
                now,
                folder_id
            ],
        )?;
        self.get_folder_binding(environment, &active)?
            .ok_or_else(|| {
                DriveControlError::FolderError("Missing initialized folder binding".to_string())
            })
    }

    pub fn get_folder_binding(
        &self,
        environment: &str,
        account_email: &str,
    ) -> Result<Option<DriveFolderBinding>, DriveControlError> {
        let row = self
            .conn
            .query_row(
                "
                SELECT account_email, provider_sub, folder_id, folder_name, folder_url, selection_method,
                       cuprum_root_id, subfolders_json, can_read, can_create, can_update, can_delete,
                       sync_projects, sync_results, validated, initialized, updated_at
                FROM drive_folders
                WHERE environment = ?1 AND os_user_id = ?2 AND account_email = ?3
                ",
                params![environment, self.os_user_id, account_email],
                |r| {
                    let sub_raw: String = r.get(7)?;
                    let subfolders: HashMap<String, String> = serde_json::from_str(&sub_raw).unwrap_or_default();
                    Ok(DriveFolderBinding {
                        os_user_id: self.os_user_id.clone(),
                        provider_sub: r.get(1)?,
                        account_email: r.get(0)?,
                        environment: environment.to_string(),
                        folder_id: r.get(2)?,
                        folder_name: r.get(3)?,
                        folder_url: r.get(4)?,
                        selection_method: r.get(5)?,
                        cuprum_root_id: r.get(6)?,
                        subfolders,
                        can_read: r.get::<_, i64>(8)? != 0,
                        can_create: r.get::<_, i64>(9)? != 0,
                        can_update: r.get::<_, i64>(10)? != 0,
                        can_delete: r.get::<_, i64>(11)? != 0,
                        sync_projects: r.get::<_, i64>(12)? != 0,
                        sync_results: r.get::<_, i64>(13)? != 0,
                        validated: r.get::<_, i64>(14)? != 0,
                        initialized: r.get::<_, i64>(15)? != 0,
                        updated_at: r.get(16)?,
                    })
                },
            )
            .optional()?;
        Ok(row)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record_sync_run(
        &mut self,
        environment: &str,
        account_email: Option<&str>,
        direction: &str,
        folder_id: Option<&str>,
        uploaded_count: usize,
        downloaded_count: usize,
        local_pending_count: usize,
        remote_pending_count: usize,
        sync_status: &str,
        error_message: Option<&str>,
        conflicts: &[IncomingConflictInput],
        require_active_account: bool,
    ) -> Result<DriveSyncAuditRecord, DriveControlError> {
        let (resolved_email, resolved_sub) = if require_active_account {
            let (e, s) = self.require_active_identity(environment, account_email, None)?;
            (Some(e), s)
        } else {
            let email = account_email.map(|e| e.trim().to_ascii_lowercase());
            let active_sub = self.account_status(environment)?.provider_sub;
            (email, active_sub)
        };

        if let (Some(email), Some(fid)) = (resolved_email.as_deref(), folder_id) {
            if let Some(binding) = self.get_folder_binding(environment, email)? {
                if binding.folder_id != fid && !binding.subfolders.values().any(|v| v == fid) {
                    return Err(DriveControlError::PolicyViolation(format!(
                        "Folder `{fid}` does not belong to connected account `{email}`."
                    )));
                }
            }
        }

        let sync_id = Uuid::new_v4();
        let now = Timestamp::now().to_string();
        let os_user = self.os_user_id.clone();
        let tx = self.conn.transaction()?;
        tx.execute(
            "
            INSERT INTO drive_sync_history (
                sync_id, environment, os_user_id, provider_sub, account_email, direction, folder_id,
                uploaded_count, downloaded_count, conflict_count,
                local_pending_count, remote_pending_count, sync_status, error_message, recorded_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
            ",
            params![
                sync_id.to_string(),
                environment,
                os_user,
                resolved_sub,
                resolved_email,
                direction,
                folder_id,
                uploaded_count as i64,
                downloaded_count as i64,
                conflicts.len() as i64,
                local_pending_count as i64,
                remote_pending_count as i64,
                sync_status,
                error_message,
                now
            ],
        )?;

        let conflict_owner = resolved_email
            .clone()
            .unwrap_or_else(|| "legacy".to_string());
        for c in conflicts {
            let cid = Uuid::new_v4().to_string();
            tx.execute(
                "
                INSERT INTO drive_conflicts (
                    conflict_id, environment, os_user_id, provider_sub, account_email, logical_path, drive_file_id,
                    local_sha256, remote_sha256, preserved_remote_path, resolution, resolved, detected_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, NULL, 0, ?11)
                ",
                params![
                    cid,
                    environment,
                    os_user,
                    resolved_sub,
                    conflict_owner,
                    c.logical_path,
                    c.drive_file_id,
                    c.local_sha256,
                    c.remote_sha256,
                    c.preserved_remote_path,
                    now
                ],
            )?;
        }
        tx.commit()?;

        Ok(DriveSyncAuditRecord {
            sync_id,
            direction: direction.to_string(),
            folder_id: folder_id.map(ToString::to_string),
            os_user_id: os_user,
            provider_sub: resolved_sub,
            account_email: resolved_email,
            uploaded_count,
            downloaded_count,
            conflict_count: conflicts.len(),
            sync_status: sync_status.to_string(),
            error_message: error_message.map(ToString::to_string),
            recorded_at: now,
        })
    }

    pub fn sync_status(
        &self,
        environment: &str,
    ) -> Result<DriveSyncStatusReport, DriveControlError> {
        let acct = self.account_status(environment)?;
        let binding = match acct.account_email.as_deref() {
            Some(email) => self.get_folder_binding(environment, email)?,
            None => None,
        };
        struct LastSyncRow {
            recorded_at: String,
            sync_status: String,
            local_pending: i64,
            remote_pending: i64,
            error_message: Option<String>,
        }
        let (last_row, unresolved): (Option<LastSyncRow>, i64) = if let Some(active_email) =
            acct.account_email.as_deref()
        {
            let row = self
                    .conn
                    .query_row(
                        "
                        SELECT recorded_at, sync_status, local_pending_count, remote_pending_count, error_message
                        FROM drive_sync_history
                        WHERE environment = ?1 AND os_user_id = ?2 AND account_email = ?3
                        ORDER BY rowid DESC LIMIT 1
                        ",
                        params![environment, self.os_user_id, active_email],
                        |r| {
                            Ok(LastSyncRow {
                                recorded_at: r.get(0)?,
                                sync_status: r.get(1)?,
                                local_pending: r.get(2)?,
                                remote_pending: r.get(3)?,
                                error_message: r.get(4)?,
                            })
                        },
                    )
                    .optional()?;
            let cnt: i64 = self.conn.query_row(
                    "SELECT COUNT(*) FROM drive_conflicts WHERE environment = ?1 AND os_user_id = ?2 AND account_email = ?3 AND resolved = 0",
                    params![environment, self.os_user_id, active_email],
                    |r| r.get(0),
                )?;
            (row, cnt)
        } else {
            (None, 0)
        };

        let (last_sync_at, last_sync_status, local_pending, remote_pending, last_error) =
            match last_row {
                Some(r) => (
                    Some(r.recorded_at),
                    Some(r.sync_status),
                    r.local_pending as usize,
                    r.remote_pending as usize,
                    r.error_message,
                ),
                None => (None, None, 0, 0, None),
            };

        Ok(DriveSyncStatusReport {
            connected: acct.connected,
            os_user_id: acct.os_user_id,
            provider_sub: acct.provider_sub,
            account_email: acct.account_email,
            environment: environment.to_string(),
            auth_status: acct.auth_status,
            folder_id: binding.as_ref().map(|b| b.folder_id.clone()),
            folder_name: binding.as_ref().map(|b| b.folder_name.clone()),
            folder_validated: binding.as_ref().map(|b| b.validated).unwrap_or(false),
            folder_initialized: binding.as_ref().map(|b| b.initialized).unwrap_or(false),
            last_sync_at,
            last_sync_status,
            local_pending_count: local_pending,
            remote_pending_count: remote_pending,
            unresolved_conflicts: unresolved as usize,
            last_error,
            sync_projects: binding.as_ref().map(|b| b.sync_projects).unwrap_or(false),
            sync_results: binding.as_ref().map(|b| b.sync_results).unwrap_or(false),
        })
    }

    pub fn sync_history(
        &self,
        environment: &str,
        limit: usize,
    ) -> Result<Vec<DriveSyncAuditRecord>, DriveControlError> {
        let active = self.account_status(environment)?;
        let Some(active_email) = active.account_email else {
            return Ok(Vec::new());
        };
        let mut stmt = self.conn.prepare(
            "
            SELECT sync_id, direction, folder_id, os_user_id, provider_sub, account_email, uploaded_count, downloaded_count,
                   conflict_count, sync_status, error_message, recorded_at
            FROM drive_sync_history
            WHERE environment = ?1 AND os_user_id = ?2 AND account_email = ?3
            ORDER BY rowid DESC
            LIMIT ?4
            ",
        )?;
        let rows = stmt.query_map(
            params![environment, self.os_user_id, active_email, limit as i64],
            |r| {
                let sid_str: String = r.get(0)?;
                Ok(DriveSyncAuditRecord {
                    sync_id: Uuid::parse_str(&sid_str).unwrap_or_else(|_| Uuid::nil()),
                    direction: r.get(1)?,
                    folder_id: r.get(2)?,
                    os_user_id: r.get(3)?,
                    provider_sub: r.get(4)?,
                    account_email: r.get(5)?,
                    uploaded_count: r.get::<_, i64>(6)? as usize,
                    downloaded_count: r.get::<_, i64>(7)? as usize,
                    conflict_count: r.get::<_, i64>(8)? as usize,
                    sync_status: r.get(9)?,
                    error_message: r.get(10)?,
                    recorded_at: r.get(11)?,
                })
            },
        )?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn upsert_sync_entry(
        &mut self,
        rec: &DriveSyncEntryRecord,
    ) -> Result<(), DriveControlError> {
        let email = rec.account_email.trim().to_ascii_lowercase();
        self.conn.execute(
            "
            INSERT INTO drive_sync_entries (
                environment, account_email, logical_path, drive_file_id, parent_folder_id, local_sha256,
                remote_sha256, local_mtime, remote_mtime, last_sync_at, sync_status, file_version
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
            ON CONFLICT(environment, account_email, logical_path) DO UPDATE SET
                drive_file_id = excluded.drive_file_id,
                parent_folder_id = excluded.parent_folder_id,
                local_sha256 = excluded.local_sha256,
                remote_sha256 = excluded.remote_sha256,
                local_mtime = excluded.local_mtime,
                remote_mtime = excluded.remote_mtime,
                last_sync_at = excluded.last_sync_at,
                sync_status = excluded.sync_status,
                file_version = excluded.file_version
            ",
            params![
                rec.environment,
                email,
                rec.logical_path,
                rec.drive_file_id,
                rec.parent_folder_id,
                rec.local_sha256,
                rec.remote_sha256,
                rec.local_mtime,
                rec.remote_mtime,
                rec.last_sync_at,
                rec.sync_status,
                rec.file_version
            ],
        )?;
        Ok(())
    }

    pub fn list_sync_entries(
        &self,
        environment: &str,
    ) -> Result<Vec<DriveSyncEntryRecord>, DriveControlError> {
        self.list_sync_entries_scoped(environment, None)
    }

    pub fn list_sync_entries_for_account(
        &self,
        environment: &str,
        account_email: &str,
    ) -> Result<Vec<DriveSyncEntryRecord>, DriveControlError> {
        self.list_sync_entries_scoped(environment, Some(account_email))
    }

    fn list_sync_entries_scoped(
        &self,
        environment: &str,
        account_email: Option<&str>,
    ) -> Result<Vec<DriveSyncEntryRecord>, DriveControlError> {
        let normalized_email = account_email.map(|e| e.trim().to_ascii_lowercase());
        let mut stmt = if normalized_email.is_some() {
            self.conn.prepare(
                "SELECT environment, account_email, logical_path, drive_file_id, parent_folder_id, local_sha256, remote_sha256, local_mtime, remote_mtime, last_sync_at, sync_status, file_version FROM drive_sync_entries WHERE environment = ?1 AND account_email = ?2 ORDER BY logical_path ASC",
            )?
        } else {
            self.conn.prepare(
                "SELECT environment, account_email, logical_path, drive_file_id, parent_folder_id, local_sha256, remote_sha256, local_mtime, remote_mtime, last_sync_at, sync_status, file_version FROM drive_sync_entries WHERE environment = ?1 ORDER BY account_email ASC, logical_path ASC",
            )?
        };
        let map_row = |r: &rusqlite::Row<'_>| {
            Ok(DriveSyncEntryRecord {
                environment: r.get(0)?,
                account_email: r.get(1)?,
                logical_path: r.get(2)?,
                drive_file_id: r.get(3)?,
                parent_folder_id: r.get(4)?,
                local_sha256: r.get(5)?,
                remote_sha256: r.get(6)?,
                local_mtime: r.get(7)?,
                remote_mtime: r.get(8)?,
                last_sync_at: r.get(9)?,
                sync_status: r.get(10)?,
                file_version: r.get(11)?,
            })
        };
        let mut out = Vec::new();
        if let Some(email) = normalized_email.as_deref() {
            let rows = stmt.query_map(params![environment, email], map_row)?;
            for row in rows {
                out.push(row?);
            }
        } else {
            let rows = stmt.query_map(params![environment], map_row)?;
            for row in rows {
                out.push(row?);
            }
        }
        Ok(out)
    }

    pub fn record_sync_checkpoint(
        &mut self,
        cp: &DriveSyncCheckpointRecord,
    ) -> Result<(), DriveControlError> {
        let email = cp.account_email.trim().to_ascii_lowercase();
        self.conn.execute(
            "
            INSERT INTO drive_sync_checkpoints (environment, account_email, target_subfolder, logical_path, operation, status, updated_at)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
            ON CONFLICT(environment, account_email, target_subfolder, logical_path) DO UPDATE SET
                operation = excluded.operation,
                status = excluded.status,
                updated_at = excluded.updated_at
            ",
            params![
                cp.environment,
                email,
                cp.target_subfolder,
                cp.logical_path,
                cp.operation,
                cp.status,
                cp.updated_at
            ],
        )?;
        Ok(())
    }

    pub fn list_conflicts(
        &self,
        environment: &str,
        include_resolved: bool,
    ) -> Result<Vec<DriveConflictRecord>, DriveControlError> {
        let active = self.account_status(environment)?;
        let Some(active_email) = active.account_email else {
            return Ok(Vec::new());
        };
        let sql = if include_resolved {
            "SELECT conflict_id, os_user_id, provider_sub, account_email, logical_path, drive_file_id, local_sha256, remote_sha256, preserved_remote_path, resolution, resolved, detected_at FROM drive_conflicts WHERE environment = ?1 AND os_user_id = ?2 AND account_email = ?3 ORDER BY rowid DESC"
        } else {
            "SELECT conflict_id, os_user_id, provider_sub, account_email, logical_path, drive_file_id, local_sha256, remote_sha256, preserved_remote_path, resolution, resolved, detected_at FROM drive_conflicts WHERE environment = ?1 AND os_user_id = ?2 AND account_email = ?3 AND resolved = 0 ORDER BY rowid DESC"
        };
        let mut stmt = self.conn.prepare(sql)?;
        let rows = stmt.query_map(params![environment, self.os_user_id, active_email], |r| {
            Ok(DriveConflictRecord {
                conflict_id: r.get(0)?,
                os_user_id: r.get(1)?,
                provider_sub: r.get(2)?,
                account_email: r.get(3)?,
                logical_path: r.get(4)?,
                drive_file_id: r.get(5)?,
                local_sha256: r.get(6)?,
                remote_sha256: r.get(7)?,
                preserved_remote_path: r.get(8)?,
                resolution: r.get(9)?,
                resolved: r.get::<_, i64>(10)? != 0,
                detected_at: r.get(11)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn resolve_conflict(
        &mut self,
        environment: &str,
        conflict_id: &str,
        resolution: &str,
    ) -> Result<DriveConflictRecord, DriveControlError> {
        if !matches!(resolution, "keep_local" | "keep_remote" | "keep_both") {
            return Err(DriveControlError::PolicyViolation(format!(
                "Invalid conflict resolution `{resolution}`; expected keep_local, keep_remote, or keep_both."
            )));
        }
        let active_email = self.require_active_account(environment, None)?;
        let updated = self.conn.execute(
            "UPDATE drive_conflicts SET resolution = ?4, resolved = 1 WHERE environment = ?1 AND os_user_id = ?2 AND account_email = ?3 AND conflict_id = ?5",
            params![environment, self.os_user_id, active_email, resolution, conflict_id],
        )?;
        if updated == 0 {
            return Err(DriveControlError::ConflictNotFound(conflict_id.to_string()));
        }
        self.conn
            .query_row(
                "SELECT conflict_id, os_user_id, provider_sub, account_email, logical_path, drive_file_id, local_sha256, remote_sha256, preserved_remote_path, resolution, resolved, detected_at FROM drive_conflicts WHERE conflict_id = ?1",
                params![conflict_id],
                |r| {
                    Ok(DriveConflictRecord {
                        conflict_id: r.get(0)?,
                        os_user_id: r.get(1)?,
                        provider_sub: r.get(2)?,
                        account_email: r.get(3)?,
                        logical_path: r.get(4)?,
                        drive_file_id: r.get(5)?,
                        local_sha256: r.get(6)?,
                        remote_sha256: r.get(7)?,
                        preserved_remote_path: r.get(8)?,
                        resolution: r.get(9)?,
                        resolved: r.get::<_, i64>(10)? != 0,
                        detected_at: r.get(11)?,
                    })
                },
            )
            .map_err(DriveControlError::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_secret_rejection_cross_account_isolation_and_conflict_lifecycle() {
        let mut store = DriveControlStore::open(None).expect("open memory drive store");

        let bad =
            serde_json::json!({"account_email": "alice@example.com", "access_token": "secret"});
        assert!(matches!(
            ensure_no_secret_fields(&bad),
            Err(DriveControlError::PolicyViolation(_))
        ));

        let started = store
            .auth_start(
                "prod",
                &["https://www.googleapis.com/auth/drive.file".into()],
                true,
            )
            .expect("auth start");
        let sid = started["session_id"].as_str().unwrap();

        let acct_a = store
            .auth_complete(
                "prod",
                Some(sid),
                "alice@example.com",
                Some("Alice"),
                &["https://www.googleapis.com/auth/drive.file".into()],
                None,
                true,
                "windows_dpapi",
            )
            .expect("complete alice");
        assert!(acct_a.connected);
        assert_eq!(acct_a.account_email.as_deref(), Some("alice@example.com"));

        store
            .select_folder(
                "prod",
                Some("alice@example.com"),
                "fld_alice_1234",
                "Cuprum",
                "https://drive.google.com/drive/folders/fld_alice_1234",
                "picker",
            )
            .expect("select folder");

        // Switch active user to Bob and ensure Bob cannot hijack Alice's folder binding
        store
            .auth_complete(
                "prod",
                None,
                "bob@example.com",
                Some("Bob"),
                &["https://www.googleapis.com/auth/drive.file".into()],
                None,
                true,
                "windows_dpapi",
            )
            .expect("complete bob");

        let hijack = store.select_folder(
            "prod",
            Some("bob@example.com"),
            "fld_alice_1234",
            "Cuprum",
            "https://drive.google.com/drive/folders/fld_alice_1234",
            "manual_url",
        );
        assert!(matches!(hijack, Err(DriveControlError::PolicyViolation(_))));

        // Conflict creation & resolution for Bob
        let mut subs = HashMap::new();
        subs.insert("registry".into(), "sub_reg_1".into());
        store
            .select_folder(
                "prod",
                Some("bob@example.com"),
                "fld_bob_5678",
                "Cuprum",
                "https://drive.google.com/drive/folders/fld_bob_5678",
                "picker",
            )
            .expect("select bob folder");
        store
            .validate_folder(
                "prod",
                Some("bob@example.com"),
                "fld_bob_5678",
                true,
                true,
                true,
                false,
                false,
            )
            .expect("validate");
        store
            .initialize_folder(
                "prod",
                Some("bob@example.com"),
                "fld_bob_5678",
                "root_bob",
                &subs,
                false,
                false,
            )
            .expect("init");

        let sync_rec = store
            .record_sync_run(
                "prod",
                Some("bob@example.com"),
                "bidirectional",
                Some("fld_bob_5678"),
                1,
                1,
                0,
                0,
                "completed_with_conflicts",
                None,
                &[IncomingConflictInput {
                    logical_path: "registry/electronics-tools.json".into(),
                    drive_file_id: Some("file_1".into()),
                    local_sha256: Some("abc".into()),
                    remote_sha256: Some("def".into()),
                    preserved_remote_path: "electronics-tools.remote_conflict.json".into(),
                }],
                true,
            )
            .expect("record sync");
        assert_eq!(sync_rec.conflict_count, 1);

        let conflicts = store.list_conflicts("prod", false).expect("list conflicts");
        assert_eq!(conflicts.len(), 1);
        let resolved = store
            .resolve_conflict("prod", &conflicts[0].conflict_id, "keep_both")
            .expect("resolve");
        assert!(resolved.resolved);
        assert_eq!(store.sync_history("prod", 10).unwrap().len(), 1);

        store
            .upsert_sync_entry(&DriveSyncEntryRecord {
                environment: "prod".into(),
                account_email: "alice@example.com".into(),
                logical_path: "registry/electronics-tools.json".into(),
                drive_file_id: Some("fid_alice_1".into()),
                parent_folder_id: Some("fld_alice_1234".into()),
                local_sha256: Some("sha_a".into()),
                remote_sha256: Some("sha_a".into()),
                local_mtime: None,
                remote_mtime: None,
                last_sync_at: None,
                sync_status: "synced".into(),
                file_version: "1".into(),
            })
            .expect("upsert alice sync entry");
        store
            .upsert_sync_entry(&DriveSyncEntryRecord {
                environment: "prod".into(),
                account_email: "bob@example.com".into(),
                logical_path: "registry/electronics-tools.json".into(),
                drive_file_id: Some("fid_bob_1".into()),
                parent_folder_id: Some("fld_bob_5678".into()),
                local_sha256: Some("sha_b".into()),
                remote_sha256: Some("sha_b".into()),
                local_mtime: None,
                remote_mtime: None,
                last_sync_at: None,
                sync_status: "synced".into(),
                file_version: "2".into(),
            })
            .expect("upsert bob sync entry");
        let alice_entries = store
            .list_sync_entries_for_account("prod", "alice@example.com")
            .unwrap();
        let bob_entries = store
            .list_sync_entries_for_account("prod", "bob@example.com")
            .unwrap();
        assert_eq!(alice_entries.len(), 1);
        assert_eq!(bob_entries.len(), 1);
        assert_eq!(
            alice_entries[0].drive_file_id.as_deref(),
            Some("fid_alice_1")
        );
        assert_eq!(bob_entries[0].drive_file_id.as_deref(), Some("fid_bob_1"));
    }

    #[test]
    fn migrates_legacy_sync_tables_to_account_scoped_schema() {
        let tmp = std::env::temp_dir().join(format!("cuprum-drive-mig-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let db = tmp.join("legacy_drive.sqlite");
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute_batch(
                "
                CREATE TABLE drive_sync_entries (
                    environment TEXT NOT NULL,
                    logical_path TEXT NOT NULL,
                    drive_file_id TEXT,
                    parent_folder_id TEXT,
                    local_sha256 TEXT,
                    remote_sha256 TEXT,
                    local_mtime TEXT,
                    remote_mtime TEXT,
                    last_sync_at TEXT,
                    sync_status TEXT NOT NULL,
                    file_version TEXT NOT NULL,
                    PRIMARY KEY (environment, logical_path)
                );
                INSERT INTO drive_sync_entries VALUES (
                    'prod', 'registry/electronics-tools.json', 'fid_legacy', 'fld_legacy',
                    'abc', 'abc', NULL, NULL, NULL, 'synced', '1'
                );
                CREATE TABLE drive_sync_checkpoints (
                    environment TEXT NOT NULL,
                    target_subfolder TEXT NOT NULL,
                    logical_path TEXT NOT NULL,
                    operation TEXT NOT NULL,
                    status TEXT NOT NULL,
                    updated_at TEXT NOT NULL,
                    PRIMARY KEY (environment, target_subfolder, logical_path)
                );
                INSERT INTO drive_sync_checkpoints VALUES (
                    'prod', 'registry', 'electronics-tools.json', 'upload', 'done', '2026-12-01T00:00:00Z'
                );
                ",
            )
            .unwrap();
        }
        let mut store = DriveControlStore::open(Some(&db)).expect("migrate legacy tables");
        let entries = store.list_sync_entries("prod").unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].drive_file_id.as_deref(), Some("fid_legacy"));
        assert_eq!(entries[0].account_email, "");

        store
            .upsert_sync_entry(&DriveSyncEntryRecord {
                environment: "prod".into(),
                account_email: "Alice@Example.com".into(),
                logical_path: "registry/electronics-tools.json".into(),
                drive_file_id: Some("fid_alice".into()),
                parent_folder_id: Some("fld_a".into()),
                local_sha256: Some("def".into()),
                remote_sha256: None,
                local_mtime: None,
                remote_mtime: None,
                last_sync_at: None,
                sync_status: "synced".into(),
                file_version: "2".into(),
            })
            .unwrap();
        assert_eq!(
            store
                .list_sync_entries_for_account("prod", "alice@example.com")
                .unwrap()
                .len(),
            1
        );
        drop(store);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn provider_sub_email_change_updates_sync_entries_without_sql_error() {
        let mut store = DriveControlStore::open(None).unwrap();
        store
            .auth_complete_with_identity(
                "prod",
                None,
                "old@example.com",
                Some("sub-999"),
                true,
                Some("Alice"),
                &["https://www.googleapis.com/auth/drive.file".into()],
                None,
                true,
                "EncryptedLocal",
            )
            .unwrap();
        store
            .upsert_sync_entry(&DriveSyncEntryRecord {
                environment: "prod".into(),
                account_email: "old@example.com".into(),
                logical_path: "projects/sample.txt".into(),
                drive_file_id: Some("fid1".into()),
                parent_folder_id: Some("fld1".into()),
                local_sha256: Some("abc".into()),
                remote_sha256: Some("abc".into()),
                local_mtime: None,
                remote_mtime: None,
                last_sync_at: None,
                sync_status: "synced".into(),
                file_version: "1".into(),
            })
            .unwrap();
        store
            .record_sync_checkpoint(&DriveSyncCheckpointRecord {
                environment: "prod".into(),
                account_email: "old@example.com".into(),
                target_subfolder: "projects".into(),
                logical_path: "projects/sample.txt".into(),
                operation: "upload".into(),
                status: "completed".into(),
                updated_at: "2026-12-20T00:00:00Z".into(),
            })
            .unwrap();
        store
            .auth_complete_with_identity(
                "prod",
                None,
                "new@example.com",
                Some("sub-999"),
                true,
                Some("Alice"),
                &["https://www.googleapis.com/auth/drive.file".into()],
                None,
                true,
                "EncryptedLocal",
            )
            .unwrap();
        assert_eq!(
            store
                .list_sync_entries_for_account("prod", "new@example.com")
                .unwrap()
                .len(),
            1
        );
    }
}
