//! Cuprum daemon binary (`cuprumd`) serving UDS on Linux/WSL2 and Named Pipes on Windows.

use cuprum_core::CuprumEngine;
use std::path::PathBuf;
use std::sync::Arc;
use storage_manager::StorageUsage;
use tokio::sync::Mutex;

#[tokio::main]
async fn main() {
    let manifest_path = std::env::var("CUPRUM_REGISTRY_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("registry/data/electronics-tools.json"));
    let db_path = std::env::var("CUPRUM_SQLITE_PATH")
        .ok()
        .map(PathBuf::from);

    let engine = match CuprumEngine::open(&manifest_path, db_path.as_deref(), StorageUsage::default()) {
        Ok(e) => Arc::new(Mutex::new(e)),
        Err(err) => {
            eprintln!("cuprumd failed to initialize: {err}");
            std::process::exit(1);
        }
    };

    let (tx, rx) = tokio::sync::watch::channel(false);
    let ctrl_c = async move {
        let _ = tokio::signal::ctrl_c().await;
        let _ = tx.send(true);
    };
    tokio::spawn(ctrl_c);

    #[cfg(unix)]
    {
        let sock_path = std::env::var("CUPRUM_SOCKET_PATH")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from(ipc_server::DEFAULT_SOCKET_PATH));
        println!("cuprumd listening on {}", sock_path.display());
        if let Err(err) = ipc_server::serve_unix_socket(&sock_path, engine, rx).await {
            eprintln!("cuprumd server error: {err}");
            std::process::exit(1);
        }
    }

    #[cfg(windows)]
    {
        let pipe_name = std::env::var("CUPRUM_WINDOWS_PIPE")
            .unwrap_or_else(|_| ipc_server::DEFAULT_WINDOWS_PIPE.to_string());
        println!("cuprumd listening on {pipe_name}");
        if let Err(err) = ipc_server::serve_windows_named_pipe(&pipe_name, engine, rx).await {
            eprintln!("cuprumd named pipe server error: {err}");
            std::process::exit(1);
        }
    }
}
