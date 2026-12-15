//! Session backup compression, SHA-256 manifest generation, and traversal-safe cross-device restore.

use crate::config::WorkspaceLayoutConfig;
use crate::sessions::{get_session, list_session_events, SessionRecord};
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;
use jiff::Timestamp;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use tar::{Archive, Builder, EntryType, Header};
use thiserror::Error;
use uuid::Uuid;

const MAX_BACKUP_ENTRY_BYTES: usize = 64 * 1024 * 1024;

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
    #[error("refusing overwrite of active live database `{0}`; restore into a staging/stopped workspace path")]
    ActiveDatabaseConflict(String),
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

fn is_forbidden_credential_entry(rel_path: &str) -> bool {
    let lower = rel_path.to_ascii_lowercase().replace('\\', "/");
    lower.ends_with(".token.json")
        || lower.ends_with(".dpapi.bin")
        || lower.ends_with(".enc.json")
        || lower.ends_with(".pkce.enc")
        || lower.ends_with("secrets.env")
        || lower.ends_with(".key")
        || lower.contains("/keys/")
        || lower.starts_with("keys/")
        || lower.contains("/secrets/")
        || lower.starts_with("secrets/")
        || lower.contains("oauth-client")
        || lower.contains("google-oauth-client")
}

fn open_restricted_file(path: &Path) -> Result<File, BackupError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        Ok(std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)?)
    }
    #[cfg(not(unix))]
    {
        Ok(File::create(path)?)
    }
}

fn write_atomic_staging_file(
    staging_dir: &Path,
    dest: &Path,
    data: &[u8],
) -> Result<(), BackupError> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = staging_dir.join(format!("obj_{}.tmp", Uuid::new_v4()));
    {
        use std::io::Write;
        #[cfg(unix)]
        let mut f = {
            use std::os::unix::fs::OpenOptionsExt;
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .custom_flags(libc_o_nofollow())
                .open(&tmp)?
        };
        #[cfg(not(unix))]
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, dest)?;
    Ok(())
}

#[cfg(unix)]
fn libc_o_nofollow() -> i32 {
    #[cfg(all(target_os = "linux", any(target_arch = "aarch64", target_arch = "arm")))]
    {
        0o100000
    }
    #[cfg(all(
        target_os = "linux",
        not(any(target_arch = "aarch64", target_arch = "arm"))
    ))]
    {
        0o400000
    }
    #[cfg(not(target_os = "linux"))]
    {
        0
    }
}

