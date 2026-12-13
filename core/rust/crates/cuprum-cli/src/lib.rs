//! Authoritative Cuprum Rust CLI library driving `cuprumd` over UDS (Debian) or Named Pipe (Windows).

use ipc_server::{IpcRequest, IpcResponse, PROTOCOL_VERSION};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use thiserror::Error;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader as TokioBufReader};
use uuid::Uuid;

#[derive(Debug, Error)]
pub enum CliError {
    #[error("IPC connection failed: {0}")]
    IpcConnection(String),
    #[error("RPC `{code}` failed: {message}")]
    Rpc { code: String, message: String },
    #[error("invalid CLI arguments: {0}")]
    Usage(String),
    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone)]
pub enum ClientEndpoint {
    UnixSocket(PathBuf),
    WindowsNamedPipe(String),
}

impl ClientEndpoint {
    pub fn discover(explicit_socket: Option<String>, explicit_pipe: Option<String>) -> Self {
        if let Some(s) = explicit_socket {
            return Self::UnixSocket(PathBuf::from(s));
        }
        if let Some(p) = explicit_pipe {
            return Self::WindowsNamedPipe(p);
        }
        #[cfg(unix)]
        {
            let path = std::env::var("CUPRUM_SOCKET_PATH")
                .map(PathBuf::from)
                .unwrap_or_else(|_| PathBuf::from(ipc_server::DEFAULT_SOCKET_PATH));
            Self::UnixSocket(path)
        }
        #[cfg(windows)]
        {
            let pipe = std::env::var("CUPRUM_WINDOWS_PIPE")
                .unwrap_or_else(|_| ipc_server::DEFAULT_WINDOWS_PIPE.to_string());
            Self::WindowsNamedPipe(pipe)
        }
    }

    pub async fn call(&self, operation: &str, payload: Value) -> Result<Value, CliError> {
        let req = IpcRequest {
            protocol_version: PROTOCOL_VERSION.to_string(),
            request_id: Uuid::new_v4().to_string(),
            operation: operation.to_string(),
            payload,
            stream: false,
        };
        let encoded = serde_json::to_string(&req)? + "\n";

        let raw_line = match self {
            #[cfg(unix)]
            Self::UnixSocket(path) => {
                use tokio::net::UnixStream;
                let mut stream = UnixStream::connect(path).await.map_err(|e| {
                    CliError::IpcConnection(format!(
                        "Failed connecting to Unix socket `{}`: {e}",
                        path.display()
                    ))
                })?;
                stream.write_all(encoded.as_bytes()).await?;
                stream.flush().await?;
                let mut reader = TokioBufReader::new(stream);
                let mut line = String::new();
                reader.read_line(&mut line).await?;
                line
            }
            #[cfg(not(unix))]
            Self::UnixSocket(path) => {
                return Err(CliError::IpcConnection(format!(
                    "Unix sockets are unavailable on Windows host for `{}`",
                    path.display()
                )));
            }
            #[cfg(windows)]
            Self::WindowsNamedPipe(pipe) => {
                use tokio::net::windows::named_pipe::ClientOptions;
                let mut client = ClientOptions::new().open(pipe).map_err(|e| {
                    CliError::IpcConnection(format!(
                        "Failed opening Windows named pipe `{pipe}`: {e}"
                    ))
                })?;
                client.write_all(encoded.as_bytes()).await?;
                client.flush().await?;
                let mut reader = TokioBufReader::new(client);
                let mut line = String::new();
                reader.read_line(&mut line).await?;
                line
            }
            #[cfg(not(windows))]
            Self::WindowsNamedPipe(pipe) => {
                return Err(CliError::IpcConnection(format!(
                    "Windows named pipes unavailable on Unix for `{pipe}`"
                )));
            }
        };

        let resp: IpcResponse = serde_json::from_str(raw_line.trim()).map_err(|e| {
            CliError::IpcConnection(format!("Invalid IPC response JSON ({e}): {raw_line}"))
        })?;
        if resp.status == "error" {
            let err = resp.error.unwrap_or(ipc_server::IpcErrorBody {
                code: "IPC_ERROR".to_string(),
                message: "Unknown IPC failure".to_string(),
            });
            return Err(CliError::Rpc {
                code: err.code,
                message: err.message,
            });
        }
        Ok(resp.data.unwrap_or(Value::Null))
    }
}

fn flag_value(args: &[String], flag: &str) -> Option<String> {
    args.windows(2).find_map(|w| {
        if w[0] == flag {
            Some(w[1].clone())
        } else {
            None
        }
    })
}

