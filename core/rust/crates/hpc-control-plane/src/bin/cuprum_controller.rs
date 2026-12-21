//! Cuprum single-cluster HPC controller service entrypoint (`H5`).

use hpc_control_plane::controller::HpcController;
use hpc_control_plane::store::ControllerStore;
use hpc_control_plane::DEFAULT_HEARTBEAT_STALE_SECS;
use std::path::PathBuf;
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

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "cuprum_controller {}\nUsage: cuprum_controller --listen <addr> --db <path> --ca <ca.pem> --cert <srv.pem> --key <srv.key> [--cluster-id <uuid>]",
            env!("CARGO_PKG_VERSION")
        );
        return;
    }
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("cuprum_controller {}", env!("CARGO_PKG_VERSION"));
        return;
    }

    let listen = arg_val(&args, "--listen").unwrap_or_else(|| "127.0.0.1:8443".to_string());
    let db = PathBuf::from(
        arg_val(&args, "--db").unwrap_or_else(|| "/var/lib/cuprum/controller.db".to_string()),
    );
    let ca_path = arg_val(&args, "--ca").expect("--ca <ca.pem> required");
    let cert_path = arg_val(&args, "--cert").expect("--cert <srv.pem> required");
    let key_path = arg_val(&args, "--key").expect("--key <srv.key> required");
    let cluster_id = arg_val(&args, "--cluster-id")
        .and_then(|s| Uuid::parse_str(&s).ok())
        .unwrap_or_else(Uuid::new_v4);

    let ca_pem = std::fs::read_to_string(ca_path).expect("read CA PEM");
    let cert_pem = std::fs::read_to_string(cert_path).expect("read server cert PEM");
    let key_pem = std::fs::read_to_string(key_path).expect("read server key PEM");

    let store = ControllerStore::open(&db).expect("open controller SQLite DB");
    let controller = HpcController::new(
        cluster_id,
        "cuprum-hpc",
        "sha256:0000000000000000000000000000000000000000000000000000000000000000",
        store,
        DEFAULT_HEARTBEAT_STALE_SECS,
    )
    .expect("initialize controller");

    let handle = controller
        .start_mtls_server(&listen, &ca_pem, &cert_pem, &key_pem)
        .expect("start controller mTLS server");
    println!("cuprum_controller listening on mTLS {}", handle.local_addr);
    loop {
        std::thread::sleep(std::time::Duration::from_secs(3600));
    }
}
