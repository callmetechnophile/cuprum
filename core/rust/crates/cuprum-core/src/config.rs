//! User-configurable Debian workspace layout & configuration manager.

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("I/O error initializing workspace: {0}")]
    Io(#[from] std::io::Error),
    #[error("SQLite error in configuration manager: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("JSON error in configuration manager: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid configuration path `{0}`: {1}")]
    InvalidPath(String, String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceLayoutConfig {
    pub workspace_root: PathBuf,
    pub projects_root: PathBuf,
    pub results_root: PathBuf,
    pub cache_root: PathBuf,
    pub backups_root: PathBuf,
    pub metadata_root: PathBuf,
    pub containers_root: PathBuf,
    pub wsl_storage_root: Option<PathBuf>,
}

impl WorkspaceLayoutConfig {
    pub fn from_root(root: impl AsRef<Path>) -> Self {
        let root_pb = root.as_ref().to_path_buf();
        Self {
            projects_root: root_pb.join("projects"),
            results_root: root_pb.join("results"),
            cache_root: root_pb.join("cache"),
            backups_root: root_pb.join("backups"),
            metadata_root: root_pb.join("metadata"),
            containers_root: root_pb.join("containers"),
            wsl_storage_root: None,
            workspace_root: root_pb,
        }
    }

    pub fn discover_default() -> Self {
        let env_ws = std::env::var("CUPRUM_WORKSPACE_ROOT")
            .ok()
            .filter(|s| !s.trim().is_empty());
        let root = if let Some(p) = env_ws {
            PathBuf::from(p)
        } else if cfg!(unix) && Path::new("/mnt/d").exists() {
            PathBuf::from("/mnt/d/Electronics")
        } else if cfg!(unix) {
            std::env::var("HOME")
                .map(|h| PathBuf::from(h).join("Cuprum"))
                .unwrap_or_else(|_| PathBuf::from("/var/lib/cuprum"))
        } else {
            PathBuf::from("D:\\Electronics")
        };
        let mut cfg = Self::from_root(root);
        if let Ok(proj) = std::env::var("CUPRUM_PROJECTS_ROOT") {
            if !proj.trim().is_empty() {
                cfg.projects_root = PathBuf::from(proj);
            }
        }
        if let Ok(res) = std::env::var("CUPRUM_RESULTS_ROOT") {
            if !res.trim().is_empty() {
                cfg.results_root = PathBuf::from(res);
            }
        }
        if let Ok(wsl) = std::env::var("CUPRUM_WSL_STORAGE_ROOT") {
            if !wsl.trim().is_empty() {
                cfg.wsl_storage_root = Some(PathBuf::from(wsl));
            }
        }
        cfg
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        let mut checks: Vec<(&str, &PathBuf)> = vec![
            ("workspace_root", &self.workspace_root),
            ("projects_root", &self.projects_root),
            ("results_root", &self.results_root),
            ("backups_root", &self.backups_root),
            ("containers_root", &self.containers_root),
            ("cache_root", &self.cache_root),
            ("metadata_root", &self.metadata_root),
        ];
        if let Some(wsl) = &self.wsl_storage_root {
            checks.push(("wsl_storage_root", wsl));
        }
        for (label, path) in checks {
            if path.as_os_str().is_empty() {
                return Err(ConfigError::InvalidPath(
                    label.to_string(),
                    "path must not be empty".to_string(),
                ));
            }
            if !path.is_absolute() {
                return Err(ConfigError::InvalidPath(
                    label.to_string(),
                    format!("path `{}` must be absolute", path.display()),
                ));
            }
            for comp in path.components() {
                if matches!(comp, std::path::Component::ParentDir) {
                    return Err(ConfigError::InvalidPath(
                        label.to_string(),
                        format!("parent traversal `..` forbidden in `{}`", path.display()),
                    ));
                }
            }
            let norm = path
                .to_string_lossy()
                .replace('\\', "/")
                .trim_end_matches('/')
                .to_ascii_lowercase();
            if matches!(
                norm.as_str(),
                "" | "/"
                    | "/bin"
                    | "/sbin"
                    | "/usr"
                    | "/etc"
                    | "/var"
                    | "/lib"
                    | "/lib64"
                    | "/boot"
                    | "/dev"
                    | "/proc"
                    | "/sys"
                    | "c:"
                    | "c:/windows"
                    | "c:/program files"
                    | "c:/program files (x86)"
            ) {
                return Err(ConfigError::InvalidPath(
                    label.to_string(),
                    format!(
                        "system directory `{}` cannot be used as a Cuprum storage path",
                        path.display()
                    ),
                ));
            }
        }
        Ok(())
    }

    pub fn ensure_directories(&self) -> Result<(), ConfigError> {
        self.validate()?;
        let dirs = [
            self.workspace_root.join("bin"),
            self.workspace_root.join("registry"),
            self.workspace_root.join("logs"),
            self.containers_root.clone(),
            self.projects_root.clone(),
            self.results_root.clone(),
            self.cache_root.clone(),
            self.backups_root.clone(),
            self.metadata_root.join("sessions"),
            self.metadata_root.join("events"),
            self.metadata_root.join("tools"),
            self.metadata_root.join("containers"),
        ];
        for dir in dirs {
            std::fs::create_dir_all(dir)?;
        }
        Ok(())
    }

    pub fn save_to_sqlite(&self, conn: &Connection) -> Result<(), ConfigError> {
        self.validate()?;
        conn.execute(
            "CREATE TABLE IF NOT EXISTS system_config (key TEXT PRIMARY KEY, value_json TEXT NOT NULL, updated_at TEXT NOT NULL)",
            [],
        )?;
        let encoded = serde_json::to_string(self)?;
        let now = jiff::Timestamp::now().to_string();
        conn.execute(
            "INSERT OR REPLACE INTO system_config (key, value_json, updated_at) VALUES ('workspace_layout', ?1, ?2)",
            params![encoded, now],
        )?;
        Ok(())
    }

    pub fn load_from_sqlite(conn: &Connection) -> Result<Option<Self>, ConfigError> {
        conn.execute(
            "CREATE TABLE IF NOT EXISTS system_config (key TEXT PRIMARY KEY, value_json TEXT NOT NULL, updated_at TEXT NOT NULL)",
            [],
        )?;
        let raw: Option<String> = conn
            .query_row(
                "SELECT value_json FROM system_config WHERE key = 'workspace_layout'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        match raw {
            Some(s) => Ok(Some(serde_json::from_str(&s)?)),
            None => Ok(None),
        }
    }
}
