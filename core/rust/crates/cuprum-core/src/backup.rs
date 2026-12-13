//! Session backup compression, SHA-256 manifest generation, and traversal-safe cross-device restore.

use crate::config::WorkspaceLayoutConfig;
use crate::sessions::{get_session, list_session_events, SessionRecord};
use chrono::Utc;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use tar::{Archive, Builder, EntryType, Header};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error)]
pub enum BackupError {
    #[error("I/O error during backup/restore: {0}")]
    Io(#[from] std::io::Error),
    #[error("SQLite error during backup/restore: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("JSON error during backup/restore: {0}")]
    Json(#[from] serde_json::Error),
    #[error("backup archive integrity verification failed: expected SHA-256 `{expected}`, got `{actual}`")]
    IntegrityMismatch { expected: String, actual: String },
    #[error("unsafe tar archive entry rejected (`{path}`): {reason}")]
    UnsafeArchiveEntry { path: String, reason: String },
    #[error("missing required manifest inside backup archive")]
    MissingManifest,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionBackupManifest {
    pub manifest_version: String,
    pub backup_id: String,
    pub created_at: String,
    pub session: Option<SessionRecord>,
    pub event_count: usize,
    pub file_checksums: HashMap<String, String>,
    pub original_workspace_root: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupRecord {
    pub backup_id: String,
    pub session_id: String,
    pub archive_path: String,
    pub archive_sha256: String,
    pub verified: bool,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RestoreOutcome {
    pub restore_id: String,
    pub archive_path: String,
    pub archive_sha256: String,
    pub restored_workspace: String,
    pub files_restored: usize,
    pub manifest_version: String,
    pub status: String,
}

pub fn compute_sha256_bytes(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

pub fn compute_sha256_file(path: &Path) -> Result<String, BackupError> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn append_bytes_to_tar<W: std::io::Write>(
    builder: &mut Builder<W>,
    rel_path: &str,
    data: &[u8],
) -> Result<(), BackupError> {
    let mut header = Header::new_gnu();
    header.set_size(data.len() as u64);
    header.set_mode(0o644);
    header.set_mtime(Utc::now().timestamp().max(0) as u64);
    header.set_cksum();
    builder.append_data(&mut header, rel_path, data)?;
    Ok(())
}

pub fn create_session_backup(
    conn: &Connection,
    layout: &WorkspaceLayoutConfig,
    session_id: &str,
    db_path: Option<&Path>,
) -> Result<BackupRecord, BackupError> {
    std::fs::create_dir_all(&layout.backups_root)?;
    let backup_id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();
    let ts_file = Utc::now().format("%Y%m%dT%H%M%SZ");
    let archive_path = layout
        .backups_root
        .join(format!("cuprum_backup_{ts_file}_{}.tar.gz", &backup_id[..8]));

    let session = get_session(conn, session_id).ok().flatten();
    let events = list_session_events(conn, Some(session_id), 1000).unwrap_or_default();

    let mut files_to_archive: Vec<(String, Vec<u8>)> = Vec::new();
    let mut checksums: HashMap<String, String> = HashMap::new();

    let events_bytes = serde_json::to_vec_pretty(&events)?;
    checksums.insert("metadata/events/session_events.json".into(), compute_sha256_bytes(&events_bytes));
    files_to_archive.push(("metadata/events/session_events.json".into(), events_bytes));

    if let Some(p) = db_path {
        if p.exists() {
            let db_bytes = std::fs::read(p)?;
            checksums.insert("metadata/cuprum_state.sqlite".into(), compute_sha256_bytes(&db_bytes));
            files_to_archive.push(("metadata/cuprum_state.sqlite".into(), db_bytes));
        }
    }

    let manifest = SessionBackupManifest {
        manifest_version: "1.0".to_string(),
        backup_id: backup_id.clone(),
        created_at: now.clone(),
        session,
        event_count: events.len(),
        file_checksums: checksums,
        original_workspace_root: layout.workspace_root.display().to_string(),
    };
    let manifest_json = serde_json::to_vec_pretty(&manifest)?;

    {
        let out_file = File::create(&archive_path)?;
        let enc = GzEncoder::new(out_file, Compression::default());
        let mut tar_builder = Builder::new(enc);
        append_bytes_to_tar(&mut tar_builder, "manifest.json", &manifest_json)?;
        for (rel, data) in files_to_archive {
            append_bytes_to_tar(&mut tar_builder, &rel, &data)?;
        }
        let enc = tar_builder.into_inner()?;
        enc.finish()?;
    }

    let archive_sha256 = compute_sha256_file(&archive_path)?;
    conn.execute(
        "INSERT INTO backups (backup_id, session_id, archive_path, archive_sha256, manifest_json, drive_file_id, verified, created_at) VALUES (?1, ?2, ?3, ?4, ?5, NULL, 1, ?6)",
        params![
            backup_id,
            session_id,
            archive_path.display().to_string(),
            archive_sha256,
            String::from_utf8_lossy(&manifest_json).to_string(),
            now
        ],
    )?;

    Ok(BackupRecord {
        backup_id,
        session_id: session_id.to_string(),
        archive_path: archive_path.display().to_string(),
        archive_sha256,
        verified: true,
        created_at: now,
    })
}

pub fn list_backups(conn: &Connection, limit: usize) -> Result<Vec<BackupRecord>, BackupError> {
    let mut stmt = conn.prepare(
        "SELECT backup_id, session_id, archive_path, archive_sha256, verified, created_at FROM backups ORDER BY rowid DESC LIMIT ?1",
    )?;
    let rows = stmt.query_map(params![limit as i64], |r| {
        Ok(BackupRecord {
            backup_id: r.get(0)?,
            session_id: r.get(1)?,
            archive_path: r.get(2)?,
            archive_sha256: r.get(3)?,
            verified: r.get::<_, i64>(4)? != 0,
            created_at: r.get(5)?,
        })
    })?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

fn validate_safe_tar_rel_path(path: &Path) -> Result<PathBuf, BackupError> {
    if path.is_absolute() {
        return Err(BackupError::UnsafeArchiveEntry {
            path: path.display().to_string(),
            reason: "absolute paths are forbidden".to_string(),
        });
    }
    let mut clean = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Normal(seg) => clean.push(seg),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(BackupError::UnsafeArchiveEntry {
                    path: path.display().to_string(),
                    reason: "parent directory or root prefix traversal forbidden".to_string(),
                });
            }
        }
    }
    Ok(clean)
}

/// Verifies SHA-256 and safely extracts archive into `target_layout`, preventing traversal/symlink escape.
pub fn restore_session_backup(
    conn: Option<&Connection>,
    archive_path: &Path,
    expected_sha256: Option<&str>,
    target_layout: &WorkspaceLayoutConfig,
) -> Result<RestoreOutcome, BackupError> {
    let actual_sha = compute_sha256_file(archive_path)?;
    if let Some(expected) = expected_sha256 {
        if !expected.eq_ignore_ascii_case(&actual_sha) {
            return Err(BackupError::IntegrityMismatch {
                expected: expected.to_string(),
                actual: actual_sha,
            });
        }
    }

    target_layout.ensure_directories().map_err(|e| {
        BackupError::Io(std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))
    })?;

    // Pass 1: validate EVERY archive entry header and file checksums in memory before touching workspace
    let mut extracted_files: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    let mut parsed_manifest: Option<SessionBackupManifest> = None;
    {
        let file = File::open(archive_path)?;
        let dec = GzDecoder::new(file);
        let mut archive = Archive::new(dec);
        for entry_res in archive.entries()? {
            let mut entry = entry_res?;
            let etype = entry.header().entry_type();
            let raw_path = entry.path()?.into_owned();
            if matches!(etype, EntryType::Symlink | EntryType::Link) {
                return Err(BackupError::UnsafeArchiveEntry {
                    path: raw_path.display().to_string(),
                    reason: "symlinks and hardlinks are forbidden during restore".to_string(),
                });
            }
            let clean_rel = validate_safe_tar_rel_path(&raw_path)?;
            if !etype.is_file() {
                continue;
            }
            let mut buf = Vec::new();
            entry.read_to_end(&mut buf)?;
            if clean_rel == Path::new("manifest.json") {
                parsed_manifest = Some(serde_json::from_slice(&buf)?);
            }
            extracted_files.push((clean_rel, buf));
        }
    }

    let manifest = parsed_manifest.ok_or(BackupError::MissingManifest)?;
    for (rel_str, expected_file_sha) in &manifest.file_checksums {
        let found = extracted_files
            .iter()
            .find(|(p, _)| p.to_string_lossy().replace('\\', "/") == *rel_str);
        match found {
            Some((_, data)) => {
                let got = compute_sha256_bytes(data);
                if got != *expected_file_sha {
                    return Err(BackupError::IntegrityMismatch {
                        expected: expected_file_sha.clone(),
                        actual: got,
                    });
                }
            }
            None => {
                return Err(BackupError::UnsafeArchiveEntry {
                    path: rel_str.clone(),
                    reason: "file listed in manifest is missing from archive".to_string(),
                });
            }
        }
    }

    // Pass 2: write validated files cleanly under target_layout.workspace_root
    let mut count = 0usize;
    for (rel, data) in extracted_files {
        let dest = target_layout.workspace_root.join(&rel);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(dest, data)?;
        count += 1;
    }

    let restore_id = Uuid::new_v4().to_string();
    if let Some(c) = conn {
        let _ = target_layout.save_to_sqlite(c);
        c.execute(
            "INSERT INTO restore_history (restore_id, archive_path, archive_sha256, restored_workspace, status, restored_at) VALUES (?1, ?2, ?3, ?4, 'restored', ?5)",
            params![
                restore_id,
                archive_path.display().to_string(),
                actual_sha,
                target_layout.workspace_root.display().to_string(),
                Utc::now().to_rfc3339(),
            ],
        )?;
    }

    Ok(RestoreOutcome {
        restore_id,
        archive_path: archive_path.display().to_string(),
        archive_sha256: actual_sha,
        restored_workspace: target_layout.workspace_root.display().to_string(),
        files_restored: count,
        manifest_version: manifest.manifest_version,
        status: "restored".to_string(),
    })
}
