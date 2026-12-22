//! Versioned SQLite schema migrations with pre-migration backups (never destroys user data).

use jiff::Timestamp;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use thiserror::Error;

pub const CURRENT_SCHEMA_VERSION: i64 = 20;

#[derive(Debug, Error)]
pub enum MigrationError {
    #[error("I/O error during SQLite migration: {0}")]
    Io(#[from] std::io::Error),
    #[error("SQLite error during migration: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("Registry error during legacy migration: {0}")]
    Registry(String),
    #[error(
        "Incompatible SQLite schema version `{found}` exceeds supported version `{supported}`"
    )]
    IncompatibleSchemaVersion { found: i64, supported: i64 },
    #[error("SQLite integrity check failed: {0}")]
    IntegrityFailed(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MigrationReport {
    pub previous_version: i64,
    pub current_version: i64,
    pub applied_versions: Vec<i64>,
    pub pre_migration_backup: Option<PathBuf>,
}

pub fn backup_sqlite_before_migration(
    db_path: &Path,
    backups_dir: &Path,
) -> Result<Option<PathBuf>, MigrationError> {
    if !db_path.exists() {
        return Ok(None);
    }
    std::fs::create_dir_all(backups_dir)?;
    let ts = Timestamp::now().strftime("%Y%m%dT%H%M%SZ").to_string();
    let stem = db_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("cuprum");
    let backup_path = backups_dir.join(format!("{stem}.pre_migration.{ts}.sqlite"));
    std::fs::copy(db_path, &backup_path)?;
    Ok(Some(backup_path))
}

pub fn verify_sqlite_quick_check(conn: &Connection) -> Result<(), MigrationError> {
    let status: String = conn.query_row("PRAGMA quick_check(1)", [], |r| r.get(0))?;
    if !status.eq_ignore_ascii_case("ok") {
        return Err(MigrationError::IntegrityFailed(status));
    }
    Ok(())
}

pub fn configure_sqlite_pragmas(conn: &Connection) -> Result<(), MigrationError> {
    conn.execute_batch(
        "PRAGMA foreign_keys = ON;
         PRAGMA busy_timeout = 5000;
         PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;",
    )?;
    Ok(())
}

pub fn apply_migrations(
    conn: &Connection,
    db_path: Option<&Path>,
    backups_dir: Option<&Path>,
) -> Result<MigrationReport, MigrationError> {
    if db_path.is_some_and(|p| p.metadata().map(|m| m.len() > 0).unwrap_or(false)) {
        verify_sqlite_quick_check(conn)?;
    }
    configure_sqlite_pragmas(conn)?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            version INTEGER PRIMARY KEY,
            description TEXT NOT NULL,
            applied_at TEXT NOT NULL
        );",
    )?;
    let prev: i64 = conn.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
        [],
        |r| r.get(0),
    )?;
    if prev > CURRENT_SCHEMA_VERSION {
        return Err(MigrationError::IncompatibleSchemaVersion {
            found: prev,
            supported: CURRENT_SCHEMA_VERSION,
        });
    }

    let mut backup = None;
    if prev < CURRENT_SCHEMA_VERSION {
        if let (Some(p), Some(bdir)) = (db_path, backups_dir) {
            backup = backup_sqlite_before_migration(p, bdir)?;
        }
    }

    let mut applied = Vec::new();
    let now = Timestamp::now().to_string();

    if prev < 1 {
        let tx = conn.unchecked_transaction()?;
        tx.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS system_config (
                key TEXT PRIMARY KEY,
                value_json TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS tool_installations (
                tool_id TEXT PRIMARY KEY,
                installed_version TEXT,
                approved_version TEXT,
                container_image TEXT NOT NULL,
                image_digest TEXT,
                dependencies_json TEXT NOT NULL DEFAULT '[]',
                installation_source TEXT,
                install_state TEXT NOT NULL,
                update_state TEXT NOT NULL,
                project_associations_json TEXT NOT NULL DEFAULT '[]',
                installed_edition TEXT,
                verified_at TEXT
            );
            CREATE TABLE IF NOT EXISTS container_images (
                image_name TEXT NOT NULL,
                tag TEXT NOT NULL,
                digest TEXT NOT NULL,
                podman_version TEXT,
                size_bytes INTEGER,
                built_at TEXT NOT NULL,
                PRIMARY KEY (image_name, tag)
            );
            ",
        )?;
        tx.execute(
            "INSERT INTO schema_migrations (version, description, applied_at) VALUES (1, 'config, tool_installations, container_images', ?1)",
            params![now],
        )?;
        tx.commit()?;
        applied.push(1);
    }

    if prev < 2 {
        let tx = conn.unchecked_transaction()?;
        tx.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS sessions (
                session_id TEXT PRIMARY KEY,
                hostname TEXT NOT NULL,
                debian_release TEXT,
                architecture TEXT NOT NULL,
                timezone TEXT NOT NULL,
                account_email TEXT,
                started_at TEXT NOT NULL,
                ended_at TEXT,
                clean_shutdown INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE IF NOT EXISTS activity_events (
                event_id INTEGER PRIMARY KEY AUTOINCREMENT,
                session_id TEXT NOT NULL,
                level TEXT NOT NULL,
                component TEXT NOT NULL,
                event_type TEXT NOT NULL,
                message TEXT NOT NULL,
                payload_json TEXT NOT NULL DEFAULT '{}',
                created_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS job_provenance (
                job_id TEXT PRIMARY KEY,
                session_id TEXT NOT NULL,
                tool_id TEXT NOT NULL,
                tool_version TEXT,
                execution_environment TEXT NOT NULL,
                container_id TEXT,
                container_image TEXT,
                image_digest TEXT,
                podman_version TEXT,
                dependencies_json TEXT NOT NULL DEFAULT '[]',
                execution_config_json TEXT NOT NULL DEFAULT '{}',
                hardware_json TEXT NOT NULL DEFAULT '{}',
                inputs_json TEXT NOT NULL DEFAULT '[]',
                outputs_json TEXT NOT NULL DEFAULT '[]',
                exit_code INTEGER NOT NULL,
                completed_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS backups (
                backup_id TEXT PRIMARY KEY,
                session_id TEXT NOT NULL,
                archive_path TEXT NOT NULL,
                archive_sha256 TEXT NOT NULL,
                manifest_json TEXT NOT NULL,
                drive_file_id TEXT,
                verified INTEGER NOT NULL DEFAULT 1,
                created_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS restore_history (
                restore_id TEXT PRIMARY KEY,
                archive_path TEXT NOT NULL,
                archive_sha256 TEXT NOT NULL,
                restored_workspace TEXT NOT NULL,
                status TEXT NOT NULL,
                restored_at TEXT NOT NULL
            );
            ",
        )?;
        tx.execute(
            "INSERT INTO schema_migrations (version, description, applied_at) VALUES (2, 'sessions, activity_events, job_provenance, backups, restore_history', ?1)",
            params![now],
        )?;
        tx.commit()?;
        applied.push(2);
    }

    if prev < 3 {
        let tx = conn.unchecked_transaction()?;
        tx.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS projects (
                project_id TEXT PRIMARY KEY,
                name TEXT NOT NULL UNIQUE,
                root_path TEXT NOT NULL,
                description TEXT NOT NULL DEFAULT '',
                primary_tool_id TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS project_tools (
                project_id TEXT NOT NULL,
                tool_id TEXT NOT NULL,
                associated_at TEXT NOT NULL,
                PRIMARY KEY (project_id, tool_id)
            );
            ",
        )?;
        tx.execute(
            "INSERT INTO schema_migrations (version, description, applied_at) VALUES (3, 'projects, project_tools', ?1)",
            params![now],
        )?;
        tx.commit()?;
        applied.push(3);
    }

    if prev < 4 {
        let tx = conn.unchecked_transaction()?;
        tx.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS tool_version_state (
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
            ",
        )?;
        tx.execute(
            "INSERT INTO schema_migrations (version, description, applied_at) VALUES (4, 'tool_version_state, version_discovery_runs, tool_update_history', ?1)",
            params![now],
        )?;
        tx.commit()?;
        applied.push(4);
    }

    if prev < 5 {
        let tx = conn.unchecked_transaction()?;
        tx.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS storage_reservations (
                reservation_id TEXT PRIMARY KEY,
                bucket TEXT NOT NULL,
                bytes INTEGER NOT NULL,
                reason TEXT NOT NULL DEFAULT '',
                created_at TEXT NOT NULL
            );
            ",
        )?;
        let has_prov_uid = {
            let mut stmt = tx.prepare("PRAGMA table_info(job_provenance)")?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
            let mut found = false;
            for r in rows {
                if r?.eq_ignore_ascii_case("os_user_id") {
                    found = true;
                }
            }
            found
        };
        if !has_prov_uid {
            tx.execute(
                "ALTER TABLE job_provenance ADD COLUMN os_user_id TEXT NOT NULL DEFAULT ''",
                [],
            )?;
        }
        tx.execute(
            "INSERT INTO schema_migrations (version, description, applied_at) VALUES (5, 'storage_reservations, job_provenance os_user_id', ?1)",
            params![now],
        )?;
        tx.commit()?;
        applied.push(5);
    }

    if prev < 6 {
        let tx = conn.unchecked_transaction()?;
        tx.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS admin_profiles (
                user_id TEXT PRIMARY KEY,
                os_user_id TEXT NOT NULL,
                username TEXT NOT NULL,
                email TEXT NOT NULL,
                provider_sub TEXT NOT NULL,
                authentication_status TEXT NOT NULL,
                drive_folder_id TEXT NOT NULL,
                drive_file_id TEXT,
                sync_status TEXT NOT NULL,
                config_sha256 TEXT NOT NULL,
                backup_sha256 TEXT,
                last_sync_at TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                UNIQUE(os_user_id, username)
            );
            ",
        )?;
        tx.execute(
            "INSERT INTO schema_migrations (version, description, applied_at) VALUES (6, 'admin_profiles per-os-user registration metadata', ?1)",
            params![now],
        )?;
        tx.commit()?;
        applied.push(6);
    }

    if prev < 7 {
        let tx = conn.unchecked_transaction()?;
        let has_edition_col = {
            let mut stmt = tx.prepare("PRAGMA table_info(tool_installations)")?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
            let mut found = false;
            for r in rows {
                if r?.eq_ignore_ascii_case("installed_edition") {
                    found = true;
                }
            }
            found
        };
        if !has_edition_col {
            tx.execute(
                "ALTER TABLE tool_installations ADD COLUMN installed_edition TEXT",
                [],
            )?;
        }
        tx.execute(
            "INSERT INTO schema_migrations (version, description, applied_at) VALUES (7, 'tool_installations installed_edition column', ?1)",
            params![now],
        )?;
        tx.commit()?;
        applied.push(7);
    }

    if prev < 8 {
        let tx = conn.unchecked_transaction()?;
        for col_sql in [
            "ALTER TABLE tool_installations ADD COLUMN host_architecture TEXT",
            "ALTER TABLE tool_installations ADD COLUMN execution_architecture TEXT",
            "ALTER TABLE tool_installations ADD COLUMN target_architecture TEXT",
            "ALTER TABLE tool_installations ADD COLUMN package_architecture TEXT",
            "ALTER TABLE tool_installations ADD COLUMN image_architecture TEXT",
            "ALTER TABLE tool_installations ADD COLUMN build_target_triple TEXT",
        ] {
            let _ = tx.execute(col_sql, []);
        }
        tx.execute(
            "INSERT INTO schema_migrations (version, description, applied_at) VALUES (8, 'tool_installations architecture metadata columns', ?1)",
            params![now],
        )?;
        tx.commit()?;
        applied.push(8);
    }

    if prev < 9 {
        let tx = conn.unchecked_transaction()?;
        for col_sql in [
            "ALTER TABLE tool_installations ADD COLUMN host_distro_id TEXT",
            "ALTER TABLE tool_installations ADD COLUMN host_distro_family TEXT",
            "ALTER TABLE tool_installations ADD COLUMN host_libc TEXT",
            "ALTER TABLE tool_installations ADD COLUMN host_support_tier TEXT",
            "ALTER TABLE tool_installations ADD COLUMN container_base_distro TEXT",
            "ALTER TABLE sessions ADD COLUMN os_release TEXT",
        ] {
            let _ = tx.execute(col_sql, []);
        }
        tx.execute(
            "INSERT INTO schema_migrations (version, description, applied_at) VALUES (9, 'Stage 0.01 distribution-agnostic Linux platform and container base metadata', ?1)",
            params![now],
        )?;
        tx.commit()?;
        applied.push(9);
    }

    if prev < 10 {
        let tx = conn.unchecked_transaction()?;
        let ensure_col = |table: &str, col: &str, decl: &str| -> Result<(), MigrationError> {
            let exists = {
                let mut stmt = tx.prepare(&format!("PRAGMA table_info({table})"))?;
                let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
                let mut found = false;
                for r in rows {
                    if r?.eq_ignore_ascii_case(col) {
                        found = true;
                    }
                }
                found
            };
            if !exists {
                tx.execute(&format!("ALTER TABLE {table} ADD COLUMN {col} {decl}"), [])?;
            }
            Ok(())
        };

        ensure_col("tool_installations", "image_id", "TEXT")?;
        ensure_col("tool_installations", "manifest_digest", "TEXT")?;
        ensure_col("tool_installations", "verified_version_output", "TEXT")?;
        ensure_col("tool_installations", "verification_status_json", "TEXT")?;
        ensure_col(
            "tool_installations",
            "reconcile_needed",
            "INTEGER NOT NULL DEFAULT 0",
        )?;
        ensure_col("tool_installations", "updated_at", "TEXT")?;

        ensure_col("container_images", "image_id", "TEXT")?;
        ensure_col("container_images", "manifest_digest", "TEXT")?;
        ensure_col("container_images", "architecture", "TEXT")?;
        ensure_col("container_images", "os", "TEXT")?;

        // Scrub legacy synthetic digest placeholders non-destructively and flag unverified rows for reconciliation.
        tx.execute(
            "UPDATE tool_installations
             SET image_digest = NULL
             WHERE image_digest IN ('', 'local-built', 'local-untagged')",
            [],
        )?;
        tx.execute(
            "UPDATE tool_installations
             SET reconcile_needed = 1,
                 install_state = 'reconcile_needed',
                 updated_at = COALESCE(updated_at, ?1)
             WHERE install_state = 'installed'
               AND ((image_digest IS NULL AND image_id IS NULL) OR verified_at IS NULL)",
            params![now],
        )?;
        tx.execute(
            "UPDATE tool_installations
             SET image_id = COALESCE(image_id, image_digest)
             WHERE image_digest LIKE 'sha256:%'",
            [],
        )?;

        tx.execute(
            "INSERT INTO schema_migrations (version, description, applied_at) VALUES (10, 'P0 canonical SQLite v10: immutable image_id, 6-axis verification status, non-destructive reconciliation', ?1)",
            params![now],
        )?;
        tx.commit()?;
        applied.push(10);
    }

    if prev < 11 {
        let tx = conn.unchecked_transaction()?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS installed_tools (
                tool_id TEXT PRIMARY KEY,
                installed_version TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );",
        )?;
        tx.execute(
            "INSERT INTO schema_migrations (version, description, applied_at) VALUES (11, 'Add installed_tools transactional mirror table in cuprum_state', ?1)",
            params![now],
        )?;
        tx.commit()?;
        applied.push(11);
    }

    if prev < 12 {
        let tx = conn.unchecked_transaction()?;
        tx.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS execution_traces (
                trace_id INTEGER PRIMARY KEY AUTOINCREMENT,
                job_id TEXT NOT NULL,
                execution_id TEXT NOT NULL,
                stage TEXT NOT NULL,
                status TEXT NOT NULL,
                detail TEXT NOT NULL,
                duration_ms INTEGER,
                created_at TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_execution_traces_job ON execution_traces(job_id, trace_id);

            CREATE TABLE IF NOT EXISTS execution_logs (
                log_id INTEGER PRIMARY KEY AUTOINCREMENT,
                job_id TEXT NOT NULL,
                execution_id TEXT NOT NULL,
                tool_id TEXT NOT NULL,
                level TEXT NOT NULL,
                stream TEXT NOT NULL,
                message TEXT NOT NULL,
                created_at TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_execution_logs_job ON execution_logs(job_id, log_id);

            CREATE TABLE IF NOT EXISTS execution_metrics (
                execution_id TEXT PRIMARY KEY,
                job_id TEXT NOT NULL,
                tool_id TEXT NOT NULL,
                queue_wait_ms INTEGER,
                run_duration_ms INTEGER,
                peak_ram_mb INTEGER,
                stdout_bytes INTEGER NOT NULL DEFAULT 0,
                stderr_bytes INTEGER NOT NULL DEFAULT 0,
                artifact_bytes INTEGER NOT NULL DEFAULT 0,
                artifact_count INTEGER NOT NULL DEFAULT 0,
                exit_code INTEGER NOT NULL,
                measured INTEGER NOT NULL DEFAULT 1,
                recorded_at TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_execution_metrics_job ON execution_metrics(job_id);
            ",
        )?;
        tx.execute(
            "INSERT INTO schema_migrations (version, description, applied_at) VALUES (12, 'P1.7 execution traces, redacted structured logs, and measured metrics tables', ?1)",
            params![now],
        )?;
        tx.commit()?;
        applied.push(12);
    }

    if prev < 13 {
        let tx = conn.unchecked_transaction()?;
        tx.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS projects (
                project_id TEXT PRIMARY KEY,
                name TEXT NOT NULL UNIQUE,
                root_path TEXT NOT NULL,
                description TEXT NOT NULL DEFAULT '',
                primary_tool_id TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS project_tools (
                project_id TEXT NOT NULL,
                tool_id TEXT NOT NULL,
                associated_at TEXT NOT NULL,
                PRIMARY KEY (project_id, tool_id)
            );
            ",
        )?;
        let mut existing_cols = std::collections::HashSet::new();
        {
            let mut stmt = tx.prepare("PRAGMA table_info(projects)")?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
            for r in rows {
                existing_cols.insert(r?);
            }
        }
        let project_col_alters = [
            (
                "owner_user_id",
                "ALTER TABLE projects ADD COLUMN owner_user_id TEXT NOT NULL DEFAULT ''",
            ),
            (
                "lifecycle_state",
                "ALTER TABLE projects ADD COLUMN lifecycle_state TEXT NOT NULL DEFAULT 'active'",
            ),
            (
                "isolation_namespace",
                "ALTER TABLE projects ADD COLUMN isolation_namespace TEXT NOT NULL DEFAULT ''",
            ),
            (
                "deleted_at",
                "ALTER TABLE projects ADD COLUMN deleted_at TEXT",
            ),
            (
                "idempotency_key",
                "ALTER TABLE projects ADD COLUMN idempotency_key TEXT",
            ),
        ];
        for (col, ddl) in project_col_alters {
            if !existing_cols.contains(col) {
                tx.execute_batch(ddl)?;
            }
        }
        tx.execute_batch(
            "
            CREATE UNIQUE INDEX IF NOT EXISTS idx_projects_idempotency
                ON projects(owner_user_id, idempotency_key)
                WHERE idempotency_key IS NOT NULL;

            CREATE TABLE IF NOT EXISTS project_memberships (
                project_id TEXT NOT NULL REFERENCES projects(project_id) ON DELETE CASCADE,
                principal_id TEXT NOT NULL,
                role TEXT NOT NULL,
                granted_at TEXT NOT NULL,
                revoked_at TEXT,
                PRIMARY KEY (project_id, principal_id)
            );

            CREATE TABLE IF NOT EXISTS project_context (
                os_user_id TEXT PRIMARY KEY,
                active_project_id TEXT REFERENCES projects(project_id) ON DELETE SET NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS project_resources (
                resource_id TEXT PRIMARY KEY,
                project_id TEXT NOT NULL REFERENCES projects(project_id) ON DELETE CASCADE,
                resource_kind TEXT NOT NULL,
                state TEXT NOT NULL,
                is_remote INTEGER NOT NULL DEFAULT 0,
                detail TEXT NOT NULL DEFAULT '',
                created_at TEXT NOT NULL
            );
            ",
        )?;
        let default_owner = security_manager::current_os_user_id();
        tx.execute(
            "UPDATE projects
             SET owner_user_id = CASE WHEN owner_user_id = '' THEN ?1 ELSE owner_user_id END,
                 lifecycle_state = CASE WHEN lifecycle_state = '' THEN 'active' ELSE lifecycle_state END,
                 isolation_namespace = CASE WHEN isolation_namespace = '' THEN 'proj-' || project_id ELSE isolation_namespace END",
            params![default_owner],
        )?;
        tx.execute(
            "INSERT OR IGNORE INTO project_memberships (project_id, principal_id, role, granted_at, revoked_at)
             SELECT project_id, owner_user_id, 'owner', created_at, NULL FROM projects",
            [],
        )?;
        tx.execute(
            "INSERT INTO schema_migrations (version, description, applied_at) VALUES (13, 'M0 project ownership, memberships, active context, lifecycle state, and dependencies', ?1)",
            params![now],
        )?;
        tx.commit()?;
        applied.push(13);
    }

    if prev < 14 {
        let tx = conn.unchecked_transaction()?;
        tx.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS mutation_policy_state (
                policy_scope TEXT PRIMARY KEY,
                mode TEXT NOT NULL DEFAULT 'normal',
                active_project_id TEXT REFERENCES projects(project_id) ON DELETE SET NULL,
                policy_version INTEGER NOT NULL DEFAULT 1,
                activated_by TEXT,
                reason TEXT NOT NULL DEFAULT '',
                updated_at TEXT NOT NULL
            );

            INSERT OR IGNORE INTO mutation_policy_state (policy_scope, mode, active_project_id, policy_version, activated_by, reason, updated_at)
            VALUES ('global', 'normal', NULL, 1, NULL, 'default read-only baseline', '1970-01-01T00:00:00Z');

            CREATE TABLE IF NOT EXISTS mutation_grants (
                grant_id TEXT PRIMARY KEY,
                principal_id TEXT NOT NULL,
                project_id TEXT NOT NULL REFERENCES projects(project_id) ON DELETE CASCADE,
                capability TEXT NOT NULL,
                max_risk TEXT NOT NULL,
                quota_remaining INTEGER NOT NULL,
                granted_by TEXT NOT NULL,
                policy_version INTEGER NOT NULL,
                revoked_at TEXT,
                revocation_reason TEXT,
                expires_at TEXT,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS mutation_approvals (
                approval_id TEXT PRIMARY KEY,
                principal_id TEXT NOT NULL,
                project_id TEXT NOT NULL,
                capability TEXT NOT NULL,
                target_resource TEXT NOT NULL,
                risk_level TEXT NOT NULL,
                approved_by TEXT NOT NULL,
                strong_auth_verified INTEGER NOT NULL DEFAULT 0,
                expires_at TEXT NOT NULL,
                consumed_at TEXT
            );

            CREATE TABLE IF NOT EXISTS mutation_idempotency (
                idempotency_key TEXT PRIMARY KEY,
                principal_id TEXT NOT NULL,
                project_id TEXT NOT NULL,
                capability TEXT NOT NULL,
                decision TEXT NOT NULL,
                outcome_json TEXT NOT NULL,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS mutation_audit_events (
                event_id INTEGER PRIMARY KEY AUTOINCREMENT,
                correlation_id TEXT NOT NULL,
                actor TEXT NOT NULL,
                project_id TEXT NOT NULL,
                requested_action TEXT NOT NULL,
                capability TEXT NOT NULL,
                risk_level TEXT NOT NULL,
                policy_version INTEGER NOT NULL,
                decision TEXT NOT NULL,
                approval_id TEXT,
                target TEXT NOT NULL,
                idempotency_key TEXT,
                outcome TEXT NOT NULL,
                created_at TEXT NOT NULL
            );

            CREATE TRIGGER IF NOT EXISTS trg_mutation_audit_no_update
            BEFORE UPDATE ON mutation_audit_events
            BEGIN
                SELECT RAISE(ABORT, 'mutation_audit_events is append-only');
            END;

            CREATE TRIGGER IF NOT EXISTS trg_mutation_audit_no_delete
            BEFORE DELETE ON mutation_audit_events
            BEGIN
                SELECT RAISE(ABORT, 'mutation_audit_events is append-only');
            END;
            ",
        )?;
        tx.execute(
            "INSERT INTO schema_migrations (version, description, applied_at) VALUES (14, 'M1 mutation mode state, grants, approvals, idempotency, and append-only audit log', ?1)",
            params![now],
        )?;
        tx.commit()?;
        applied.push(14);
    }

    if prev < 15 {
        let tx = conn.unchecked_transaction()?;
        tx.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS graph_nodes (
                node_id TEXT PRIMARY KEY,
                project_id TEXT NOT NULL REFERENCES projects(project_id) ON DELETE CASCADE,
                entity_kind TEXT NOT NULL,
                external_key TEXT NOT NULL,
                label TEXT NOT NULL,
                fact_kind TEXT NOT NULL,
                provenance_source TEXT NOT NULL,
                provenance_record_id TEXT NOT NULL DEFAULT '',
                confidence REAL NOT NULL DEFAULT 1.0,
                properties_json TEXT NOT NULL DEFAULT '{}',
                schema_version INTEGER NOT NULL DEFAULT 1,
                expires_at TEXT,
                tombstoned_at TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                UNIQUE(project_id, entity_kind, external_key)
            );

            CREATE TABLE IF NOT EXISTS graph_edges (
                edge_id TEXT PRIMARY KEY,
                project_id TEXT NOT NULL REFERENCES projects(project_id) ON DELETE CASCADE,
                from_node_id TEXT NOT NULL REFERENCES graph_nodes(node_id) ON DELETE CASCADE,
                to_node_id TEXT NOT NULL REFERENCES graph_nodes(node_id) ON DELETE CASCADE,
                rel_type TEXT NOT NULL,
                edge_version INTEGER NOT NULL DEFAULT 1,
                fact_kind TEXT NOT NULL,
                provenance_source TEXT NOT NULL,
                provenance_record_id TEXT NOT NULL DEFAULT '',
                confidence REAL NOT NULL DEFAULT 1.0,
                properties_json TEXT NOT NULL DEFAULT '{}',
                expires_at TEXT,
                tombstoned_at TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                UNIQUE(project_id, from_node_id, to_node_id, rel_type, edge_version)
            );

            CREATE TABLE IF NOT EXISTS graph_reconcile_runs (
                run_id TEXT PRIMARY KEY,
                project_id TEXT NOT NULL REFERENCES projects(project_id) ON DELETE CASCADE,
                actor TEXT NOT NULL,
                nodes_upserted INTEGER NOT NULL,
                edges_upserted INTEGER NOT NULL,
                conflicts_resolved INTEGER NOT NULL,
                stale_pruned INTEGER NOT NULL,
                duration_ms INTEGER NOT NULL,
                status TEXT NOT NULL,
                detail TEXT NOT NULL DEFAULT '',
                created_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_graph_nodes_project_kind
                ON graph_nodes(project_id, entity_kind, tombstoned_at);
            CREATE INDEX IF NOT EXISTS idx_graph_nodes_expiry
                ON graph_nodes(project_id, expires_at);
            CREATE INDEX IF NOT EXISTS idx_graph_edges_from
                ON graph_edges(project_id, from_node_id, rel_type, tombstoned_at);
            CREATE INDEX IF NOT EXISTS idx_graph_edges_to
                ON graph_edges(project_id, to_node_id, tombstoned_at);
            ",
        )?;
        tx.execute(
            "INSERT INTO schema_migrations (version, description, applied_at) VALUES (15, 'M2 project-scoped property-graph nodes, edges, provenance, and reconcile runs', ?1)",
            params![now],
        )?;
        tx.commit()?;
        applied.push(15);
    }

    if prev < 16 {
        let tx = conn.unchecked_transaction()?;
        tx.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS agent_credentials (
                credential_id TEXT PRIMARY KEY,
                owner_user_id TEXT NOT NULL,
                provider TEXT NOT NULL,
                label TEXT NOT NULL DEFAULT '',
                masked_preview TEXT NOT NULL,
                key_sha256 TEXT NOT NULL,
                encrypted_envelope_json TEXT NOT NULL,
                key_reference TEXT NOT NULL,
                status TEXT NOT NULL DEFAULT 'active',
                validated_at TEXT,
                rotated_from_id TEXT,
                revoked_at TEXT,
                expires_at TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS agent_preferences (
                scope_key TEXT PRIMARY KEY,
                owner_user_id TEXT NOT NULL,
                project_id TEXT REFERENCES projects(project_id) ON DELETE CASCADE,
                provider TEXT NOT NULL,
                model_id TEXT NOT NULL,
                credential_id TEXT REFERENCES agent_credentials(credential_id) ON DELETE SET NULL,
                allowed_providers_json TEXT NOT NULL DEFAULT '[]',
                allowed_models_json TEXT NOT NULL DEFAULT '[]',
                max_output_tokens INTEGER NOT NULL DEFAULT 2048,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS agent_sessions (
                session_id TEXT PRIMARY KEY,
                owner_user_id TEXT NOT NULL,
                project_id TEXT NOT NULL REFERENCES projects(project_id) ON DELETE CASCADE,
                provider TEXT NOT NULL,
                model_id TEXT NOT NULL,
                credential_id TEXT NOT NULL REFERENCES agent_credentials(credential_id),
                status TEXT NOT NULL DEFAULT 'active',
                cancelled INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS agent_provenance_log (
                event_id INTEGER PRIMARY KEY AUTOINCREMENT,
                session_id TEXT NOT NULL REFERENCES agent_sessions(session_id) ON DELETE CASCADE,
                project_id TEXT NOT NULL,
                owner_user_id TEXT NOT NULL,
                provider TEXT NOT NULL,
                model_id TEXT NOT NULL,
                prompt_sha256 TEXT NOT NULL,
                context_node_ids_json TEXT NOT NULL DEFAULT '[]',
                tool_calls_json TEXT NOT NULL DEFAULT '[]',
                input_tokens INTEGER NOT NULL DEFAULT 0,
                output_tokens INTEGER NOT NULL DEFAULT 0,
                estimated_cost_usd REAL NOT NULL DEFAULT 0.0,
                status TEXT NOT NULL,
                error_detail TEXT,
                created_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_agent_creds_owner_provider
                ON agent_credentials(owner_user_id, provider, status);
            CREATE INDEX IF NOT EXISTS idx_agent_prov_project
                ON agent_provenance_log(project_id, created_at);
            ",
        )?;
        tx.execute(
            "INSERT INTO schema_migrations (version, description, applied_at) VALUES (16, 'M3 provider-neutral agent gateway encrypted credentials, preferences, sessions, and provenance', ?1)",
            params![now],
        )?;
        tx.commit()?;
        applied.push(16);
    }

    if prev < 17 {
        let tx = conn.unchecked_transaction()?;
        tx.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS connected_devices (
                device_id TEXT PRIMARY KEY,
                owner_user_id TEXT NOT NULL,
                project_scope TEXT NOT NULL DEFAULT 'global',
                project_id TEXT REFERENCES projects(project_id) ON DELETE CASCADE,
                origin TEXT NOT NULL,
                device_fingerprint TEXT NOT NULL,
                hostname TEXT NOT NULL,
                architecture TEXT NOT NULL,
                os_name TEXT NOT NULL,
                status TEXT NOT NULL DEFAULT 'online',
                inventory_json TEXT NOT NULL,
                last_seen_at TEXT NOT NULL,
                expires_at TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                UNIQUE(owner_user_id, project_scope, device_fingerprint)
            );

            CREATE TABLE IF NOT EXISTS device_inventory_snapshots (
                snapshot_id TEXT PRIMARY KEY,
                device_id TEXT NOT NULL REFERENCES connected_devices(device_id) ON DELETE CASCADE,
                schema_version INTEGER NOT NULL DEFAULT 1,
                snapshot_json TEXT NOT NULL,
                collected_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_connected_devices_scope
                ON connected_devices(owner_user_id, project_scope, expires_at);
            ",
        )?;
        tx.execute(
            "INSERT INTO schema_migrations (version, description, applied_at) VALUES (17, 'M4 hardware inventory and project-ACL connected-device registry', ?1)",
            params![now],
        )?;
        tx.commit()?;
        applied.push(17);
    }

    if prev < 18 {
        let tx = conn.unchecked_transaction()?;
        tx.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS connected_accounts (
                account_id TEXT PRIMARY KEY,
                owner_user_id TEXT NOT NULL,
                provider TEXT NOT NULL,
                category TEXT NOT NULL,
                account_label TEXT NOT NULL,
                external_subject TEXT NOT NULL DEFAULT '',
                auth_flow TEXT NOT NULL,
                scopes_json TEXT NOT NULL,
                status TEXT NOT NULL DEFAULT 'connected',
                is_default INTEGER NOT NULL DEFAULT 0,
                masked_preview TEXT NOT NULL,
                secret_sha256 TEXT NOT NULL,
                encrypted_envelope_json TEXT NOT NULL,
                key_reference TEXT NOT NULL,
                expires_at TEXT,
                last_validated_at TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS connected_account_audit (
                event_id INTEGER PRIMARY KEY AUTOINCREMENT,
                account_id TEXT NOT NULL,
                owner_user_id TEXT NOT NULL,
                provider TEXT NOT NULL,
                event_kind TEXT NOT NULL,
                detail TEXT NOT NULL,
                created_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_connected_accounts_owner_prov
                ON connected_accounts(owner_user_id, provider, status);
            ",
        )?;
        tx.execute(
            "INSERT INTO schema_migrations (version, description, applied_at) VALUES (18, 'M5 connected external accounts, encrypted tokens, scopes, and GitHub publish preflight audit', ?1)",
            params![now],
        )?;
        tx.commit()?;
        applied.push(18);
    }

    if prev < 19 {
        let tx = conn.unchecked_transaction()?;
        tx.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS cuprum_identities (
                cuprum_user_id TEXT PRIMARY KEY,
                username TEXT NOT NULL UNIQUE,
                os_actor_id TEXT NOT NULL,
                auth_source TEXT NOT NULL,
                status TEXT NOT NULL DEFAULT 'active',
                expires_at TEXT,
                revoked_at TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS ssh_host_profiles (
                profile_name TEXT PRIMARY KEY,
                hostname TEXT NOT NULL,
                port INTEGER NOT NULL DEFAULT 22,
                pinned_host_key_sha256 TEXT NOT NULL,
                trust_policy TEXT NOT NULL DEFAULT 'strict_pinned',
                allowed_capabilities_json TEXT NOT NULL DEFAULT '[]',
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS ssh_user_mappings (
                mapping_id TEXT PRIMARY KEY,
                cuprum_user_id TEXT NOT NULL REFERENCES cuprum_identities(cuprum_user_id) ON DELETE CASCADE,
                profile_name TEXT NOT NULL REFERENCES ssh_host_profiles(profile_name) ON DELETE CASCADE,
                remote_os_user TEXT NOT NULL,
                credential_mode TEXT NOT NULL,
                credential_ref TEXT NOT NULL,
                quota_max_sessions INTEGER NOT NULL DEFAULT 4,
                revoked_at TEXT,
                expires_at TEXT,
                created_at TEXT NOT NULL,
                UNIQUE(cuprum_user_id, profile_name, remote_os_user)
            );

            CREATE TABLE IF NOT EXISTS ssh_remote_sessions (
                session_id TEXT PRIMARY KEY,
                cuprum_user_id TEXT NOT NULL REFERENCES cuprum_identities(cuprum_user_id),
                project_id TEXT REFERENCES projects(project_id) ON DELETE CASCADE,
                profile_name TEXT NOT NULL REFERENCES ssh_host_profiles(profile_name),
                remote_os_user TEXT NOT NULL,
                remote_workdir TEXT NOT NULL,
                credential_ref TEXT NOT NULL,
                audit_correlation_id TEXT NOT NULL,
                remote_protocol_version TEXT NOT NULL DEFAULT 'cuprum-ssh-v1',
                connectivity_mode TEXT NOT NULL DEFAULT 'ssh_interactive_session',
                state TEXT NOT NULL DEFAULT 'active',
                expires_at TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS ssh_audit_events (
                event_id INTEGER PRIMARY KEY AUTOINCREMENT,
                correlation_id TEXT NOT NULL,
                cuprum_user_id TEXT NOT NULL,
                project_id TEXT NOT NULL DEFAULT 'global',
                profile_name TEXT NOT NULL,
                event_kind TEXT NOT NULL,
                outcome TEXT NOT NULL,
                detail TEXT NOT NULL,
                created_at TEXT NOT NULL
            );
            ",
        )?;
        tx.execute(
            "INSERT INTO schema_migrations (version, description, applied_at) VALUES (19, 'M6 immutable Cuprum identities, strict SSH host profiles, user mappings, and remote working sessions', ?1)",
            params![now],
        )?;
        tx.commit()?;
        applied.push(19);
    }

    if prev < 20 {
        let tx = conn.unchecked_transaction()?;
        tx.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS project_resource_environments (
                env_id TEXT PRIMARY KEY,
                project_id TEXT NOT NULL REFERENCES projects(project_id) ON DELETE CASCADE,
                owner_os_actor TEXT NOT NULL,
                cuprum_user_id TEXT,
                tool_id TEXT NOT NULL,
                runtime_kind TEXT NOT NULL,
                state TEXT NOT NULL,
                container_name TEXT,
                allocation_id TEXT,
                pbs_job_id TEXT,
                requested_json TEXT NOT NULL,
                allocated_json TEXT NOT NULL,
                observed_json TEXT NOT NULL,
                reserved_json TEXT NOT NULL,
                available_json TEXT NOT NULL,
                podman_policy_json TEXT,
                expires_at TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS resource_allocations (
                allocation_id TEXT PRIMARY KEY,
                env_id TEXT NOT NULL REFERENCES project_resource_environments(env_id) ON DELETE CASCADE,
                project_id TEXT NOT NULL,
                owner_os_actor TEXT NOT NULL,
                scheduler_type TEXT NOT NULL,
                pbs_job_id TEXT,
                queue_name TEXT NOT NULL,
                assigned_vnodes_json TEXT NOT NULL DEFAULT '[]',
                allocated_resources_json TEXT NOT NULL,
                resizable INTEGER NOT NULL DEFAULT 0,
                state TEXT NOT NULL,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS resource_telemetry_snapshots (
                snapshot_id INTEGER PRIMARY KEY AUTOINCREMENT,
                env_id TEXT NOT NULL REFERENCES project_resource_environments(env_id) ON DELETE CASCADE,
                project_id TEXT NOT NULL,
                observed_resources_json TEXT NOT NULL,
                available_resources_json TEXT NOT NULL,
                measured_at TEXT NOT NULL,
                source TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS resource_audit_events (
                event_id INTEGER PRIMARY KEY AUTOINCREMENT,
                correlation_id TEXT NOT NULL,
                env_id TEXT,
                project_id TEXT NOT NULL,
                actor TEXT NOT NULL,
                event_kind TEXT NOT NULL,
                outcome TEXT NOT NULL,
                detail TEXT NOT NULL,
                created_at TEXT NOT NULL
            );
            ",
        )?;
        tx.execute(
            "INSERT INTO schema_migrations (version, description, applied_at) VALUES (20, 'M7 resource-aware project environments, OpenPBS allocation tracking, telemetry snapshots, and resource audit log', ?1)",
            params![now],
        )?;
        tx.commit()?;
        applied.push(20);
    }

    Ok(MigrationReport {
        previous_version: prev,
        current_version: CURRENT_SCHEMA_VERSION,
        applied_versions: applied,
        pre_migration_backup: backup,
    })
}

/// Non-destructively consolidates legacy `cuprum.sqlite::installed_tools` rows into authoritative
/// `cuprum_state.sqlite::tool_installations` without dropping history or claiming unverified trust.
pub fn migrate_legacy_installed_tools_from_registry(
    state_conn: &Connection,
    registry: &registry_engine::RegistryStore,
) -> Result<usize, MigrationError> {
    let rows = registry
        .list_legacy_installed_tools()
        .map_err(|e| MigrationError::Registry(e.to_string()))?;
    if rows.is_empty() {
        return Ok(0);
    }

    let mut migrated = 0usize;
    let tx = state_conn.unchecked_transaction()?;
    for (tool_id, installed_version, updated_at) in rows {
        let exists: i64 = tx.query_row(
            "SELECT COUNT(*) FROM tool_installations WHERE tool_id = ?1",
            params![&tool_id],
            |r| r.get(0),
        )?;
        if exists == 0 {
            let cat_image = registry
                .get_tool(&tool_id)
                .map(|t| format!("localhost/{}:latest", t.container.category_image))
                .unwrap_or_else(|_| "localhost/cuprum-tcad:latest".to_string());
            tx.execute(
                "INSERT INTO tool_installations (
                    tool_id, installed_version, approved_version, container_image,
                    install_state, update_state, reconcile_needed, updated_at
                 ) VALUES (?1, ?2, ?2, ?3, 'reconcile_needed', 'reconcile_needed', 1, ?4)",
                params![tool_id, installed_version, cat_image, updated_at],
            )?;
            migrated += 1;
        }
    }
    tx.commit()?;
    Ok(migrated)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_future_incompatible_schema_version_and_enforces_wal_and_fk_pragmas() {
        let conn = Connection::open_in_memory().unwrap();
        let rep = apply_migrations(&conn, None, None).unwrap();
        assert_eq!(rep.current_version, CURRENT_SCHEMA_VERSION);
        let jm: String = conn
            .query_row("PRAGMA journal_mode", [], |r| r.get(0))
            .unwrap();
        let fk: i64 = conn
            .query_row("PRAGMA foreign_keys", [], |r| r.get(0))
            .unwrap();
        let bt: i64 = conn
            .query_row("PRAGMA busy_timeout", [], |r| r.get(0))
            .unwrap();
        assert!(!jm.is_empty());
        assert_eq!(fk, 1);
        assert_eq!(bt, 5000);

        conn.execute(
            "INSERT INTO schema_migrations (version, description, applied_at) VALUES (999, 'future', '2099-01-01T00:00:00Z')",
            [],
        )
        .unwrap();
        let err = apply_migrations(&conn, None, None).expect_err("must reject schema > supported");
        assert!(matches!(
            err,
            MigrationError::IncompatibleSchemaVersion { found: 999, .. }
        ));
    }

    #[test]
    fn rejects_corrupted_sqlite_file_without_modifying_bytes() {
        let tmp = std::env::temp_dir().join(format!("cuprum-mig-corrupt-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let db = tmp.join("cuprum_state.sqlite");
        let junk = b"CORRUPTED_NON_SQLITE_BYTES_0123456789_DO_NOT_OVERWRITE";
        std::fs::write(&db, junk).unwrap();

        let conn = Connection::open(&db).unwrap();
        let err = apply_migrations(&conn, Some(&db), None).expect_err("corrupt file must fail");
        drop(conn);
        assert!(matches!(
            err,
            MigrationError::Sqlite(_) | MigrationError::IntegrityFailed(_)
        ));
        assert_eq!(std::fs::read(&db).unwrap(), junk);
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
