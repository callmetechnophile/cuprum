//! Cuprum daemon binary (`cuprumd`) serving UDS on Linux/WSL2 and Named Pipes on Windows.

use cuprum_core::{CuprumEngine, WorkspaceLayoutConfig};
use std::path::PathBuf;
use std::sync::Arc;
use storage_manager::StorageUsage;
use tokio::sync::Mutex;

fn resolve_default_workspace_root() -> PathBuf {
    if let Ok(ws) = std::env::var("CUPRUM_WORKSPACE_ROOT") {
        if !ws.trim().is_empty() {
            return PathBuf::from(ws);
        }
    }
    #[cfg(unix)]
    if let Ok(home) = std::env::var("HOME") {
        let marker = PathBuf::from(home).join(".config/cuprum/workspace_root");
        if let Ok(contents) = std::fs::read_to_string(marker) {
            let trimmed = contents.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed);
            }
        }
    }
    WorkspaceLayoutConfig::discover_default().workspace_root
}

#[tokio::main]
async fn main() {
    let ws_root = resolve_default_workspace_root();
    let manifest_path = std::env::var("CUPRUM_REGISTRY_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            let repo_rel = PathBuf::from("registry/data/electronics-tools.json");
            if repo_rel.exists() {
                repo_rel
            } else {
                ws_root.join("registry/data/electronics-tools.json")
            }
        });
    let db_path = match std::env::var("CUPRUM_SQLITE_PATH") {
        Ok(raw) if raw.trim() == ":memory:" => None,
        Ok(raw) if !raw.trim().is_empty() => Some(PathBuf::from(raw)),
        _ => {
            let default_db = ws_root.join("registry/cuprum.sqlite");
            if let Some(parent) = default_db.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            Some(default_db)
        }
    };

    let engine =
        match CuprumEngine::open(&manifest_path, db_path.as_deref(), StorageUsage::default()) {
            Ok(e) => Arc::new(Mutex::new(e)),
            Err(err) => {
                eprintln!("cuprumd failed to initialize: {err}");
                std::process::exit(1);
            }
        };

    let (tx, rx) = tokio::sync::watch::channel(false);
    tokio::spawn(async move {
        #[cfg(unix)]
        {
            let mut term =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).ok();
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = async {
                    if let Some(ref mut s) = term {
                        s.recv().await;
                    } else {
                        std::future::pending::<()>().await;
                    }
                } => {}
            }
        }
        #[cfg(not(unix))]
        {
            let _ = tokio::signal::ctrl_c().await;
        }
        let _ = tx.send(true);
    });

    #[cfg(unix)]
    {
        let sock_path = std::env::var("CUPRUM_SOCKET_PATH")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from(ipc_server::DEFAULT_SOCKET_PATH));
        if let Err(err) = ipc_server::serve_unix_socket(&sock_path, engine, rx).await {
            eprintln!("cuprumd server error: {err}");
            std::process::exit(1);
        }
    }

    #[cfg(windows)]
    {
        let pipe_name = std::env::var("CUPRUM_WINDOWS_PIPE")
            .unwrap_or_else(|_| ipc_server::DEFAULT_WINDOWS_PIPE.to_string());
        if let Err(err) = ipc_server::serve_windows_named_pipe(&pipe_name, engine, rx).await {
            eprintln!("cuprumd named pipe server error: {err}");
            std::process::exit(1);
        }
    }
}
