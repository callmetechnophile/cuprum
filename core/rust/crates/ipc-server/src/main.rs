//! Cuprum daemon binary (`cuprumd`) serving Unix Domain Sockets on Linux (including WSL2).

#[cfg(not(target_os = "linux"))]
compile_error!(
    "Cuprum builds exclusively for Linux systems (including Linux/WSL2 hosted on Windows)."
);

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
    if let Ok(home) = std::env::var("HOME") {
        let marker = PathBuf::from(home).join(".config/cuprum/workspace_root");
        if let Ok(contents) = std::fs::read_to_string(marker) {
            let trimmed = contents.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed);
            }
        }
    }
    if let Some(exe_root) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().and_then(|b| b.parent()).map(PathBuf::from))
    {
        if exe_root
            .join("registry/data/electronics-tools.json")
            .exists()
        {
            return exe_root;
        }
    }
    WorkspaceLayoutConfig::discover_default().workspace_root
}

#[tokio::main]
async fn main() {
    let ws_root = resolve_default_workspace_root();
    let manifest_path = std::env::var("CUPRUM_REGISTRY_PATH")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let repo_rel = PathBuf::from("registry/data/electronics-tools.json");
            let ws_rel = ws_root.join("registry/data/electronics-tools.json");
            let exe_rel = std::env::current_exe().ok().and_then(|p| {
                p.parent()
                    .and_then(|b| b.parent())
                    .map(|r| r.join("registry/data/electronics-tools.json"))
            });
            if repo_rel.exists() {
                repo_rel
            } else if ws_rel.exists() {
                ws_rel
            } else if let Some(cand) = exe_rel.filter(|p| p.exists()) {
                cand
            } else {
                ws_rel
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

    let sock_path = ipc_server::resolve_default_socket_path();

    // Prevent split-brain `cuprumd` instances from concurrently mutating the same SQLite directory.
    let _db_dir_lock = if let Some(ref db_file) = db_path {
        let lock_dir = db_file
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(ws_root.as_path())
            .to_path_buf();
        let _ = std::fs::create_dir_all(&lock_dir);
        let lock_path = lock_dir.join("cuprumd.db.lock");
        match std::fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(&lock_path)
        {
            Ok(file) => {
                use std::os::unix::io::AsRawFd;
                let mut locked = false;
                let mut last_err = None;
                for attempt in 0..20 {
                    // SAFETY: `file` owns an open descriptor valid for the duration of `main`.
                    let rc =
                        unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
                    if rc == 0 {
                        locked = true;
                        break;
                    }
                    let err = std::io::Error::last_os_error();
                    let is_would_block = err.kind() == std::io::ErrorKind::WouldBlock
                        || err.raw_os_error() == Some(libc::EWOULDBLOCK);
                    last_err = Some(err);
                    // Only wait briefly for an exiting daemon's flock drop when its IPC socket is already gone.
                    if is_would_block && !sock_path.exists() && attempt < 19 {
                        std::thread::sleep(std::time::Duration::from_millis(50));
                        continue;
                    }
                    break;
                }
                if !locked {
                    let err = last_err
                        .unwrap_or_else(|| std::io::Error::from_raw_os_error(libc::EWOULDBLOCK));
                    eprintln!(
                        "cuprumd refused to start: SQLite directory `{}` is already locked by another active daemon ({err}).",
                        lock_dir.display()
                    );
                    std::process::exit(1);
                }
                Some(file)
            }
            Err(err) => {
                eprintln!(
                    "cuprumd failed acquiring database directory lock `{}`: {err}",
                    lock_path.display()
                );
                std::process::exit(1);
            }
        }
    } else {
        None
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
    let tx_ipc = tx.clone();
    tokio::spawn(async move {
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
        let _ = tx.send(true);
    });

    if let Err(err) =
        ipc_server::serve_unix_socket_with_shutdown(&sock_path, engine, rx, Some(tx_ipc)).await
    {
        eprintln!("cuprumd server error: {err}");
        std::process::exit(1);
    }
}
