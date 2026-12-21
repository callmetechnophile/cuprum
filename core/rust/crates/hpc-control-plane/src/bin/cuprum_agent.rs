//! Cuprum unprivileged HPC node-agent binary entrypoint (`H5`).

use hpc_contracts::{AgentHealth, HostRole};
use hpc_control_plane::agent::{AgentSpool, NodeAgent, NodeAgentConfig};
use hpc_control_plane::DEFAULT_AGENT_SPOOL_CAPACITY;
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
            "cuprum_agent {}\nUsage: cuprum_agent --controller <addr> --server-name <dns> --cluster-id <uuid> --node-id <uuid> --agent-id <uuid> --ca <ca.pem> --cert <agent.pem> --key <agent.key> [--spool <db>]",
            env!("CARGO_PKG_VERSION")
        );
        return;
    }
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("cuprum_agent {}", env!("CARGO_PKG_VERSION"));
        return;
    }

    let controller_addr = arg_val(&args, "--controller").expect("--controller <addr> required");
    let server_name = arg_val(&args, "--server-name").unwrap_or_else(|| "localhost".to_string());
    let cluster_id =
        Uuid::parse_str(&arg_val(&args, "--cluster-id").expect("--cluster-id required"))
            .expect("valid cluster-id UUID");
    let node_id = Uuid::parse_str(&arg_val(&args, "--node-id").expect("--node-id required"))
        .expect("valid node-id UUID");
    let agent_id = Uuid::parse_str(&arg_val(&args, "--agent-id").expect("--agent-id required"))
        .expect("valid agent-id UUID");
    let ca_pem = std::fs::read_to_string(arg_val(&args, "--ca").expect("--ca required"))
        .expect("read CA PEM");
    let cert_pem = std::fs::read_to_string(arg_val(&args, "--cert").expect("--cert required"))
        .expect("read agent cert PEM");
    let key_pem = std::fs::read_to_string(arg_val(&args, "--key").expect("--key required"))
        .expect("read agent key PEM");
    let spool_path = PathBuf::from(
        arg_val(&args, "--spool").unwrap_or_else(|| "/var/tmp/cuprum-agent-spool.db".to_string()),
    );

    let spool = AgentSpool::open(&spool_path, DEFAULT_AGENT_SPOOL_CAPACITY)
        .expect("open agent spool SQLite");
    let mut agent = NodeAgent::new(
        NodeAgentConfig {
            cluster_id,
            node_id,
            hostname: "localhost".to_string(),
            role: HostRole::Execution,
            agent_id,
            controller_addr,
            controller_server_name: server_name,
            agent_version: env!("CARGO_PKG_VERSION").to_string(),
        },
        &ca_pem,
        &cert_pem,
        &key_pem,
        spool,
        Uuid::new_v4(),
    )
    .expect("initialize node agent");

    if let Err(err) = agent.send_or_spool_heartbeat(AgentHealth::Healthy, true) {
        eprintln!("cuprum_agent heartbeat spooled/error: {err}");
        std::process::exit(1);
    }
    println!("cuprum_agent heartbeat acknowledged");
}
