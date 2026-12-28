//! Cuprum unprivileged HPC node-agent binary entrypoint (`H5` persistent daemon).

use hpc_contracts::{AgentHealth, HostRole};
use hpc_control_plane::agent::{AgentSpool, NodeAgent, NodeAgentConfig};
use hpc_control_plane::DEFAULT_AGENT_SPOOL_CAPACITY;
use std::path::PathBuf;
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

fn detect_hostname() -> String {
    if let Ok(raw) = std::fs::read_to_string("/etc/hostname") {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    if let Ok(env_host) = std::env::var("HOSTNAME") {
        let trimmed = env_host.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    "unknown-node".to_string()
}

fn detect_boot_id() -> Uuid {
    std::fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .ok()
        .and_then(|s| Uuid::parse_str(s.trim()).ok())
        .unwrap_or_else(Uuid::new_v4)
}

fn parse_role(raw: &str) -> Result<HostRole, String> {
    match raw.to_ascii_lowercase().as_str() {
        "control" => Ok(HostRole::Control),
        "login" => Ok(HostRole::Login),
        "execution" => Ok(HostRole::Execution),
        other => Err(format!(
            "invalid --role `{other}` (expected control, login, or execution)"
        )),
    }
}

fn run(args: &[String]) -> Result<(), String> {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "cuprum_agent {}\nUsage: cuprum_agent --controller <addr> --server-name <dns> --cluster-id <uuid> --node-id <uuid> --agent-id <uuid> --ca <ca.pem> --cert <agent.pem> --key <agent.key> [--role execution|login|control] [--hostname <name>] [--spool <db>] [--interval-secs <n>] [--once]",
            env!("CARGO_PKG_VERSION")
        );
        return Ok(());
    }
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("cuprum_agent {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }

    let controller_addr = arg_val(args, "--controller").ok_or("--controller <addr> is required")?;
    let server_name = arg_val(args, "--server-name").unwrap_or_else(|| "localhost".to_string());
    let cluster_id =
        Uuid::parse_str(&arg_val(args, "--cluster-id").ok_or("--cluster-id <uuid> is required")?)
            .map_err(|e| format!("invalid --cluster-id: {e}"))?;
    let node_id =
        Uuid::parse_str(&arg_val(args, "--node-id").ok_or("--node-id <uuid> is required")?)
            .map_err(|e| format!("invalid --node-id: {e}"))?;
    let agent_id =
        Uuid::parse_str(&arg_val(args, "--agent-id").ok_or("--agent-id <uuid> is required")?)
            .map_err(|e| format!("invalid --agent-id: {e}"))?;
    let role = parse_role(&arg_val(args, "--role").unwrap_or_else(|| "execution".to_string()))?;
    let hostname = arg_val(args, "--hostname").unwrap_or_else(detect_hostname);
    let interval_secs = arg_val(args, "--interval-secs")
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(30)
        .max(1);
    let run_once = args.iter().any(|a| a == "--once");

    let ca_pem = std::fs::read_to_string(arg_val(args, "--ca").ok_or("--ca is required")?)
        .map_err(|e| format!("read CA PEM: {e}"))?;
    let cert_pem = std::fs::read_to_string(arg_val(args, "--cert").ok_or("--cert is required")?)
        .map_err(|e| format!("read agent cert PEM: {e}"))?;
    let key_pem = std::fs::read_to_string(arg_val(args, "--key").ok_or("--key is required")?)
        .map_err(|e| format!("read agent key PEM: {e}"))?;
    let spool_path = PathBuf::from(
        arg_val(args, "--spool").unwrap_or_else(|| "/var/tmp/cuprum-agent-spool.db".to_string()),
    );

    let spool = AgentSpool::open(&spool_path, DEFAULT_AGENT_SPOOL_CAPACITY)
        .map_err(|e| format!("open agent spool SQLite: {e}"))?;
    let boot_id = detect_boot_id();
    let mut agent = NodeAgent::new(
        NodeAgentConfig {
            cluster_id,
            node_id,
            hostname,
            role,
            agent_id,
            controller_addr,
            controller_server_name: server_name,
            agent_version: env!("CARGO_PKG_VERSION").to_string(),
        },
        &ca_pem,
        &cert_pem,
        &key_pem,
        spool,
        boot_id,
    )
    .map_err(|e| format!("initialize node agent: {e}"))?;

    if run_once {
        agent
            .send_or_spool_heartbeat(AgentHealth::Healthy, true)
            .map_err(|e| format!("heartbeat spooled/error: {e}"))?;
        println!("cuprum_agent heartbeat acknowledged");
        return Ok(());
    }

    let mut backoff_secs = interval_secs;
    let mut tick: u64 = 0;
    loop {
        let include_inventory = tick.is_multiple_of(10);
        tick = tick.saturating_add(1);
        match agent.send_or_spool_heartbeat(AgentHealth::Healthy, include_inventory) {
            Ok(resp) => {
                backoff_secs = interval_secs;
                for cmd in &resp.pending_commands {
                    let _ = agent.execute_allowlisted_command(cmd);
                }
                let _ = agent.flush_spool();
            }
            Err(err) => {
                eprintln!("cuprum_agent heartbeat spooled (retry in {backoff_secs}s): {err}");
                backoff_secs = (backoff_secs.saturating_mul(2)).min(300);
            }
        }
        std::thread::sleep(Duration::from_secs(backoff_secs));
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(err) = run(&args) {
        eprintln!("cuprum_agent error: {err}");
        std::process::exit(1);
    }
}