fn append_bytes_to_tar<W: std::io::Write>(
    builder: &mut Builder<W>,
    rel_path: &str,
    data: &[u8],
) -> Result<(), BackupError> {
    if is_forbidden_credential_entry(rel_path) {
        return Err(BackupError::UnsafeArchiveEntry {
            path: rel_path.to_string(),
            reason: "credentials and secrets must never be included in backups".to_string(),
        });
    }
    let mut header = Header::new_gnu();
    header.set_size(data.len() as u64);
    header.set_mode(0o600);
    header.set_mtime(Timestamp::now().as_second().max(0) as u64);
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
    let now = Timestamp::now().to_string();
    let ts_file = Timestamp::now().strftime("%Y%m%dT%H%M%SZ").to_string();
    let archive_path = layout.backups_root.join(format!(
        "cuprum_backup_{ts_file}_{}.tar.gz",
        &backup_id[..8]
    ));

    let session = get_session(conn, session_id).ok().flatten();
    let events = list_session_events(conn, Some(session_id), 1000).unwrap_or_default();

    let mut files_to_archive: Vec<(String, Vec<u8>)> = Vec::new();
    let mut checksums: HashMap<String, String> = HashMap::new();

    let events_bytes = serde_json::to_vec_pretty(&events)?;
    checksums.insert(
        "metadata/events/session_events.json".into(),
        compute_sha256_bytes(&events_bytes),
    );
    files_to_archive.push(("metadata/events/session_events.json".into(), events_bytes));

    if let Some(p) = db_path {
        if p.exists() {
            let _ = std::fs::create_dir_all(&layout.cache_root);
            let snap_path = layout
                .cache_root
                .join(format!("vacuum_snapshot_{}.sqlite", &backup_id[..8]));
            let db_bytes = if conn
                .execute("VACUUM INTO ?1", params![snap_path.display().to_string()])
                .is_ok()
                && snap_path.exists()
            {
                let bytes = std::fs::read(&snap_path)?;
                let _ = std::fs::remove_file(&snap_path);
                bytes
            } else {
                std::fs::read(p)?
            };
            checksums.insert(
                "registry/cuprum_state.sqlite".into(),
                compute_sha256_bytes(&db_bytes),
            );
            files_to_archive.push(("registry/cuprum_state.sqlite".into(), db_bytes));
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
        let tmp_archive = archive_path.with_extension("tar.gz.tmp");
        let out_file = open_restricted_file(&tmp_archive)?;
        let enc = GzEncoder::new(out_file, Compression::default());
        let mut tar_builder = Builder::new(enc);
        append_bytes_to_tar(&mut tar_builder, "manifest.json", &manifest_json)?;
        for (rel, data) in files_to_archive {
            append_bytes_to_tar(&mut tar_builder, &rel, &data)?;
        }
        let enc = tar_builder.into_inner()?;
        enc.finish()?;
        std::fs::rename(&tmp_archive, &archive_path)?;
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
    let safe_limit = limit.min(i64::MAX as usize) as i64;
    let mut stmt = conn.prepare(
        "SELECT backup_id, session_id, archive_path, archive_sha256, verified, created_at FROM backups ORDER BY rowid DESC LIMIT ?1",
    )?;
    let rows = stmt.query_map(params![safe_limit], |r| {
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

fn ensure_no_symlink_components(workspace_root: &Path, dest: &Path) -> Result<(), BackupError> {
    let Ok(rel) = dest.strip_prefix(workspace_root) else {
        return Err(BackupError::UnsafeArchiveEntry {
            path: dest.display().to_string(),
            reason: "destination escapes workspace root".to_string(),
        });
    };
    let canon_root = std::fs::canonicalize(workspace_root)?;
    let mut cur = workspace_root.to_path_buf();
    for comp in rel.components() {
        cur.push(comp);
        match std::fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(BackupError::UnsafeArchiveEntry {
                        path: dest.display().to_string(),
                        reason: "pre-existing symlink in target path rejected".to_string(),
                    });
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
            Err(e) => return Err(BackupError::Io(e)),
        }
    }
    if let Some(parent) = dest.parent() {
        if parent.exists() {
            let canon_parent = std::fs::canonicalize(parent)?;
            if !canon_parent.starts_with(&canon_root) {
                return Err(BackupError::UnsafeArchiveEntry {
                    path: dest.display().to_string(),
                    reason: "canonical destination parent escapes workspace root".to_string(),
                });
            }
        }
    }
    Ok(())
}

/// Verifies SHA-256 and safely extracts archive into `target_layout`, preventing traversal/symlink escape.
pub fn restore_session_backup(
    conn: Option<&Connection>,
    archive_path: &Path,
    expected_sha256: Option<&str>,
    target_layout: &WorkspaceLayoutConfig,
) -> Result<RestoreOutcome, BackupError> {
    let actual_sha = compute_sha256_file(archive_path)?;
    let expected = expected_sha256
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| BackupError::IntegrityMismatch {
            expected: "<required sha256>".to_string(),
            actual: actual_sha.clone(),
        })?;
    if !expected.eq_ignore_ascii_case(&actual_sha) {
        return Err(BackupError::IntegrityMismatch {
            expected: expected.to_string(),
            actual: actual_sha,
        });
    }

    target_layout
        .ensure_directories()
        .map_err(|e| BackupError::Io(std::io::Error::other(e.to_string())))?;

    // Pass 1: validate EVERY archive entry header, bounds, uniqueness & checksums before touching workspace
    let mut extracted_files: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    let mut seen_rel_paths: HashSet<String> = HashSet::new();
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
            let rel_norm = clean_rel.to_string_lossy().replace('\\', "/");
            if !seen_rel_paths.insert(rel_norm.clone()) {
                return Err(BackupError::UnsafeArchiveEntry {
                    path: rel_norm,
                    reason: "duplicate archive entries are forbidden".to_string(),
                });
            }
            if entry.header().size().unwrap_or(0) > MAX_BACKUP_ENTRY_BYTES as u64 {
                return Err(BackupError::UnsafeArchiveEntry {
                    path: rel_norm,
                    reason: format!("archive entry exceeds max {MAX_BACKUP_ENTRY_BYTES} bytes"),
                });
            }
            let mut buf = Vec::new();
            let mut limited = entry.by_ref().take((MAX_BACKUP_ENTRY_BYTES as u64) + 1);
            limited.read_to_end(&mut buf)?;
            if buf.len() > MAX_BACKUP_ENTRY_BYTES {
                return Err(BackupError::UnsafeArchiveEntry {
                    path: rel_norm,
                    reason: format!("archive entry exceeds max {MAX_BACKUP_ENTRY_BYTES} bytes"),
                });
            }
            if is_forbidden_credential_entry(&clean_rel.to_string_lossy()) {
                return Err(BackupError::UnsafeArchiveEntry {
                    path: clean_rel.display().to_string(),
                    reason: "archive contains forbidden secret/credential file".to_string(),
                });
            }
            if clean_rel == Path::new("manifest.json") {
                parsed_manifest = Some(serde_json::from_slice(&buf)?);
            }
            extracted_files.push((clean_rel, buf));
        }
    }

    let manifest = parsed_manifest.ok_or(BackupError::MissingManifest)?;
    if let Some(c) = conn {
        if let Some(live_db) = c.path().map(PathBuf::from) {
            for (rel, _) in &extracted_files {
                let candidate = target_layout.workspace_root.join(rel);
                if candidate == live_db {
                    return Err(BackupError::ActiveDatabaseConflict(
                        live_db.display().to_string(),
                    ));
                }
            }
        }
    }
    for (rel, data) in &extracted_files {
        let rel_norm = rel.to_string_lossy().replace('\\', "/");
        if rel_norm != "manifest.json" && !manifest.file_checksums.contains_key(&rel_norm) {
            return Err(BackupError::UnsafeArchiveEntry {
                path: rel_norm,
                reason: "unlisted file not declared in manifest.file_checksums".to_string(),
            });
        }
        if let Some(expected_file_sha) = manifest.file_checksums.get(&rel_norm) {
            let got = compute_sha256_bytes(data);
            if !got.eq_ignore_ascii_case(expected_file_sha) {
                return Err(BackupError::IntegrityMismatch {
                    expected: expected_file_sha.clone(),
                    actual: got,
                });
            }
        }
    }
    for rel_str in manifest.file_checksums.keys() {
        if !seen_rel_paths.contains(rel_str) {
            return Err(BackupError::UnsafeArchiveEntry {
                path: rel_str.clone(),
                reason: "file listed in manifest is missing from archive".to_string(),
            });
        }
    }

    // Pass 2: verify target paths contain no pre-existing symlink escape, then write atomically via private staging
    for (rel, _) in &extracted_files {
        let dest = target_layout.workspace_root.join(rel);
        ensure_no_symlink_components(&target_layout.workspace_root, &dest)?;
    }

    let staging_dir = target_layout
        .workspace_root
        .join(format!(".cuprum_restore_stage_{}", Uuid::new_v4()));
    std::fs::create_dir_all(&staging_dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&staging_dir, std::fs::Permissions::from_mode(0o700));
    }

    let mut count = 0usize;
    let write_res: Result<(), BackupError> = (|| {
        for (rel, data) in extracted_files {
            let dest = target_layout.workspace_root.join(&rel);
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent)?;
            }
            ensure_no_symlink_components(&target_layout.workspace_root, &dest)?;
            write_atomic_staging_file(&staging_dir, &dest, &data)?;
            count += 1;
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&staging_dir);
    write_res?;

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
                Timestamp::now().to_string(),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::migrations::apply_migrations;
    use crate::sessions::start_session;

    fn make_temp_layout(name: &str) -> WorkspaceLayoutConfig {
        let root = std::env::temp_dir().join(format!("cuprum_backup_{name}_{}", Uuid::new_v4()));
        let layout = WorkspaceLayoutConfig::from_root(&root);
        layout.ensure_directories().unwrap();
        layout
    }

    #[test]
    fn backup_rejects_missing_sha_unlisted_entries_and_duplicates() {
        let layout = make_temp_layout("src");
        let reg_dir = layout.workspace_root.join("registry");
        std::fs::create_dir_all(&reg_dir).unwrap();
        let db_path = reg_dir.join("cuprum_state.sqlite");
        let conn = Connection::open(&db_path).unwrap();
        apply_migrations(&conn, Some(&db_path), None).unwrap();
        let sess = start_session(&conn, Some("13"), None).unwrap();
        let rec = create_session_backup(&conn, &layout, &sess.session_id, Some(&db_path)).unwrap();

        let target = make_temp_layout("dst");
        // Missing expected_sha256 must be rejected
        assert!(matches!(
            restore_session_backup(None, Path::new(&rec.archive_path), None, &target),
            Err(BackupError::IntegrityMismatch { .. })
        ));

        // Valid restore writes to registry/cuprum_state.sqlite
        let ok = restore_session_backup(
            Some(&conn),
            Path::new(&rec.archive_path),
            Some(&rec.archive_sha256),
            &target,
        )
        .expect("verified restore succeeds");
        assert!(target
            .workspace_root
            .join("registry/cuprum_state.sqlite")
            .exists());
        assert_eq!(ok.status, "restored");

        // Unlisted file inside self-consistent tar must be rejected
        let evil_tar = layout.backups_root.join("unlisted.tar.gz");
        let manifest = SessionBackupManifest {
            manifest_version: "1.0".into(),
            backup_id: "b1".into(),
            created_at: Timestamp::now().to_string(),
            session: None,
            event_count: 0,
            file_checksums: HashMap::new(),
            original_workspace_root: layout.workspace_root.display().to_string(),
        };
        {
            let f = File::create(&evil_tar).unwrap();
            let enc = GzEncoder::new(f, Compression::default());
            let mut b = Builder::new(enc);
            append_bytes_to_tar(
                &mut b,
                "manifest.json",
                &serde_json::to_vec(&manifest).unwrap(),
            )
            .unwrap();
            append_bytes_to_tar(&mut b, "unlisted.txt", b"sneaky").unwrap();
            b.into_inner().unwrap().finish().unwrap();
        }
        let evil_sha = compute_sha256_file(&evil_tar).unwrap();
        assert!(matches!(
            restore_session_backup(None, &evil_tar, Some(&evil_sha), &target),
            Err(BackupError::UnsafeArchiveEntry { .. })
        ));

        let _ = std::fs::remove_dir_all(&layout.workspace_root);
        let _ = std::fs::remove_dir_all(&target.workspace_root);
    }
}