fn has_flag(args: &[String], flag: &str) -> bool {
    args.iter().any(|a| a == flag)
}

fn format_routing_prompt(decision: &Value) -> String {
    let rec = decision
        .get("recommended_environment")
        .and_then(|v| v.as_str())
        .unwrap_or("none");
    let reason = decision
        .get("recommendation_reason")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let mut lines = vec![
        format!("Recommended: {rec} ({reason})"),
        decision
            .get("prompt")
            .and_then(|v| v.as_str())
            .unwrap_or("Where do you want to run this simulation?")
            .to_string(),
    ];
    if let Some(opts) = decision.get("options").and_then(|v| v.as_array()) {
        for opt in opts {
            let env = opt
                .get("environment")
                .and_then(|v| v.as_str())
                .unwrap_or("?");
            let compat = if opt
                .get("compatible")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
            {
                "compatible"
            } else {
                "incompatible"
            };
            let opt_reason = opt.get("reason").and_then(|v| v.as_str()).unwrap_or("");
            lines.push(format!("  - {env} [{compat}]: {opt_reason}"));
        }
    }
    lines.join("\n")
}

pub fn usage_text() -> &'static str {
    "Cuprum Authoritative Rust CLI
Usage:
  cuprum [--socket <path> | --pipe <name>] <command> [args...]

Commands:
  cuprum                          Show workstation status & pending notifications
  version                         Show Cuprum application version & update policy
  status                          Show workspace, daemon, container & update status
  health                          Check Rust daemon health & schema version
  doctor                          Run local Rust workspace, Podman & WSL2 diagnostics
  preflight [<pod|tool>]          Check common, pod, conflict & runtime readiness
  uninstall                       Show/guide data-preserving uninstallation command
  env                             Discover local OS, Debian, RAM, disk, Podman, CUDA
  storage                         Inspect 50 GB logical cache/staging budget
  category <category_id>          List tools in a registry category
  library list|search|categories|inspect
                                  Browse the 11-category inbuilt tool library
  tool <tool_id> | install|list|status <tool>
                                  Inspect or install an individual engineering tool
  update check|list|inspect|all|history|schedule|<tool>
                                  Metadata-only discovery & authorized tool updates
  notifications [--banner]        Inspect startup update availability banner
  query <search>                  Search registry tools
  resolve <tool_id>...            Resolve topological dependency order
  analyze <tool_id>               Analyze workload footprint & routing options
  route <tool_id>                 Evaluate routing and require explicit confirmation
  cancel <job_id>                 Cancel job & terminate child PID if running
  config get | set [flags]        Read or configure workspace/projects/results/WSL paths
  tools inspect|install|update    Demand-driven tool & container digest management
  containers list | build <cat>   List local Podman digests or Buildah-build category
  projects create|list|get|add-tool Manage local engineering projects in SQLite
  session status|start|events     View or create persistent workstation sessions
  backup create | list            Create or list verified SHA-256 .tar.gz backups
  restore <archive> [--sha256 ..] [--target-workspace ..]
  shutdown [--no-backup]          Clean shutdown flushing SQLite session + backup
  provision                       Inspect non-destructive Debian/WSL2 provisioning status
  drive <subcmd>                  External Google Drive adapter commands via Rust core
  colab <subcmd>                  External Google Colab CLI adapter commands via Rust core"
}

