//! Cuprum single-cluster HPC controller service entrypoint (`H5` production daemon).

use hpc_control_plane::admin::start_admin_http_server;
use hpc_control_plane::controller::{HpcController, DEFAULT_MAX_CONTROLLER_CONNECTIONS};
use hpc_control_plane::event_bus::{NatsJetStreamBus, NatsJetStreamConfig};
use hpc_control_plane::mtls::file_sha256_digest;
use hpc_control_plane::store::ControllerStore;
use hpc_control_plane::DEFAULT_HEARTBEAT_STALE_SECS;
use jiff::Timestamp;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

fn arg_val(args: &[String], flag: &str) -> Option<String> {
    args.windows(2).find_map(|w| {
        if w[0] == flag {
            Some(w[1].clone())
        } else {
            None
        }
    })
}

fn run(args: &[String]) -> Result<(), String> {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "cuprum_controller {}\nUsage: cuprum_controller --listen <addr> --db <path> --ca <ca.pem> --cert <srv.pem> --key <srv.key> [--cluster-id <uuid>] [--cluster-name <name>] [--manifest <cluster.json>] [--manifest-sha256 <sha256:...>] [--max-connections <n>] [--stale-after-secs <n>] [--metrics-listen <addr>] [--admin-listen <addr> --admin-token-file <path>] [--nats-addr <host:port>] [--reap-interval-secs <n>]",
            env!("CARGO_PKG_VERSION")
        );
        return Ok(());
    }
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("cuprum_controller {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }

    let listen = arg_val(args, "--listen").unwrap_or_else(|| "127.0.0.1:8443".to_string());
    let db = PathBuf::from(
        arg_val(args, "--db").unwrap_or_else(|| "/var/lib/cuprum/controller.db".to_string()),
    );
    let ca_path = arg_val(args, "--ca").ok_or("--ca <ca.pem> is required")?;
    let cert_path = arg_val(args, "--cert").ok_or("--cert <srv.pem> is required")?;
    let key_path = arg_val(args, "--key").ok_or("--key <srv.key> is required")?;
    let cluster_name = arg_val(args, "--cluster-name").unwrap_or_else(|| "cuprum-hpc".to_string());
    let cluster_id = match arg_val(args, "--cluster-id") {
        Some(raw) => Uuid::parse_str(&raw).map_err(|e| format!("invalid --cluster-id: {e}"))?,
        None => Uuid::new_v4(),
    };
    let max_connections = arg_val(args, "--max-connections")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(DEFAULT_MAX_CONTROLLER_CONNECTIONS)
        .max(1);
    let stale_after_secs = arg_val(args, "--stale-after-secs")
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(DEFAULT_HEARTBEAT_STALE_SECS)
        .max(5);
    let reap_interval_secs = arg_val(args, "--reap-interval-secs")
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(30)
        .max(1);
    let metrics_listen = arg_val(args, "--metrics-listen");
    let admin_listen = arg_val(args, "--admin-listen");
    let admin_token_file = arg_val(args, "--admin-token-file");
    let nats_addr = arg_val(args, "--nats-addr");

    let ca_pem = std::fs::read_to_string(&ca_path).map_err(|e| format!("read CA PEM: {e}"))?;
    let cert_pem =
        std::fs::read_to_string(&cert_path).map_err(|e| format!("read server cert PEM: {e}"))?;
    let key_pem =
        std::fs::read_to_string(&key_path).map_err(|e| format!("read server key PEM: {e}"))?;

    let ca_or_manifest_sha = if let Some(explicit) = arg_val(args, "--manifest-sha256") {
        if !hpc_contracts::is_valid_sha256_ref(&explicit) {
            return Err(format!("invalid --manifest-sha256 `{explicit}`"));
        }
        explicit
    } else if let Some(manifest_path) = arg_val(args, "--manifest") {
        file_sha256_digest(Path::new(&manifest_path))
            .map_err(|e| format!("hash manifest `{manifest_path}`: {e}"))?
    } else {
        file_sha256_digest(Path::new(&ca_path)).map_err(|e| format!("hash CA `{ca_path}`: {e}"))?
    };

    let store =
        ControllerStore::open(&db).map_err(|e| format!("open controller SQLite DB: {e}"))?;
    let controller = HpcController::new(
        cluster_id,
        &cluster_name,
        &ca_or_manifest_sha,
        store.clone(),
        stale_after_secs,
    )
    .map_err(|e| format!("initialize controller: {e}"))?;

    let event_bus = match nats_addr {
        Some(ref addr) => {
            let (host, port_s) = addr
                .rsplit_once(':')
                .ok_or_else(|| format!("invalid --nats-addr `{addr}` (expected host:port)"))?;
            let port: u16 = port_s
                .parse()
                .map_err(|e| format!("invalid --nats-addr port: {e}"))?;
            Arc::new(NatsJetStreamBus::new(NatsJetStreamConfig {
                enabled: true,
                host: host.to_string(),
                port,
                ..NatsJetStreamConfig::default()
            }))
        }
        None => Arc::new(NatsJetStreamBus::local_fallback_only(256)),
    };

    let admin_handle = match admin_listen {
        Some(ref addr) => {
            let tok_path = admin_token_file
                .ok_or("--admin-token-file <path> is required when --admin-listen is set")?;
            let tok = std::fs::read_to_string(&tok_path)
                .map_err(|e| format!("read admin token file `{tok_path}`: {e}"))?;
            Some(
                start_admin_http_server(store, addr, tok, event_bus)
                    .map_err(|e| format!("start admin panel on `{addr}`: {e}"))?,
            )
        }
        None => None,
    };

    let metrics_handle = match metrics_listen {
        Some(ref addr) => Some(
            controller
                .clone()
                .start_metrics_http_server(addr)
                .map_err(|e| format!("start metrics server on `{addr}`: {e}"))?,
        ),
        None => None,
    };

    let handle = controller
        .clone()
        .start_mtls_server_with_limits(&listen, &ca_pem, &cert_pem, &key_pem, max_connections)
        .map_err(|e| format!("start controller mTLS server: {e}"))?;

    eprintln!(
        "cuprum_controller listening on mTLS {} (cluster_id={}, max_conns={}, stale_after={}s)",
        handle.local_addr, cluster_id, max_connections, stale_after_secs
    );
    if let Some(ref mh) = metrics_handle {
        eprintln!(
            "cuprum_controller metrics listening on http://{}/metrics",
            mh.local_addr
        );
    }
    if let Some(ref ah) = admin_handle {
        eprintln!(
            "cuprum_controller admin panel listening on http://{}/",
            ah.local_addr
        );
    }

    let shutdown = Arc::new(AtomicBool::new(false));
    let mut elapsed_ms = 0u64;
    let reap_every_ms = reap_interval_secs.saturating_mul(1000);
    while !shutdown.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(250));
        elapsed_ms = elapsed_ms.saturating_add(250);
        if elapsed_ms >= reap_every_ms {
            elapsed_ms = 0;
            if let Ok(stale) = controller.count_stale_nodes(Timestamp::now()) {
                if stale > 0 {
                    eprintln!("cuprum_controller: {stale} node(s) currently stale");
                }
            }
        }
    }

    if let Some(ah) = admin_handle {
        ah.shutdown();
    }
    if let Some(mh) = metrics_handle {
        mh.shutdown();
    }
    handle.shutdown();
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(err) = run(&args) {
        eprintln!("cuprum_controller error: {err}");
        std::process::exit(1);
    }
}
