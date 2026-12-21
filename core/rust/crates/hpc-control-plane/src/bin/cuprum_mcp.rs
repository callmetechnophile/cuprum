//! `cuprum_mcp` — stdio JSON-RPC 2.0 MCP server for Cuprum HPC (`H7`).

use hpc_control_plane::accounting::AccountingLedger;
use hpc_control_plane::mcp::{
    load_registry_if_present, LocalLabOpenPbsAdapter, McpAuthStore, McpServer, McpServerConfig,
    MAX_MCP_TOOL_OUTPUT_BYTES,
};
use hpc_control_plane::store::ControllerStore;
use scheduler_engine::openpbs::OpenPbsAdapter;
use std::io::{BufReader, BufWriter};
use std::path::PathBuf;
use uuid::Uuid;

fn arg_val(args: &[String], flag: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone())
}

fn has_flag(args: &[String], flag: &str) -> bool {
    args.iter().any(|a| a == flag)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if has_flag(&args, "--help") || has_flag(&args, "-h") {
        println!(
            "cuprum_mcp --db <sqlite_path> --cluster-id <uuid> --client-id <uuid> [--registry <json>] [--mock-openpbs]"
        );
        return;
    }

    let db_path = PathBuf::from(
        arg_val(&args, "--db").expect("`--db <sqlite_path>` is required for cuprum_mcp"),
    );
    let cluster_id: Uuid = arg_val(&args, "--cluster-id")
        .and_then(|s| Uuid::parse_str(&s).ok())
        .expect("`--cluster-id <uuid>` is required");
    let client_id: Uuid = arg_val(&args, "--client-id")
        .and_then(|s| Uuid::parse_str(&s).ok())
        .expect("`--client-id <uuid>` is required");
    let reg_path = arg_val(&args, "--registry").map(PathBuf::from);
    let mock_openpbs = has_flag(&args, "--mock-openpbs");

    let store = ControllerStore::open(&db_path).expect("failed to open controller store");
    let accounting = AccountingLedger::open(&db_path).expect("failed to open accounting ledger");
    let auth = McpAuthStore::open(&db_path).expect("failed to open MCP auth store");
    let registry = load_registry_if_present(reg_path.as_deref());
    let config = McpServerConfig {
        active_client_id: client_id,
        default_cluster_id: cluster_id,
        max_output_bytes: MAX_MCP_TOOL_OUTPUT_BYTES,
    };

    let stdin = BufReader::new(std::io::stdin().lock());
    let stdout = BufWriter::new(std::io::stdout().lock());

    if mock_openpbs {
        let server = McpServer {
            store,
            accounting,
            auth,
            scheduler: LocalLabOpenPbsAdapter::new(),
            registry,
            config,
        };
        if let Err(e) = server.serve_stdio(stdin, stdout) {
            eprintln!("cuprum_mcp error: {e}");
            std::process::exit(1);
        }
    } else {
        let server = McpServer {
            store,
            accounting,
            auth,
            scheduler: OpenPbsAdapter::system_default(),
            registry,
            config,
        };
        if let Err(e) = server.serve_stdio(stdin, stdout) {
            eprintln!("cuprum_mcp error: {e}");
            std::process::exit(1);
        }
    }
}