pub async fn run_cli(
    raw_args: &[String],
    explicit_endpoint: Option<ClientEndpoint>,
) -> Result<Value, CliError> {
    let mut i = 0usize;
    let mut sock_opt = None;
    let mut pipe_opt = None;
    while i < raw_args.len() {
        match raw_args[i].as_str() {
            "--socket" if i + 1 < raw_args.len() => {
                sock_opt = Some(raw_args[i + 1].clone());
                i += 2;
            }
            "--pipe" if i + 1 < raw_args.len() => {
                pipe_opt = Some(raw_args[i + 1].clone());
                i += 2;
            }
            "--help" | "-h" => {
                return Ok(json!({ "help": usage_text() }));
            }
            _ => break,
        }
    }
    let endpoint =
        explicit_endpoint.unwrap_or_else(|| ClientEndpoint::discover(sock_opt, pipe_opt));
    let rest = &raw_args[i..];
    if rest.is_empty() {
        return endpoint.call("app_status", json!({})).await;
    }

    let cmd = rest[0].as_str();
    let args = &rest[1..];

    match cmd {
        "health" => endpoint.call("health_check", json!({})).await,
        "version" => match endpoint.call("app_version", json!({})).await {
            Ok(v) => Ok(v),
            Err(CliError::IpcConnection(_)) => Ok(json!({
                "application": "cuprum",
                "version": env!("CARGO_PKG_VERSION"),
                "daemon_connected": false,
                "application_update_policy": "notify_only",
                "tool_update_policy": "user_authorized",
                "release_repository": "https://github.com/callmetechnophile/cuprum",
            })),
            Err(e) => Err(e),
        },
        "status" => endpoint.call("app_status", json!({})).await,
        "uninstall" => {
            let status = endpoint.call("app_status", json!({})).await.ok();
            let ws_root = status
                .as_ref()
                .and_then(|s| s.get("workspace").and_then(|w| w.get("workspace_root")).and_then(|v| v.as_str()))
                .unwrap_or("~/Cuprum")
                .to_string();
            Ok(json!({
                "uninstall_ready": true,
                "preserves_user_data_by_default": ["projects", "registry", "metadata", "backups", "results"],
                "workspace_root": ws_root,
                "linux_command": format!("bash distribution/linux/uninstall.sh --workspace '{ws_root}'"),
                "windows_command": ".\\distribution\\windows\\uninstall.ps1",
                "note": "No files were deleted by `cuprum uninstall`. Run the platform uninstall script above to remove runtime binaries safely.",
            }))
        }
        "doctor" => match endpoint.call("doctor", json!({})).await {
            Ok(v) => Ok(v),
            Err(CliError::IpcConnection(_)) => {
                // Offline fallback strictly inside Rust when daemon isn't started yet
                let host = environment_engine::discover_host_diagnostics(None);
                let ws = environment_engine::discover_workspace_info(None, None, true)
                    .map(|w| serde_json::to_value(w).unwrap_or_default())
                    .unwrap_or_else(|e| json!({ "found": false, "valid": false, "error": e.to_string() }));
                let checks = vec![
                    json!({
                        "name": "debian_execution_environment",
                        "status": if !cfg!(windows) && host.debian_release.is_some() { "PASS" } else if cfg!(windows) && host.wsl.debian_status == "compatible" { "WARNING" } else { "FAIL" },
                        "detail": format!("os={} wsl2={} debian_release={:?} wsl_debian={}", host.os_platform, host.is_wsl2, host.debian_release, host.wsl.debian_status),
                    }),
                    json!({
                        "name": "rootless_podman_buildah_skopeo",
                        "status": if host.podman_available && host.buildah_available && host.skopeo_available { "PASS" } else if cfg!(windows) { "WARNING" } else { "FAIL" },
                        "detail": format!("podman={} buildah={} skopeo={}", host.podman_available, host.buildah_available, host.skopeo_available),
                    }),
                ];
                Ok(json!({ "workspace": ws, "host": host, "checks": checks, "daemon_connected": false }))
            }
            Err(e) => Err(e),
        },
        "preflight" => {
            let target = args.first().cloned();
            match endpoint.call("preflight_check", json!({ "target": target })).await {
                Ok(v) => Ok(v),
                Err(CliError::IpcConnection(_)) => {
                    let host = environment_engine::discover_host_diagnostics(None);
                    let podman_ok = host.podman_available && host.buildah_available && host.skopeo_available;
                    Ok(json!({
                        "target": target.unwrap_or_else(|| "common".to_string()),
                        "daemon_connected": false,
                        "overall_status": if podman_ok || cfg!(windows) { "WARNING" } else { "FAIL" },
                        "host": host,
                        "checks": [
                            { "name": "cuprumd_ipc", "status": "WARNING", "detail": "cuprumd daemon offline; start cuprumd for full registry and pod conflict preflight." }
                        ],
                    }))
                }
                Err(e) => Err(e),
            }
        }
        "env" => endpoint.call("discover_environment", json!({})).await,
        "storage" => endpoint.call("get_storage_status", json!({})).await,
        "category" => {
            let cid = args.first().ok_or_else(|| CliError::Usage("Missing <category_id>".into()))?;
            endpoint.call("get_category", json!({ "category_id": cid })).await
        }
        "library" => match args.first().map(String::as_str) {
            Some("list") => endpoint.call("library_list", json!({})).await,
            Some("categories") => endpoint.call("library_categories", json!({})).await,
            Some("search") => {
                let q = args.get(1).ok_or_else(|| CliError::Usage("Missing <query>".into()))?;
                endpoint.call("library_search", json!({ "query": q })).await
            }
            Some("inspect") => {
                let tid = args.get(1).ok_or_else(|| CliError::Usage("Missing <tool>".into()))?;
                endpoint.call("library_inspect", json!({ "tool_id": tid })).await
            }
            _ => Err(CliError::Usage(
                "Usage: cuprum library <list|search <query>|categories|inspect <tool>>".into(),
            )),
        },
        "notifications" => endpoint.call("startup_notifications", json!({})).await,
        "tool" => match args.first().map(String::as_str) {
            Some("list") => endpoint.call("library_tool_list", json!({})).await,
            Some("status") => {
                let tid = args.get(1).ok_or_else(|| CliError::Usage("Missing <tool>".into()))?;
                endpoint.call("library_tool_status", json!({ "tool_id": tid })).await
            }
            Some("install") => {
                let tid = args.get(1).ok_or_else(|| CliError::Usage("Missing <tool>".into()))?;
                endpoint
                    .call(
                        "library_tool_install",
                        json!({
                            "tool_id": tid,
                            "requested_version": flag_value(args, "--version"),
                            "project": flag_value(args, "--project"),
                            "confirmed": has_flag(args, "--execute") || has_flag(args, "--yes") || has_flag(args, "--confirm"),
                        }),
                    )
                    .await
            }
            Some(tid) => endpoint.call("get_tool", json!({ "tool_id": tid })).await,
            None => Err(CliError::Usage(
                "Usage: cuprum tool <list|status <tool>|install <tool> [--execute]|<tool_id>>".into(),
            )),
        },
        "update" => match args.first().map(String::as_str) {
            Some("check") => {
                let tid = flag_value(args, "--tool");
                let trigger = flag_value(args, "--trigger").unwrap_or_else(|| "manual".to_string());
                let timeout = flag_value(args, "--timeout")
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(10);
                endpoint
                    .call(
                        "update_check",
                        json!({ "tool_id": tid, "trigger": trigger, "timeout_secs": timeout }),
                    )
                    .await
            }
            Some("list") => {
                let exclude: Vec<String> = flag_value(args, "--exclude")
                    .map(|s| s.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect())
                    .unwrap_or_default();
                endpoint.call("update_list", json!({ "exclude": exclude })).await
            }
            Some("inspect") => {
                let tid = args.get(1).ok_or_else(|| CliError::Usage("Missing <tool>".into()))?;
                endpoint.call("update_inspect", json!({ "tool_id": tid })).await
            }
            Some("history") => {
                let limit = flag_value(args, "--limit")
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(20);
                endpoint.call("update_history", json!({ "limit": limit })).await
            }
            Some("schedule") => endpoint.call("update_schedule", json!({})).await,
            Some("defer") => {
                let tid = args.get(1).ok_or_else(|| CliError::Usage("Missing <tool>".into()))?;
                let until = flag_value(args, "--until")
                    .ok_or_else(|| CliError::Usage("Missing --until <iso-timestamp>".into()))?;
                endpoint.call("update_defer", json!({ "tool_id": tid, "until": until })).await
            }
            Some("ignore") => {
                let tid = args.get(1).ok_or_else(|| CliError::Usage("Missing <tool>".into()))?;
                let ver = flag_value(args, "--version")
                    .ok_or_else(|| CliError::Usage("Missing --version <ver>".into()))?;
                endpoint.call("update_ignore", json!({ "tool_id": tid, "version": ver })).await
            }
            Some("all") => {
                let exclude: Vec<String> = flag_value(args, "--exclude")
                    .map(|s| s.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect())
                    .unwrap_or_default();
                let selected: Option<Vec<String>> = flag_value(args, "--selected")
                    .map(|s| s.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect());
                let confirmed = has_flag(args, "--yes") || has_flag(args, "--confirm");
                endpoint
                    .call(
                        "update_all",
                        json!({
                            "exclude": exclude,
                            "selected": selected,
                            "confirmed": confirmed,
                        }),
                    )
                    .await
            }
            Some(tid) => {
                let confirmed = has_flag(args, "--yes") || has_flag(args, "--confirm");
                endpoint
                    .call("update_tool", json!({ "tool_id": tid, "confirmed": confirmed }))
                    .await
            }
            None => {
                let app_ver = endpoint.call("app_version", json!({})).await?;
                let tool_plan = endpoint.call("update_list", json!({ "exclude": [] })).await?;
                let sched = endpoint.call("update_schedule", json!({})).await?;
                Ok(json!({
                    "separation_enforced": true,
                    "application_update": {
                        "current_version": app_ver.get("version").cloned().unwrap_or(Value::Null),
                        "policy": "notify_only",
                        "command_linux": "bash distribution/linux/update.sh",
                        "command_windows": ".\\distribution\\windows\\update.ps1",
                    },
                    "engineering_tool_updates": {
                        "policy": "user_authorized",
                        "discovery_schedule": sched,
                        "eligible_plan": tool_plan,
                        "commands": [
                            "cuprum update check",
                            "cuprum update list",
                            "cuprum update <tool> --yes",
                            "cuprum update all --yes"
                        ]
                    }
                }))
            }
        },
        "query" => {
            let q = args.first().map(String::as_str).unwrap_or("");
            endpoint.call("query_registry", json!({ "search": q })).await
        }
        "resolve" => {
            if args.is_empty() {
                return Err(CliError::Usage("Provide at least one <tool_id>".into()));
            }
            endpoint.call("resolve_dependencies", json!({ "tool_ids": args })).await
        }
        "analyze" => {
            let tid = args.first().ok_or_else(|| CliError::Usage("Missing <tool_id>".into()))?;
            let input_mb = flag_value(args, "--input-mb").and_then(|s| s.parse::<f64>().ok());
            let mesh_elements = flag_value(args, "--mesh-elements").and_then(|s| s.parse::<u64>().ok());
            let project_path = flag_value(args, "--project-path");
            let gpu = has_flag(args, "--gpu");
            let hybrid = has_flag(args, "--hybrid");
            endpoint
                .call(
                    "analyze_workload",
                    json!({
                        "tool_id": tid,
                        "input_file_size_mb": input_mb,
                        "mesh_elements": mesh_elements,
                        "project_path": project_path,
                        "gpu_requested": gpu,
                        "hybrid_supported": hybrid,
                    }),
                )
                .await
        }
        "route" => {
            let tid = args.first().ok_or_else(|| CliError::Usage("Missing <tool_id>".into()))?;
            let input_mb = flag_value(args, "--input-mb").and_then(|s| s.parse::<f64>().ok());
            let mesh_elements = flag_value(args, "--mesh-elements").and_then(|s| s.parse::<u64>().ok());
            let gpu = has_flag(args, "--gpu");
            let hybrid = has_flag(args, "--hybrid");
            let analysis = endpoint
                .call(
                    "analyze_workload",
                    json!({
                        "tool_id": tid,
                        "input_file_size_mb": input_mb,
                        "mesh_elements": mesh_elements,
                        "gpu_requested": gpu,
                        "hybrid_supported": hybrid,
                    }),
                )
                .await?;
            let decision = analysis.get("routing").cloned().unwrap_or(Value::Null);
            let job_id = decision
                .get("job_id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();

            let selected_env = if let Some(sel) = flag_value(args, "--select") {
                sel
            } else {
                println!("{}", format_routing_prompt(&decision));
                print!("> ");
                std::io::stdout().flush()?;
                let mut buf = String::new();
                BufReader::new(std::io::stdin()).read_line(&mut buf)?;
                buf.trim().to_ascii_lowercase()
            };
            if matches!(selected_env.as_str(), "" | "cancel" | "abort" | "quit" | "n" | "no") {
                return Err(CliError::Usage(format!(
                    "Execution cancelled before start for job `{job_id}`."
                )));
            }
            let scheduled = endpoint
                .call(
                    "confirm_execution",
                    json!({
                        "job_id": job_id,
                        "selected_environment": selected_env,
                        "confirmed_by_user": true,
                        "allow_fallback": false,
                    }),
                )
                .await?;
            Ok(json!({ "analysis": analysis, "scheduled_job": scheduled }))
        }
        "cancel" => {
            let jid = args.first().ok_or_else(|| CliError::Usage("Missing <job_id>".into()))?;
            endpoint.call("cancel_job", json!({ "job_id": jid })).await
        }
        "config" => match args.first().map(String::as_str) {
            Some("get") => endpoint.call("config_get", json!({})).await,
            Some("set") => endpoint
                .call(
                    "config_set",
                    json!({
                        "workspace_root": flag_value(args, "--workspace-root"),
                        "projects_root": flag_value(args, "--projects-root"),
                        "results_root": flag_value(args, "--results-root"),
                        "wsl_storage_root": flag_value(args, "--wsl-storage-root"),
                        "create_dirs": has_flag(args, "--create-dirs"),
                    }),
                )
                .await,
            _ => Err(CliError::Usage("Usage: cuprum config <get|set ...>".into())),
        },
        "tools" => match (args.first().map(String::as_str), args.get(1)) {
            (Some("inspect"), Some(tid)) => endpoint.call("tool_inspect_local", json!({ "tool_id": tid })).await,
            (Some("install"), Some(tid)) => endpoint
                .call(
                    "tool_install",
                    json!({
                        "tool_id": tid,
                        "project": flag_value(args, "--project"),
                        "execute_build": has_flag(args, "--execute"),
                    }),
                )
                .await,
            (Some("update"), Some(tid)) => endpoint
                .call(
                    "tool_update",
                    json!({
                        "tool_id": tid,
                        "execute_build": has_flag(args, "--execute"),
                    }),
                )
                .await,
            _ => Err(CliError::Usage("Usage: cuprum tools <inspect|install|update> <tool_id>".into())),
        },
        "containers" => match args.first().map(String::as_str) {
            Some("list") => endpoint.call("container_list", json!({})).await,
            Some("build") => {
                let img = args.get(1).ok_or_else(|| CliError::Usage("Missing <category_image>".into()))?;
                endpoint.call("container_build", json!({ "category_image": img })).await
            }
            _ => Err(CliError::Usage("Usage: cuprum containers <list|build <category_image>>".into())),
        },
        "projects" => match args.first().map(String::as_str) {
            Some("create") => {
                let name = args.get(1).ok_or_else(|| CliError::Usage("Missing project <name>".into()))?;
                endpoint
                    .call(
                        "project_create",
                        json!({
                            "name": name,
                            "description": flag_value(args, "--description").unwrap_or_default(),
                            "primary_tool_id": flag_value(args, "--tool"),
                        }),
                    )
                    .await
            }
            Some("list") => endpoint.call("project_list", json!({})).await,
            Some("get") => {
                let name = args.get(1).ok_or_else(|| CliError::Usage("Missing <project>".into()))?;
                endpoint.call("project_get", json!({ "project": name })).await
            }
            Some("add-tool") => {
                let name = args.get(1).ok_or_else(|| CliError::Usage("Missing <project>".into()))?;
                let tid = args.get(2).ok_or_else(|| CliError::Usage("Missing <tool_id>".into()))?;
                endpoint
                    .call("project_associate_tool", json!({ "project": name, "tool_id": tid }))
                    .await
            }
            _ => Err(CliError::Usage("Usage: cuprum projects <create|list|get|add-tool>".into())),
        },
        "session" => match args.first().map(String::as_str) {
            Some("status") => endpoint.call("session_status", json!({})).await,
            Some("start") => endpoint.call("session_start", json!({})).await,
            Some("events") => {
                let limit = flag_value(args, "--limit").and_then(|s| s.parse::<u64>().ok()).unwrap_or(50);
                endpoint.call("session_events", json!({ "limit": limit })).await
            }
            _ => Err(CliError::Usage("Usage: cuprum session <status|start|events>".into())),
        },
        "backup" => match args.first().map(String::as_str) {
            Some("create") => endpoint.call("backup_create", json!({})).await,
            Some("list") => endpoint.call("backup_list", json!({})).await,
            _ => Err(CliError::Usage("Usage: cuprum backup <create|list>".into())),
        },
        "restore" => {
            let arch = args.first().ok_or_else(|| CliError::Usage("Missing <archive_path>".into()))?;
            endpoint
                .call(
                    "restore_archive",
                    json!({
                        "archive_path": arch,
                        "expected_sha256": flag_value(args, "--sha256"),
                        "target_workspace_root": flag_value(args, "--target-workspace"),
                    }),
                )
                .await
        }
        "shutdown" => endpoint
            .call(
                "system_shutdown",
                json!({ "create_backup": !has_flag(args, "--no-backup") }),
            )
            .await,
        "provision" => endpoint.call("provision_plan", json!({})).await,
        "drive" => match args.first().map(String::as_str) {
            Some("status") => endpoint.call("google_sync_status", json!({})).await,
            Some("account") => endpoint.call("google_account_status", json!({})).await,
            Some("history") => endpoint.call("google_sync_history", json!({})).await,
            Some("disconnect") => endpoint.call("google_disconnect", json!({})).await,
            Some("revoke") => endpoint.call("google_revoke_access", json!({})).await,
            Some("resolve-conflict") => {
                let cid = args.get(1).ok_or_else(|| CliError::Usage("Missing <conflict_id>".into()))?;
                let res = args.get(2).ok_or_else(|| CliError::Usage("Missing <keep_local|keep_remote|keep_both>".into()))?;
                endpoint
                    .call("google_resolve_conflict", json!({ "conflict_id": cid, "resolution": res }))
                    .await
            }
            Some("auth") => endpoint
                .call(
                    "adapter_external_op",
                    json!({
                        "service": "google_oauth",
                        "operation": "authenticate",
                        "idempotent": false,
                        "adapter_payload": {
                            "print_url_only": has_flag(args, "--print-url-only"),
                            "environment": flag_value(args, "--env").unwrap_or_else(|| "prod".to_string()),
                        }
                    }),
                )
                .await,
            Some("connect") => {
                let url = args.get(1).ok_or_else(|| CliError::Usage("Missing <folder_url>".into()))?;
                endpoint
                    .call(
                        "adapter_external_op",
                        json!({
                            "service": "google_drive",
                            "operation": "validate_folder",
                            "idempotent": true,
                            "adapter_payload": {
                                "folder_url": url,
                                "allow_public_link": has_flag(args, "--allow-public-link"),
                                "sync_projects": has_flag(args, "--sync-projects"),
                                "sync_results": has_flag(args, "--sync-results"),
                            }
                        }),
                    )
                    .await
            }
            Some("sync") => {
                let path = args.get(1).ok_or_else(|| CliError::Usage("Missing <local_dir_or_file>".into()))?;
                let sub = flag_value(args, "--subfolder").unwrap_or_else(|| "registry".to_string());
                endpoint
                    .call(
                        "adapter_external_op",
                        json!({
                            "service": "google_drive",
                            "operation": "sync_bidirectional",
                            "idempotent": true,
                            "adapter_payload": {
                                "local_path": path,
                                "target_subfolder": sub,
                            }
                        }),
                    )
                    .await
            }
            _ => Err(CliError::Usage("Usage: cuprum drive <status|account|history|auth|connect|sync|resolve-conflict|disconnect|revoke>".into())),
        },
        "colab" => match args.first().map(String::as_str) {
            Some("detect") => endpoint
                .call(
                    "adapter_external_op",
                    json!({
                        "service": "google_colab",
                        "operation": "detect_cli",
                        "idempotent": true,
                        "adapter_payload": {}
                    }),
                )
                .await,
            Some("sessions") => endpoint
                .call(
                    "adapter_external_op",
                    json!({
                        "service": "google_colab",
                        "operation": "list_sessions",
                        "idempotent": true,
                        "adapter_payload": {}
                    }),
                )
                .await,
            _ => Err(CliError::Usage("Usage: cuprum colab <detect|sessions>".into())),
        },
        other => Err(CliError::Usage(format!("Unknown command `{other}`\n\n{}", usage_text()))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cuprum_core::CuprumEngine;
    use std::sync::Arc;
    use storage_manager::StorageUsage;
    use tokio::sync::Mutex;

    #[tokio::test]
    async fn rust_cli_executes_health_doctor_projects_session_and_backup_over_real_ipc() {
        let tmp = std::env::temp_dir().join(format!("cuprum-cli-e2e-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let db_path = tmp.join("cuprum.sqlite");
        let reg_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("..")
            .join("..")
            .join("registry")
            .join("data")
            .join("electronics-tools.json");

        let engine = Arc::new(Mutex::new(
            CuprumEngine::open(&reg_path, Some(&db_path), StorageUsage::default()).unwrap(),
        ));
        let (tx, rx) = tokio::sync::watch::channel(false);

        #[cfg(windows)]
        let endpoint = {
            let pipe = format!(r"\\.\pipe\cuprum-cli-test-{}", Uuid::new_v4());
            let pipe_clone = pipe.clone();
            let eng = Arc::clone(&engine);
            tokio::spawn(async move {
                let _ = ipc_server::serve_windows_named_pipe(&pipe_clone, eng, rx).await;
            });
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            ClientEndpoint::WindowsNamedPipe(pipe)
        };

        #[cfg(unix)]
        let endpoint = {
            let sock = tmp.join("cli.sock");
            let sock_clone = sock.clone();
            let eng = Arc::clone(&engine);
            tokio::spawn(async move {
                let _ = ipc_server::serve_unix_socket(&sock_clone, eng, rx).await;
            });
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            ClientEndpoint::UnixSocket(sock)
        };

        let h = run_cli(&["health".into()], Some(endpoint.clone()))
            .await
            .unwrap();
        assert_eq!(h["status"], "ok");
        assert!(h["schema_version"].as_i64().unwrap_or(0) >= 4);

        let bare = run_cli(&[], Some(endpoint.clone())).await.unwrap();
        assert_eq!(bare["application"]["application"], "cuprum");

        let ver = run_cli(&["version".into()], Some(endpoint.clone()))
            .await
            .unwrap();
        assert_eq!(ver["application_update_policy"], "notify_only");
        assert_eq!(ver["tool_update_policy"], "user_authorized");

        let st = run_cli(&["status".into()], Some(endpoint.clone()))
            .await
            .unwrap();
        assert!(st["tools_loaded"].as_u64().unwrap_or(0) >= 138);

        let upd_overview = run_cli(&["update".into()], Some(endpoint.clone()))
            .await
            .unwrap();
        assert_eq!(upd_overview["separation_enforced"], true);

        let uninst = run_cli(&["uninstall".into()], Some(endpoint.clone()))
            .await
            .unwrap();
        assert_eq!(uninst["uninstall_ready"], true);

        let lib_list = run_cli(&["library".into(), "list".into()], Some(endpoint.clone()))
            .await
            .unwrap();
        assert_eq!(lib_list["total"].as_u64(), Some(138));

        let lib_cats = run_cli(
            &["library".into(), "categories".into()],
            Some(endpoint.clone()),
        )
        .await
        .unwrap();
        assert_eq!(lib_cats["total"].as_u64(), Some(11));

        let lib_search = run_cli(
            &["library".into(), "search".into(), "verilator".into()],
            Some(endpoint.clone()),
        )
        .await
        .unwrap();
        assert!(lib_search["total"].as_u64().unwrap_or(0) >= 1);

        let lib_inspect = run_cli(
            &["library".into(), "inspect".into(), "yosys".into()],
            Some(endpoint.clone()),
        )
        .await
        .unwrap();
        assert_eq!(lib_inspect["tool"]["id"], "yosys");

        let upd_sched = run_cli(
            &["update".into(), "schedule".into()],
            Some(endpoint.clone()),
        )
        .await
        .unwrap();
        assert_eq!(upd_sched["interval_hours"].as_i64(), Some(336));
        assert_eq!(upd_sched["metadata_only_enforced"], true);

        let notif = run_cli(&["notifications".into()], Some(endpoint.clone()))
            .await
            .unwrap();
        assert_eq!(notif["no_tools_modified"], true);

        let doc = run_cli(&["doctor".into()], Some(endpoint.clone()))
            .await
            .unwrap();
        assert!(doc["host"]["architecture"].as_str().is_some());
        assert!(doc["checks"]
            .as_array()
            .map(|a| !a.is_empty())
            .unwrap_or(false));

        let pre_pcb = run_cli(
            &["preflight".into(), "cuprum-pcb".into()],
            Some(endpoint.clone()),
        )
        .await
        .unwrap();
        assert_eq!(pre_pcb["pod_resolution"]["target_pod"], "cuprum-pcb");
        assert!(pre_pcb["checks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["name"] == "conflict:CONFLICT-04"));

        let ws_root = tmp.join("user_ws");
        run_cli(
            &[
                "config".into(),
                "set".into(),
                "--workspace-root".into(),
                ws_root.display().to_string(),
                "--create-dirs".into(),
            ],
            Some(endpoint.clone()),
        )
        .await
        .unwrap();

        let proj = run_cli(
            &[
                "projects".into(),
                "create".into(),
                "rf-filter".into(),
                "--tool".into(),
                "qucs_s".into(),
            ],
            Some(endpoint.clone()),
        )
        .await
        .unwrap();
        assert_eq!(proj["name"], "rf-filter");

        let route_res = run_cli(
            &[
                "route".into(),
                "ngspice".into(),
                "--input-mb".into(),
                "5".into(),
                "--select".into(),
                "local".into(),
            ],
            Some(endpoint.clone()),
        )
        .await
        .unwrap();
        assert_eq!(route_res["scheduled_job"]["state"], "queued");

        let sd = run_cli(&["shutdown".into()], Some(endpoint.clone()))
            .await
            .unwrap();
        assert_eq!(sd["clean_shutdown"], true);
        assert!(sd["backup"]["archive_path"].as_str().is_some());

        let _ = tx.send(true);
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
