//! Authoritative Cuprum Rust CLI library driving `cuprumd` over UDS (Debian) or Named Pipe (Windows).

#[cfg(not(target_os = "linux"))]
compile_error!(
    "Cuprum builds exclusively for Linux systems (including Linux/WSL2 hosted on Windows)."
);

pub mod activation;
pub mod monitor;
pub mod release_verify;
pub mod terminal;

use ipc_server::{IpcRequest, IpcResponse, PROTOCOL_VERSION};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, IsTerminal, Write};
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
}

impl ClientEndpoint {
    pub fn discover(explicit_socket: Option<String>) -> Self {
        if let Some(s) = explicit_socket {
            return Self::UnixSocket(PathBuf::from(s));
        }
        Self::UnixSocket(ipc_server::resolve_default_socket_path())
    }

    pub fn endpoint_string(&self) -> String {
        match self {
            Self::UnixSocket(path) => path.display().to_string(),
        }
    }

    fn default_wait_ms(&self) -> u64 {
        std::env::var("CUPRUM_IPC_WAIT_MS")
            .ok()
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or_else(|| {
                let is_default = match self {
                    Self::UnixSocket(p) => p == ipc_server::resolve_default_socket_path().as_path(),
                };
                if is_default {
                    2500
                } else {
                    0
                }
            })
    }

    pub async fn call(&self, operation: &str, payload: Value) -> Result<Value, CliError> {
        self.call_with_wait(operation, payload, self.default_wait_ms())
            .await
    }

    pub async fn call_with_wait(
        &self,
        operation: &str,
        payload: Value,
        wait_ms: u64,
    ) -> Result<Value, CliError> {
        let req = IpcRequest {
            protocol_version: PROTOCOL_VERSION.to_string(),
            request_id: Uuid::new_v4().to_string(),
            operation: operation.to_string(),
            payload,
            stream: false,
        };
        let encoded = serde_json::to_string(&req)? + "\n";
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(wait_ms);

        let raw_line = match self {
            Self::UnixSocket(path) => {
                use tokio::net::UnixStream;
                let mut stream = loop {
                    match UnixStream::connect(path).await {
                        Ok(s) => break s,
                        Err(e) => {
                            if std::time::Instant::now() < deadline
                                && matches!(
                                    e.kind(),
                                    std::io::ErrorKind::NotFound
                                        | std::io::ErrorKind::ConnectionRefused
                                )
                            {
                                tokio::time::sleep(std::time::Duration::from_millis(150)).await;
                                continue;
                            }
                            return Err(CliError::IpcConnection(format!(
                                "Failed connecting to Unix socket `{}`: {e}",
                                path.display()
                            )));
                        }
                    }
                };
                stream.write_all(encoded.as_bytes()).await?;
                stream.flush().await?;
                let mut reader = TokioBufReader::new(stream);
                let mut line = String::new();
                reader.read_line(&mut line).await?;
                line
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

pub fn resolve_interactive_edition_choice<R: BufRead, W: Write>(
    tool_name: &str,
    editions: &[Value],
    reader: &mut R,
    writer: &mut W,
) -> Result<(String, bool), CliError> {
    if editions.is_empty() {
        return Err(CliError::Usage(format!(
            "No editions registered for `{tool_name}`"
        )));
    }
    let default_idx = editions
        .iter()
        .position(|e| {
            e.get("is_default")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
        })
        .unwrap_or(0);

    loop {
        writeln!(writer, "\nSelect edition for {tool_name}:")?;
        for (idx, ed) in editions.iter().enumerate() {
            let id = ed.get("id").and_then(|v| v.as_str()).unwrap_or("unknown");
            let label = ed.get("label").and_then(|v| v.as_str()).unwrap_or(id);
            let license = ed
                .get("license")
                .and_then(|v| v.as_str())
                .unwrap_or("unspecified");
            let req_lic = ed
                .get("requires_license")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let def_tag = if idx == default_idx { " [default]" } else { "" };
            let lic_tag = if req_lic {
                format!("license required: {license}")
            } else {
                license.to_string()
            };
            writeln!(
                writer,
                "  [{}] {label} ({id}) - {lic_tag}{def_tag}",
                idx + 1
            )?;
        }
        write!(
            writer,
            "Enter choice [{}] (or 'q' to cancel): ",
            default_idx + 1
        )?;
        writer.flush()?;

        let mut line = String::new();
        let read_n = reader.read_line(&mut line)?;
        if read_n == 0 {
            return Err(CliError::Usage("Edition selection cancelled (EOF)".into()));
        }
        let trimmed = line.trim();
        if trimmed.eq_ignore_ascii_case("q") || trimmed.eq_ignore_ascii_case("cancel") {
            return Err(CliError::Usage(
                "Edition selection cancelled by user".into(),
            ));
        }
        let chosen = if trimmed.is_empty() {
            &editions[default_idx]
        } else if let Ok(num) = trimmed.parse::<usize>() {
            if num == 0 || num > editions.len() {
                writeln!(writer, "Invalid selection `{trimmed}`.")?;
                continue;
            }
            &editions[num - 1]
        } else if let Some(ed) = editions.iter().find(|e| {
            e.get("id")
                .and_then(|v| v.as_str())
                .is_some_and(|id| id.eq_ignore_ascii_case(trimmed))
        }) {
            ed
        } else {
            writeln!(writer, "Unknown edition `{trimmed}`.")?;
            continue;
        };

        let chosen_id = chosen
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("basic")
            .to_string();
        let req_license = chosen
            .get("requires_license")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if !req_license {
            return Ok((chosen_id, false));
        }

        let prompt = chosen
            .get("license_prompt")
            .and_then(|v| v.as_str())
            .unwrap_or("Do you have an active commercial license for this edition?");
        write!(writer, "{prompt} [y/N]: ")?;
        writer.flush()?;
        let mut ans = String::new();
        let _ = reader.read_line(&mut ans)?;
        let low = ans.trim().to_ascii_lowercase();
        if matches!(low.as_str(), "y" | "yes") {
            return Ok((chosen_id, true));
        }
        let denied = chosen
            .get("denied_message")
            .and_then(|v| v.as_str())
            .unwrap_or("Commercial license required for this edition.");
        let sales = chosen.get("sales_url").and_then(|v| v.as_str());
        let faq = chosen.get("faq_url").and_then(|v| v.as_str());
        writeln!(writer, "\n{denied}")?;
        if let Some(s) = sales {
            writeln!(writer, "  Sales / Licensing: {s}")?;
        }
        if let Some(f) = faq {
            writeln!(writer, "  FAQs: {f}")?;
        }
        writeln!(writer, "Returning to edition selector...")?;
    }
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

pub fn prompt_batch_update_confirmation<R: BufRead, W: Write>(
    plan_envelope: &Value,
    reader: &mut R,
    writer: &mut W,
) -> Result<bool, CliError> {
    let plan = plan_envelope.get("plan").unwrap_or(plan_envelope);
    let eligible = plan
        .get("eligible_updates")
        .and_then(|v| v.as_array())
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let excluded = plan
        .get("excluded_or_ineligible")
        .and_then(|v| v.as_array())
        .map(Vec::as_slice)
        .unwrap_or(&[]);

    if eligible.is_empty() {
        return Ok(false);
    }

    writeln!(
        writer,
        "\nCuprum Batch Upgrade Plan ({} eligible, {} skipped/ineligible):",
        eligible.len(),
        excluded.len()
    )?;
    for item in eligible {
        let tid = item.get("tool_id").and_then(|v| v.as_str()).unwrap_or("?");
        let cur = item
            .get("installed_version")
            .and_then(|v| v.as_str())
            .unwrap_or("?");
        let avail = item
            .get("available_version")
            .and_then(|v| v.as_str())
            .unwrap_or("?");
        let ed = item
            .get("installed_edition")
            .and_then(|v| v.as_str())
            .map(|e| format!(" [edition: {e}]"))
            .unwrap_or_default();
        writeln!(writer, "  - {tid}: {cur} -> {avail}{ed}")?;
    }
    for item in excluded {
        let tid = item.get("tool_id").and_then(|v| v.as_str()).unwrap_or("?");
        let reason = item
            .get("reasons")
            .and_then(|v| v.as_array())
            .and_then(|a| a.first())
            .and_then(|v| v.as_str())
            .unwrap_or("ineligible");
        writeln!(writer, "  * SKIP {tid}: {reason}")?;
    }
    write!(
        writer,
        "Proceed with upgrading all {} eligible tool(s)? [y/N]: ",
        eligible.len()
    )?;
    writer.flush()?;

    let mut line = String::new();
    let _ = reader.read_line(&mut line)?;
    Ok(matches!(
        line.trim().to_ascii_lowercase().as_str(),
        "y" | "yes"
    ))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectCliAction {
    Create {
        name: String,
        description: String,
        primary_tool_id: Option<String>,
        idempotency_key: Option<String>,
    },
    Open {
        name: String,
    },
    List,
    Delete {
        name: String,
        confirmed: bool,
    },
    Active,
}

/// Parses M0 `--project` CLI forms (`n <name>`, `o <name>`, `ls`, `d <name> [--confirm]`, `active`).
pub fn parse_project_cli_args(args: &[String]) -> Result<Option<ProjectCliAction>, CliError> {
    if args.first().map(String::as_str) != Some("--project") {
        return Ok(None);
    }
    let usage =
        "Usage: cuprum --project <n <name> | o <name> | ls | d <name> [--confirm] | active>";
    let op = args
        .get(1)
        .map(String::as_str)
        .ok_or_else(|| CliError::Usage(usage.into()))?;
    let rest = &args[2..];
    match op {
        "n" => {
            let name = rest
                .first()
                .filter(|s| !s.starts_with("--"))
                .cloned()
                .ok_or_else(|| CliError::Usage(usage.into()))?;
            let tail = &rest[1..];
            let mut idx = 0usize;
            let mut description = String::new();
            let mut primary_tool_id = None;
            let mut idempotency_key = None;
            while idx < tail.len() {
                match tail[idx].as_str() {
                    "--description" if idx + 1 < tail.len() => {
                        description = tail[idx + 1].clone();
                        idx += 2;
                    }
                    "--tool" if idx + 1 < tail.len() => {
                        primary_tool_id = Some(tail[idx + 1].clone());
                        idx += 2;
                    }
                    "--idempotency-key" if idx + 1 < tail.len() => {
                        idempotency_key = Some(tail[idx + 1].clone());
                        idx += 2;
                    }
                    _ => return Err(CliError::Usage(usage.into())),
                }
            }
            Ok(Some(ProjectCliAction::Create {
                name,
                description,
                primary_tool_id,
                idempotency_key,
            }))
        }
        "o" => {
            if rest.len() != 1 || rest[0].starts_with("--") {
                return Err(CliError::Usage(usage.into()));
            }
            Ok(Some(ProjectCliAction::Open {
                name: rest[0].clone(),
            }))
        }
        "ls" => {
            if !rest.is_empty() {
                return Err(CliError::Usage(usage.into()));
            }
            Ok(Some(ProjectCliAction::List))
        }
        "d" => {
            let name = rest
                .first()
                .filter(|s| !s.starts_with("--"))
                .cloned()
                .ok_or_else(|| CliError::Usage(usage.into()))?;
            let tail = &rest[1..];
            let confirmed = match tail {
                [] => false,
                [flag] if flag == "--confirm" || flag == "--yes" => true,
                _ => return Err(CliError::Usage(usage.into())),
            };
            Ok(Some(ProjectCliAction::Delete { name, confirmed }))
        }
        "active" => {
            if !rest.is_empty() {
                return Err(CliError::Usage(usage.into()));
            }
            Ok(Some(ProjectCliAction::Active))
        }
        _ => Err(CliError::Usage(usage.into())),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MutationCliAction {
    Status {
        project: Option<String>,
    },
    Activate {
        project: String,
        reason: String,
        approve: bool,
    },
    Deactivate {
        project: Option<String>,
        reason: String,
    },
    Restrict {
        project: Option<String>,
        reason: String,
    },
    Capabilities,
}

pub fn parse_mutation_cli_args(args: &[String]) -> Result<Option<MutationCliAction>, CliError> {
    if args.is_empty() || args[0] != "--mutation" {
        return Ok(None);
    }
    let usage = "Usage: cuprum --mutation status [--project <name>] | activate --project <name> [--reason <text>] --approve | deactivate [--project <name>] [--reason <text>] | restrict [--project <name>] [--reason <text>] | capabilities";
    let Some(sub) = args.get(1).map(|s| s.as_str()) else {
        return Err(CliError::Usage(usage.into()));
    };
    let rest = &args[2..];
    match sub {
        "status" => {
            let mut project = None;
            let mut idx = 0;
            while idx < rest.len() {
                match rest[idx].as_str() {
                    "--project" if idx + 1 < rest.len() => {
                        project = Some(rest[idx + 1].clone());
                        idx += 2;
                    }
                    _ => return Err(CliError::Usage(usage.into())),
                }
            }
            Ok(Some(MutationCliAction::Status { project }))
        }
        "activate" => {
            let mut project = None;
            let mut reason = "explicit_cli_activation".to_string();
            let mut approve = false;
            let mut idx = 0;
            while idx < rest.len() {
                match rest[idx].as_str() {
                    "--project" if idx + 1 < rest.len() => {
                        project = Some(rest[idx + 1].clone());
                        idx += 2;
                    }
                    "--reason" if idx + 1 < rest.len() => {
                        reason = rest[idx + 1].clone();
                        idx += 2;
                    }
                    "--approve" => {
                        approve = true;
                        idx += 1;
                    }
                    _ => return Err(CliError::Usage(usage.into())),
                }
            }
            let Some(project) = project else {
                return Err(CliError::Usage(usage.into()));
            };
            Ok(Some(MutationCliAction::Activate {
                project,
                reason,
                approve,
            }))
        }
        "deactivate" => {
            let mut project = None;
            let mut reason = "cli_deactivate".to_string();
            let mut idx = 0;
            while idx < rest.len() {
                match rest[idx].as_str() {
                    "--project" if idx + 1 < rest.len() => {
                        project = Some(rest[idx + 1].clone());
                        idx += 2;
                    }
                    "--reason" if idx + 1 < rest.len() => {
                        reason = rest[idx + 1].clone();
                        idx += 2;
                    }
                    _ => return Err(CliError::Usage(usage.into())),
                }
            }
            Ok(Some(MutationCliAction::Deactivate { project, reason }))
        }
        "restrict" => {
            let mut project = None;
            let mut reason = "cli_emergency_restrict".to_string();
            let mut idx = 0;
            while idx < rest.len() {
                match rest[idx].as_str() {
                    "--project" if idx + 1 < rest.len() => {
                        project = Some(rest[idx + 1].clone());
                        idx += 2;
                    }
                    "--reason" if idx + 1 < rest.len() => {
                        reason = rest[idx + 1].clone();
                        idx += 2;
                    }
                    _ => return Err(CliError::Usage(usage.into())),
                }
            }
            Ok(Some(MutationCliAction::Restrict { project, reason }))
        }
        "capabilities" => {
            if !rest.is_empty() {
                return Err(CliError::Usage(usage.into()));
            }
            Ok(Some(MutationCliAction::Capabilities))
        }
        _ => Err(CliError::Usage(usage.into())),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContextCliAction {
    Status {
        project: Option<String>,
    },
    Reconcile {
        project: Option<String>,
    },
    Query {
        project: Option<String>,
        entity_kind: Option<String>,
        label_contains: Option<String>,
        limit: usize,
    },
    Traverse {
        project: Option<String>,
        start_node_id: String,
        max_depth: usize,
        rel_type: Option<String>,
    },
    Tombstone {
        project: String,
        node_id: String,
    },
    Purge {
        project: String,
    },
    Export {
        project: Option<String>,
        out_path: Option<String>,
    },
    Import {
        project: Option<String>,
        in_path: String,
    },
}

pub fn parse_context_cli_args(args: &[String]) -> Result<Option<ContextCliAction>, CliError> {
    if args.is_empty() || args[0] != "context" {
        return Ok(None);
    }
    let usage = "Usage: cuprum context status|reconcile|query|traverse|tombstone|purge|export|import [flags]";
    let Some(sub) = args.get(1).map(|s| s.as_str()) else {
        return Err(CliError::Usage(usage.into()));
    };
    let rest = &args[2..];
    match sub {
        "status" => {
            let mut project = None;
            let mut idx = 0;
            while idx < rest.len() {
                match rest[idx].as_str() {
                    "--project" if idx + 1 < rest.len() => {
                        project = Some(rest[idx + 1].clone());
                        idx += 2;
                    }
                    _ => return Err(CliError::Usage(usage.into())),
                }
            }
            Ok(Some(ContextCliAction::Status { project }))
        }
        "reconcile" => {
            let mut project = None;
            let mut idx = 0;
            while idx < rest.len() {
                match rest[idx].as_str() {
                    "--project" if idx + 1 < rest.len() => {
                        project = Some(rest[idx + 1].clone());
                        idx += 2;
                    }
                    _ => return Err(CliError::Usage(usage.into())),
                }
            }
            Ok(Some(ContextCliAction::Reconcile { project }))
        }
        "query" => {
            let mut project = None;
            let mut entity_kind = None;
            let mut label_contains = None;
            let mut limit = 100usize;
            let mut idx = 0;
            while idx < rest.len() {
                match rest[idx].as_str() {
                    "--project" if idx + 1 < rest.len() => {
                        project = Some(rest[idx + 1].clone());
                        idx += 2;
                    }
                    "--kind" if idx + 1 < rest.len() => {
                        entity_kind = Some(rest[idx + 1].clone());
                        idx += 2;
                    }
                    "--label" if idx + 1 < rest.len() => {
                        label_contains = Some(rest[idx + 1].clone());
                        idx += 2;
                    }
                    "--limit" if idx + 1 < rest.len() => {
                        limit = rest[idx + 1]
                            .parse::<usize>()
                            .map_err(|_| CliError::Usage("invalid --limit".into()))?;
                        idx += 2;
                    }
                    _ => return Err(CliError::Usage(usage.into())),
                }
            }
            Ok(Some(ContextCliAction::Query {
                project,
                entity_kind,
                label_contains,
                limit,
            }))
        }
        "traverse" => {
            let mut project = None;
            let mut start_node_id = None;
            let mut max_depth = 3usize;
            let mut rel_type = None;
            let mut idx = 0;
            while idx < rest.len() {
                match rest[idx].as_str() {
                    "--project" if idx + 1 < rest.len() => {
                        project = Some(rest[idx + 1].clone());
                        idx += 2;
                    }
                    "--start" if idx + 1 < rest.len() => {
                        start_node_id = Some(rest[idx + 1].clone());
                        idx += 2;
                    }
                    "--depth" if idx + 1 < rest.len() => {
                        max_depth = rest[idx + 1]
                            .parse::<usize>()
                            .map_err(|_| CliError::Usage("invalid --depth".into()))?;
                        idx += 2;
                    }
                    "--rel" if idx + 1 < rest.len() => {
                        rel_type = Some(rest[idx + 1].clone());
                        idx += 2;
                    }
                    _ => return Err(CliError::Usage(usage.into())),
                }
            }
            let Some(start_node_id) = start_node_id else {
                return Err(CliError::Usage(usage.into()));
            };
            Ok(Some(ContextCliAction::Traverse {
                project,
                start_node_id,
                max_depth,
                rel_type,
            }))
        }
        "tombstone" => {
            let mut project = None;
            let mut node_id = None;
            let mut idx = 0;
            while idx < rest.len() {
                match rest[idx].as_str() {
                    "--project" if idx + 1 < rest.len() => {
                        project = Some(rest[idx + 1].clone());
                        idx += 2;
                    }
                    "--node" if idx + 1 < rest.len() => {
                        node_id = Some(rest[idx + 1].clone());
                        idx += 2;
                    }
                    _ => return Err(CliError::Usage(usage.into())),
                }
            }
            let (Some(project), Some(node_id)) = (project, node_id) else {
                return Err(CliError::Usage(usage.into()));
            };
            Ok(Some(ContextCliAction::Tombstone { project, node_id }))
        }
        "purge" => {
            let mut project = None;
            let mut idx = 0;
            while idx < rest.len() {
                match rest[idx].as_str() {
                    "--project" if idx + 1 < rest.len() => {
                        project = Some(rest[idx + 1].clone());
                        idx += 2;
                    }
                    _ => return Err(CliError::Usage(usage.into())),
                }
            }
            let Some(project) = project else {
                return Err(CliError::Usage(usage.into()));
            };
            Ok(Some(ContextCliAction::Purge { project }))
        }
        "export" => {
            let mut project = None;
            let mut out_path = None;
            let mut idx = 0;
            while idx < rest.len() {
                match rest[idx].as_str() {
                    "--project" if idx + 1 < rest.len() => {
                        project = Some(rest[idx + 1].clone());
                        idx += 2;
                    }
                    "--out" if idx + 1 < rest.len() => {
                        out_path = Some(rest[idx + 1].clone());
                        idx += 2;
                    }
                    _ => return Err(CliError::Usage(usage.into())),
                }
            }
            Ok(Some(ContextCliAction::Export { project, out_path }))
        }
        "import" => {
            let mut project = None;
            let mut in_path = None;
            let mut idx = 0;
            while idx < rest.len() {
                match rest[idx].as_str() {
                    "--project" if idx + 1 < rest.len() => {
                        project = Some(rest[idx + 1].clone());
                        idx += 2;
                    }
                    "--in" if idx + 1 < rest.len() => {
                        in_path = Some(rest[idx + 1].clone());
                        idx += 2;
                    }
                    _ => return Err(CliError::Usage(usage.into())),
                }
            }
            let Some(in_path) = in_path else {
                return Err(CliError::Usage(usage.into()));
            };
            Ok(Some(ContextCliAction::Import { project, in_path }))
        }
        _ => Err(CliError::Usage(usage.into())),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentCliAction {
    CredsAdd {
        provider: String,
        label: String,
        api_key: String,
    },
    CredsList {
        provider: Option<String>,
    },
    CredsValidate {
        credential_id: String,
    },
    CredsRotate {
        credential_id: String,
        api_key: String,
    },
    CredsRevoke {
        credential_id: String,
    },
    Select {
        project: Option<String>,
        provider: String,
        model_id: String,
        credential_id: Option<String>,
    },
    SessionStart {
        project: Option<String>,
        provider: String,
        model_id: String,
        credential_id: String,
    },
    Invoke {
        session_id: String,
        prompt: String,
    },
    Cancel {
        session_id: String,
    },
    Logs {
        project: Option<String>,
        limit: usize,
    },
}

pub fn parse_agent_cli_args(args: &[String]) -> Result<Option<AgentCliAction>, CliError> {
    if args.is_empty() || args[0] != "agent" {
        return Ok(None);
    }
    let usage = "Usage: cuprum agent creds <add|list|validate|rotate|revoke> | select | session | invoke | cancel | logs [flags]";
    let Some(sub) = args.get(1).map(|s| s.as_str()) else {
        return Err(CliError::Usage(usage.into()));
    };
    let rest = &args[2..];
    match sub {
        "creds" => {
            let Some(op) = rest.first().map(|s| s.as_str()) else {
                return Err(CliError::Usage(usage.into()));
            };
            let flags = &rest[1..];
            match op {
                "add" => {
                    let mut provider = None;
                    let mut label = "default".to_string();
                    let mut api_key = None;
                    let mut idx = 0;
                    while idx < flags.len() {
                        match flags[idx].as_str() {
                            "--provider" if idx + 1 < flags.len() => {
                                provider = Some(flags[idx + 1].clone());
                                idx += 2;
                            }
                            "--label" if idx + 1 < flags.len() => {
                                label = flags[idx + 1].clone();
                                idx += 2;
                            }
                            "--key" if idx + 1 < flags.len() => {
                                api_key = Some(flags[idx + 1].clone());
                                idx += 2;
                            }
                            _ => return Err(CliError::Usage(usage.into())),
                        }
                    }
                    let (Some(provider), Some(api_key)) = (provider, api_key) else {
                        return Err(CliError::Usage(usage.into()));
                    };
                    Ok(Some(AgentCliAction::CredsAdd {
                        provider,
                        label,
                        api_key,
                    }))
                }
                "list" => {
                    let mut provider = None;
                    let mut idx = 0;
                    while idx < flags.len() {
                        match flags[idx].as_str() {
                            "--provider" if idx + 1 < flags.len() => {
                                provider = Some(flags[idx + 1].clone());
                                idx += 2;
                            }
                            _ => return Err(CliError::Usage(usage.into())),
                        }
                    }
                    Ok(Some(AgentCliAction::CredsList { provider }))
                }
                "validate" | "revoke" => {
                    let mut cred_id = None;
                    let mut idx = 0;
                    while idx < flags.len() {
                        match flags[idx].as_str() {
                            "--id" if idx + 1 < flags.len() => {
                                cred_id = Some(flags[idx + 1].clone());
                                idx += 2;
                            }
                            _ => return Err(CliError::Usage(usage.into())),
                        }
                    }
                    let Some(credential_id) = cred_id else {
                        return Err(CliError::Usage(usage.into()));
                    };
                    if op == "validate" {
                        Ok(Some(AgentCliAction::CredsValidate { credential_id }))
                    } else {
                        Ok(Some(AgentCliAction::CredsRevoke { credential_id }))
                    }
                }
                "rotate" => {
                    let mut cred_id = None;
                    let mut api_key = None;
                    let mut idx = 0;
                    while idx < flags.len() {
                        match flags[idx].as_str() {
                            "--id" if idx + 1 < flags.len() => {
                                cred_id = Some(flags[idx + 1].clone());
                                idx += 2;
                            }
                            "--key" if idx + 1 < flags.len() => {
                                api_key = Some(flags[idx + 1].clone());
                                idx += 2;
                            }
                            _ => return Err(CliError::Usage(usage.into())),
                        }
                    }
                    let (Some(credential_id), Some(api_key)) = (cred_id, api_key) else {
                        return Err(CliError::Usage(usage.into()));
                    };
                    Ok(Some(AgentCliAction::CredsRotate {
                        credential_id,
                        api_key,
                    }))
                }
                _ => Err(CliError::Usage(usage.into())),
            }
        }
        "select" => {
            let mut project = None;
            let mut provider = None;
            let mut model_id = None;
            let mut credential_id = None;
            let mut idx = 0;
            while idx < rest.len() {
                match rest[idx].as_str() {
                    "--project" if idx + 1 < rest.len() => {
                        project = Some(rest[idx + 1].clone());
                        idx += 2;
                    }
                    "--provider" if idx + 1 < rest.len() => {
                        provider = Some(rest[idx + 1].clone());
                        idx += 2;
                    }
                    "--model" if idx + 1 < rest.len() => {
                        model_id = Some(rest[idx + 1].clone());
                        idx += 2;
                    }
                    "--cred" if idx + 1 < rest.len() => {
                        credential_id = Some(rest[idx + 1].clone());
                        idx += 2;
                    }
                    _ => return Err(CliError::Usage(usage.into())),
                }
            }
            let (Some(provider), Some(model_id)) = (provider, model_id) else {
                return Err(CliError::Usage(usage.into()));
            };
            Ok(Some(AgentCliAction::Select {
                project,
                provider,
                model_id,
                credential_id,
            }))
        }
        "session" => {
            let mut project = None;
            let mut provider = None;
            let mut model_id = None;
            let mut credential_id = None;
            let mut idx = 0;
            while idx < rest.len() {
                match rest[idx].as_str() {
                    "--project" if idx + 1 < rest.len() => {
                        project = Some(rest[idx + 1].clone());
                        idx += 2;
                    }
                    "--provider" if idx + 1 < rest.len() => {
                        provider = Some(rest[idx + 1].clone());
                        idx += 2;
                    }
                    "--model" if idx + 1 < rest.len() => {
                        model_id = Some(rest[idx + 1].clone());
                        idx += 2;
                    }
                    "--cred" if idx + 1 < rest.len() => {
                        credential_id = Some(rest[idx + 1].clone());
                        idx += 2;
                    }
                    _ => return Err(CliError::Usage(usage.into())),
                }
            }
            let (Some(provider), Some(model_id), Some(credential_id)) =
                (provider, model_id, credential_id)
            else {
                return Err(CliError::Usage(usage.into()));
            };
            Ok(Some(AgentCliAction::SessionStart {
                project,
                provider,
                model_id,
                credential_id,
            }))
        }
        "invoke" => {
            let mut session_id = None;
            let mut prompt = None;
            let mut idx = 0;
            while idx < rest.len() {
                match rest[idx].as_str() {
                    "--session" if idx + 1 < rest.len() => {
                        session_id = Some(rest[idx + 1].clone());
                        idx += 2;
                    }
                    "--prompt" if idx + 1 < rest.len() => {
                        prompt = Some(rest[idx + 1].clone());
                        idx += 2;
                    }
                    _ => return Err(CliError::Usage(usage.into())),
                }
            }
            let (Some(session_id), Some(prompt)) = (session_id, prompt) else {
                return Err(CliError::Usage(usage.into()));
            };
            Ok(Some(AgentCliAction::Invoke { session_id, prompt }))
        }
        "cancel" => {
            let mut session_id = None;
            let mut idx = 0;
            while idx < rest.len() {
                match rest[idx].as_str() {
                    "--session" if idx + 1 < rest.len() => {
                        session_id = Some(rest[idx + 1].clone());
                        idx += 2;
                    }
                    _ => return Err(CliError::Usage(usage.into())),
                }
            }
            let Some(session_id) = session_id else {
                return Err(CliError::Usage(usage.into()));
            };
            Ok(Some(AgentCliAction::Cancel { session_id }))
        }
        "logs" => {
            let mut project = None;
            let mut limit = 25usize;
            let mut idx = 0;
            while idx < rest.len() {
                match rest[idx].as_str() {
                    "--project" if idx + 1 < rest.len() => {
                        project = Some(rest[idx + 1].clone());
                        idx += 2;
                    }
                    "--limit" if idx + 1 < rest.len() => {
                        limit = rest[idx + 1]
                            .parse::<usize>()
                            .map_err(|_| CliError::Usage("invalid --limit".into()))?;
                        idx += 2;
                    }
                    _ => return Err(CliError::Usage(usage.into())),
                }
            }
            Ok(Some(AgentCliAction::Logs { project, limit }))
        }
        _ => Err(CliError::Usage(usage.into())),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceCliAction {
    List { project: Option<String> },
    Config { human: bool },
}

pub fn parse_device_cli_args(args: &[String]) -> Result<Option<DeviceCliAction>, CliError> {
    if args.is_empty() {
        return Ok(None);
    }
    match args[0].as_str() {
        "--device" => {
            let usage = "Usage: cuprum --device ls [--project <name>]";
            let Some("ls") = args.get(1).map(|s| s.as_str()) else {
                return Err(CliError::Usage(usage.into()));
            };
            let rest = &args[2..];
            let mut project = None;
            let mut idx = 0;
            while idx < rest.len() {
                match rest[idx].as_str() {
                    "--project" if idx + 1 < rest.len() => {
                        project = Some(rest[idx + 1].clone());
                        idx += 2;
                    }
                    _ => return Err(CliError::Usage(usage.into())),
                }
            }
            Ok(Some(DeviceCliAction::List { project }))
        }
        "--config" => {
            let usage = "Usage: cuprum --config [--human | --json]";
            let rest = &args[1..];
            let mut human = false;
            for flag in rest {
                match flag.as_str() {
                    "--human" => human = true,
                    "--json" => human = false,
                    _ => return Err(CliError::Usage(usage.into())),
                }
            }
            Ok(Some(DeviceCliAction::Config { human }))
        }
        _ => Ok(None),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectedCliAction {
    List {
        provider: Option<String>,
    },
    EditInteractive,
    EditAdd {
        provider: String,
        account_label: String,
        scopes: Vec<String>,
        credential: String,
        make_default: bool,
    },
    EditSelectDefault {
        account_id: String,
    },
    EditDisconnect {
        account_id: String,
    },
    EditReauth {
        account_id: String,
        credential: String,
    },
    GitHubPublish {
        project: String,
        owner: String,
        repo: String,
        visibility: String,
        branch: String,
        account_id: Option<String>,
        approval_id: Option<String>,
        confirmed: bool,
    },
}

pub fn parse_connected_cli_args(args: &[String]) -> Result<Option<ConnectedCliAction>, CliError> {
    if args.is_empty() || args[0] != "--connected" {
        return Ok(None);
    }
    let usage = "Usage: cuprum --connected --acc ls [--provider <p>] | --acc edit [--action add|default|reauth|disconnect ...] | github-publish --project <p> --owner <o> --repo <r> [--visibility private|public] [--branch <b>] [--confirm]";
    let Some(sub) = args.get(1).map(|s| s.as_str()) else {
        return Err(CliError::Usage(usage.into()));
    };
    let rest = &args[2..];
    if sub == "--acc" {
        let Some(op) = rest.first().map(|s| s.as_str()) else {
            return Err(CliError::Usage(usage.into()));
        };
        let flags = &rest[1..];
        match op {
            "ls" => {
                let mut provider = None;
                let mut idx = 0;
                while idx < flags.len() {
                    match flags[idx].as_str() {
                        "--provider" if idx + 1 < flags.len() => {
                            provider = Some(flags[idx + 1].clone());
                            idx += 2;
                        }
                        _ => return Err(CliError::Usage(usage.into())),
                    }
                }
                Ok(Some(ConnectedCliAction::List { provider }))
            }
            "edit" => {
                if flags.is_empty() {
                    return Ok(Some(ConnectedCliAction::EditInteractive));
                }
                let mut action = None;
                let mut provider = None;
                let mut label = None;
                let mut scopes = Vec::new();
                let mut credential = None;
                let mut account_id = None;
                let mut make_default = false;
                let mut idx = 0;
                while idx < flags.len() {
                    match flags[idx].as_str() {
                        "--action" if idx + 1 < flags.len() => {
                            action = Some(flags[idx + 1].clone());
                            idx += 2;
                        }
                        "--provider" if idx + 1 < flags.len() => {
                            provider = Some(flags[idx + 1].clone());
                            idx += 2;
                        }
                        "--label" if idx + 1 < flags.len() => {
                            label = Some(flags[idx + 1].clone());
                            idx += 2;
                        }
                        "--scopes" if idx + 1 < flags.len() => {
                            scopes = flags[idx + 1]
                                .split(',')
                                .map(|s| s.trim().to_string())
                                .filter(|s| !s.is_empty())
                                .collect();
                            idx += 2;
                        }
                        "--credential" if idx + 1 < flags.len() => {
                            credential = Some(flags[idx + 1].clone());
                            idx += 2;
                        }
                        "--id" if idx + 1 < flags.len() => {
                            account_id = Some(flags[idx + 1].clone());
                            idx += 2;
                        }
                        "--default" => {
                            make_default = true;
                            idx += 1;
                        }
                        _ => return Err(CliError::Usage(usage.into())),
                    }
                }
                match action.as_deref() {
                    Some("add") => {
                        let (Some(p), Some(l), Some(c)) = (provider, label, credential) else {
                            return Err(CliError::Usage(usage.into()));
                        };
                        Ok(Some(ConnectedCliAction::EditAdd {
                            provider: p,
                            account_label: l,
                            scopes,
                            credential: c,
                            make_default,
                        }))
                    }
                    Some("default") => {
                        let Some(id) = account_id else {
                            return Err(CliError::Usage(usage.into()));
                        };
                        Ok(Some(ConnectedCliAction::EditSelectDefault {
                            account_id: id,
                        }))
                    }
                    Some("disconnect") => {
                        let Some(id) = account_id else {
                            return Err(CliError::Usage(usage.into()));
                        };
                        Ok(Some(ConnectedCliAction::EditDisconnect { account_id: id }))
                    }
                    Some("reauth") | Some("replace") => {
                        let (Some(id), Some(c)) = (account_id, credential) else {
                            return Err(CliError::Usage(usage.into()));
                        };
                        Ok(Some(ConnectedCliAction::EditReauth {
                            account_id: id,
                            credential: c,
                        }))
                    }
                    _ => Err(CliError::Usage(usage.into())),
                }
            }
            _ => Err(CliError::Usage(usage.into())),
        }
    } else if sub == "github-publish" {
        let mut project = None;
        let mut owner = None;
        let mut repo = None;
        let mut visibility = "private".to_string();
        let mut branch = "main".to_string();
        let mut account_id = None;
        let mut approval_id = None;
        let mut confirmed = false;
        let mut idx = 0;
        while idx < rest.len() {
            match rest[idx].as_str() {
                "--project" if idx + 1 < rest.len() => {
                    project = Some(rest[idx + 1].clone());
                    idx += 2;
                }
                "--owner" if idx + 1 < rest.len() => {
                    owner = Some(rest[idx + 1].clone());
                    idx += 2;
                }
                "--repo" if idx + 1 < rest.len() => {
                    repo = Some(rest[idx + 1].clone());
                    idx += 2;
                }
                "--visibility" if idx + 1 < rest.len() => {
                    visibility = rest[idx + 1].clone();
                    idx += 2;
                }
                "--branch" if idx + 1 < rest.len() => {
                    branch = rest[idx + 1].clone();
                    idx += 2;
                }
                "--account" if idx + 1 < rest.len() => {
                    account_id = Some(rest[idx + 1].clone());
                    idx += 2;
                }
                "--approval" if idx + 1 < rest.len() => {
                    approval_id = Some(rest[idx + 1].clone());
                    idx += 2;
                }
                "--confirm" => {
                    confirmed = true;
                    idx += 1;
                }
                _ => return Err(CliError::Usage(usage.into())),
            }
        }
        let (Some(project), Some(owner), Some(repo)) = (project, owner, repo) else {
            return Err(CliError::Usage(usage.into()));
        };
        Ok(Some(ConnectedCliAction::GitHubPublish {
            project,
            owner,
            repo,
            visibility,
            branch,
            account_id,
            approval_id,
            confirmed,
        }))
    } else {
        Err(CliError::Usage(usage.into()))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SshCliAction {
    Open {
        profile_name: String,
        project: Option<String>,
        username: Option<String>,
        host_key_sha256: String,
        remote_workdir: String,
    },
    SessionStatus {
        session_id: String,
    },
    SessionAttach {
        session_id: String,
    },
    SessionDetach {
        session_id: String,
    },
    SessionTerminate {
        session_id: String,
    },
    Cleanup,
    Audit {
        cuprum_user_id: Option<String>,
    },
}

pub fn parse_ssh_cli_args(args: &[String]) -> Result<Option<SshCliAction>, CliError> {
    if args.is_empty() {
        return Ok(None);
    }
    let usage = "Usage: cuprum [--project o <project>] --ssh <host-or-profile> [--user <username>] [--host-key <SHA256:...>] [--workdir </path>] | cuprum --ssh status|attach|detach|terminate --session <id> | cuprum --ssh cleanup|audit";

    // Combined M0 + M6 form: `cuprum --project o <project> --ssh <host-or-profile> ...`
    if args.len() >= 4 && args[0] == "--project" && args[1] == "o" && args[3] == "--ssh" {
        let project = args[2].clone();
        if project.starts_with("--") {
            return Err(CliError::Usage(usage.into()));
        }
        let Some(profile_name) = args.get(4).filter(|s| !s.starts_with("--")).cloned() else {
            return Err(CliError::Usage(usage.into()));
        };
        let rest = &args[5..];
        let mut username = None;
        let mut host_key_sha256 = String::new();
        let mut remote_workdir = "/tmp".to_string();
        let mut idx = 0;
        while idx < rest.len() {
            match rest[idx].as_str() {
                "--user" if idx + 1 < rest.len() => {
                    username = Some(rest[idx + 1].clone());
                    idx += 2;
                }
                "--host-key" if idx + 1 < rest.len() => {
                    host_key_sha256 = rest[idx + 1].clone();
                    idx += 2;
                }
                "--workdir" if idx + 1 < rest.len() => {
                    remote_workdir = rest[idx + 1].clone();
                    idx += 2;
                }
                _ => return Err(CliError::Usage(usage.into())),
            }
        }
        return Ok(Some(SshCliAction::Open {
            profile_name,
            project: Some(project),
            username,
            host_key_sha256,
            remote_workdir,
        }));
    }

    if args[0] != "--ssh" {
        return Ok(None);
    }
    let Some(first) = args.get(1).map(|s| s.as_str()) else {
        return Err(CliError::Usage(usage.into()));
    };
    let rest = &args[2..];
    match first {
        "status" | "attach" | "detach" | "terminate" => {
            let mut session_id = None;
            let mut idx = 0;
            while idx < rest.len() {
                match rest[idx].as_str() {
                    "--session" if idx + 1 < rest.len() => {
                        session_id = Some(rest[idx + 1].clone());
                        idx += 2;
                    }
                    _ => return Err(CliError::Usage(usage.into())),
                }
            }
            let Some(sid) = session_id else {
                return Err(CliError::Usage(usage.into()));
            };
            Ok(Some(match first {
                "status" => SshCliAction::SessionStatus { session_id: sid },
                "attach" => SshCliAction::SessionAttach { session_id: sid },
                "detach" => SshCliAction::SessionDetach { session_id: sid },
                _ => SshCliAction::SessionTerminate { session_id: sid },
            }))
        }
        "cleanup" => {
            if !rest.is_empty() {
                return Err(CliError::Usage(usage.into()));
            }
            Ok(Some(SshCliAction::Cleanup))
        }
        "audit" => {
            let mut cuprum_user_id = None;
            let mut idx = 0;
            while idx < rest.len() {
                match rest[idx].as_str() {
                    "--user-id" if idx + 1 < rest.len() => {
                        cuprum_user_id = Some(rest[idx + 1].clone());
                        idx += 2;
                    }
                    _ => return Err(CliError::Usage(usage.into())),
                }
            }
            Ok(Some(SshCliAction::Audit { cuprum_user_id }))
        }
        profile if !profile.starts_with("--") => {
            let mut project = None;
            let mut username = None;
            let mut host_key_sha256 = String::new();
            let mut remote_workdir = "/tmp".to_string();
            let mut idx = 0;
            while idx < rest.len() {
                match rest[idx].as_str() {
                    "--project" if idx + 1 < rest.len() => {
                        project = Some(rest[idx + 1].clone());
                        idx += 2;
                    }
                    "--user" if idx + 1 < rest.len() => {
                        username = Some(rest[idx + 1].clone());
                        idx += 2;
                    }
                    "--host-key" if idx + 1 < rest.len() => {
                        host_key_sha256 = rest[idx + 1].clone();
                        idx += 2;
                    }
                    "--workdir" if idx + 1 < rest.len() => {
                        remote_workdir = rest[idx + 1].clone();
                        idx += 2;
                    }
                    _ => return Err(CliError::Usage(usage.into())),
                }
            }
            Ok(Some(SshCliAction::Open {
                profile_name: profile.to_string(),
                project,
                username,
                host_key_sha256,
                remote_workdir,
            }))
        }
        _ => Err(CliError::Usage(usage.into())),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnvCliAction {
    Plan {
        tool_id: String,
        cpu_cores: u64,
        memory_bytes: u64,
        runtime_kind: String,
    },
    Open {
        project: String,
        tool_id: String,
        cpu_cores: u64,
        memory_bytes: u64,
        runtime_kind: String,
    },
    Status {
        env_id: String,
    },
    Resize {
        env_id: String,
        cpu_cores: u64,
        memory_bytes: u64,
    },
    Cleanup {
        env_id: String,
    },
    ReconcileOrphans,
    Audit {
        project_id: Option<String>,
    },
}

pub fn parse_env_cli_args(args: &[String]) -> Result<Option<EnvCliAction>, CliError> {
    if args.is_empty() {
        return Ok(None);
    }
    let usage = "Usage: cuprum env [plan|open|status|resize|cleanup|reconcile|audit ...] | cuprum --project o <project> --env-open <tool> [--cpu N] [--mem-mb M] [--runtime rootless_podman|openpbs_allocation|local_process]";

    if args.len() >= 5 && args[0] == "--project" && args[1] == "o" && args[3] == "--env-open" {
        let project = args[2].clone();
        let tool_id = args[4].clone();
        if project.starts_with("--") || tool_id.starts_with("--") {
            return Err(CliError::Usage(usage.into()));
        }
        let mut cpu_cores = 2u64;
        let mut memory_bytes = 2 * 1024 * 1024 * 1024u64;
        let mut runtime_kind = "rootless_podman".to_string();
        let mut idx = 5;
        while idx < args.len() {
            match args[idx].as_str() {
                "--cpu" if idx + 1 < args.len() => {
                    cpu_cores = args[idx + 1]
                        .parse()
                        .map_err(|_| CliError::Usage(usage.into()))?;
                    idx += 2;
                }
                "--mem-mb" if idx + 1 < args.len() => {
                    let mb: u64 = args[idx + 1]
                        .parse()
                        .map_err(|_| CliError::Usage(usage.into()))?;
                    memory_bytes = mb.saturating_mul(1024 * 1024);
                    idx += 2;
                }
                "--runtime" if idx + 1 < args.len() => {
                    runtime_kind = args[idx + 1].clone();
                    idx += 2;
                }
                _ => return Err(CliError::Usage(usage.into())),
            }
        }
        return Ok(Some(EnvCliAction::Open {
            project,
            tool_id,
            cpu_cores,
            memory_bytes,
            runtime_kind,
        }));
    }

    if args[0] != "env" || args.len() == 1 {
        return Ok(None);
    }
    let sub = args[1].as_str();
    let rest = &args[2..];
    match sub {
        "plan" => {
            let mut tool_id = None;
            let mut cpu_cores = 2u64;
            let mut memory_bytes = 2 * 1024 * 1024 * 1024u64;
            let mut runtime_kind = "rootless_podman".to_string();
            let mut idx = 0;
            while idx < rest.len() {
                match rest[idx].as_str() {
                    "--tool" if idx + 1 < rest.len() => {
                        tool_id = Some(rest[idx + 1].clone());
                        idx += 2;
                    }
                    "--cpu" if idx + 1 < rest.len() => {
                        cpu_cores = rest[idx + 1]
                            .parse()
                            .map_err(|_| CliError::Usage(usage.into()))?;
                        idx += 2;
                    }
                    "--mem-mb" if idx + 1 < rest.len() => {
                        let mb: u64 = rest[idx + 1]
                            .parse()
                            .map_err(|_| CliError::Usage(usage.into()))?;
                        memory_bytes = mb.saturating_mul(1024 * 1024);
                        idx += 2;
                    }
                    "--runtime" if idx + 1 < rest.len() => {
                        runtime_kind = rest[idx + 1].clone();
                        idx += 2;
                    }
                    _ => return Err(CliError::Usage(usage.into())),
                }
            }
            let Some(tool_id) = tool_id else {
                return Err(CliError::Usage(usage.into()));
            };
            Ok(Some(EnvCliAction::Plan {
                tool_id,
                cpu_cores,
                memory_bytes,
                runtime_kind,
            }))
        }
        "open" => {
            let mut project = None;
            let mut tool_id = None;
            let mut cpu_cores = 2u64;
            let mut memory_bytes = 2 * 1024 * 1024 * 1024u64;
            let mut runtime_kind = "rootless_podman".to_string();
            let mut idx = 0;
            while idx < rest.len() {
                match rest[idx].as_str() {
                    "--project" if idx + 1 < rest.len() => {
                        project = Some(rest[idx + 1].clone());
                        idx += 2;
                    }
                    "--tool" if idx + 1 < rest.len() => {
                        tool_id = Some(rest[idx + 1].clone());
                        idx += 2;
                    }
                    "--cpu" if idx + 1 < rest.len() => {
                        cpu_cores = rest[idx + 1]
                            .parse()
                            .map_err(|_| CliError::Usage(usage.into()))?;
                        idx += 2;
                    }
                    "--mem-mb" if idx + 1 < rest.len() => {
                        let mb: u64 = rest[idx + 1]
                            .parse()
                            .map_err(|_| CliError::Usage(usage.into()))?;
                        memory_bytes = mb.saturating_mul(1024 * 1024);
                        idx += 2;
                    }
                    "--runtime" if idx + 1 < rest.len() => {
                        runtime_kind = rest[idx + 1].clone();
                        idx += 2;
                    }
                    _ => return Err(CliError::Usage(usage.into())),
                }
            }
            let (Some(project), Some(tool_id)) = (project, tool_id) else {
                return Err(CliError::Usage(usage.into()));
            };
            Ok(Some(EnvCliAction::Open {
                project,
                tool_id,
                cpu_cores,
                memory_bytes,
                runtime_kind,
            }))
        }
        "status" | "cleanup" => {
            if rest.len() == 2 && rest[0] == "--env-id" {
                let env_id = rest[1].clone();
                if sub == "status" {
                    Ok(Some(EnvCliAction::Status { env_id }))
                } else {
                    Ok(Some(EnvCliAction::Cleanup { env_id }))
                }
            } else {
                Err(CliError::Usage(usage.into()))
            }
        }
        "resize" => {
            let mut env_id = None;
            let mut cpu_cores = 2u64;
            let mut memory_bytes = 2 * 1024 * 1024 * 1024u64;
            let mut idx = 0;
            while idx < rest.len() {
                match rest[idx].as_str() {
                    "--env-id" if idx + 1 < rest.len() => {
                        env_id = Some(rest[idx + 1].clone());
                        idx += 2;
                    }
                    "--cpu" if idx + 1 < rest.len() => {
                        cpu_cores = rest[idx + 1]
                            .parse()
                            .map_err(|_| CliError::Usage(usage.into()))?;
                        idx += 2;
                    }
                    "--mem-mb" if idx + 1 < rest.len() => {
                        let mb: u64 = rest[idx + 1]
                            .parse()
                            .map_err(|_| CliError::Usage(usage.into()))?;
                        memory_bytes = mb.saturating_mul(1024 * 1024);
                        idx += 2;
                    }
                    _ => return Err(CliError::Usage(usage.into())),
                }
            }
            let Some(env_id) = env_id else {
                return Err(CliError::Usage(usage.into()));
            };
            Ok(Some(EnvCliAction::Resize {
                env_id,
                cpu_cores,
                memory_bytes,
            }))
        }
        "reconcile" => Ok(Some(EnvCliAction::ReconcileOrphans)),
        "audit" => {
            let project_id = if rest.len() == 2 && rest[0] == "--project" {
                Some(rest[1].clone())
            } else {
                None
            };
            Ok(Some(EnvCliAction::Audit { project_id }))
        }
        _ => Err(CliError::Usage(usage.into())),
    }
}

pub fn usage_text() -> &'static str {
    "Cuprum Authoritative Rust CLI
Usage:
  cuprum [--socket <path>] --activate [--no-graphics] [--json]
  cuprum [--socket <path>] <command> [args...]

Commands:
  cuprum                          Show workstation status & pending notifications
  --activate [--no-graphics] [--json]
                                  Initialize & start the Cuprum platform + daemon
  --version | -V | version        Show Cuprum application version & update policy
  status                          Show workspace, daemon, container & update status
  architecture                    Run multi-layer hardware/execution/container architecture report
  platform                        Inspect Linux distribution, libc, init, PM, kernel & support tier
  health                          Check Rust daemon health & schema version
  doctor                          Run local Rust workspace, Podman & Linux/WSL2 diagnostics
  preflight [<pod|tool>]          Check common, pod, conflict & runtime readiness
  uninstall                       Show/guide data-preserving uninstallation command
  env                             Discover local OS, Linux distro, RAM, disk, Podman, CUDA
  storage [cleanup ...]           Inspect 50 GB cache budget or preview/clean cache buckets
  diagnostics [--out <file>]      Export secret-redacted workstation diagnostic bundle
  category <category_id>          List tools in a registry category
  library list|search|categories|inspect
                                  Browse the 11-category inbuilt tool library
  tool <tool_id> | list|status|connect <tool> [--purpose <text>]|manifest [--category <id>]|install|uninstall|rollback|update <tool>
                                  Inspect, install, or emit CIRCUIT connection descriptors for all 137 tools
  admin <list|submit|approve|reject> [--url <http://127.0.0.1:8444>] [--token-file <path>]
                                  Query or decide service requests on the loopback Admin Panel API
  cache <namespaces|key <ns> <scope> [key]|health [--host <h>] [--port <p>]>
                                  Inspect disjoint `cuprum:*` Redis namespaces, build keys, or probe Redis
  circuit <status|bridge>         Show CIRCUIT & Google ADK MCP/Redis/NATS/Admin integration contract
  monitor [--interval-ms 1000] [--iterations <n>] [--once] [--json]
                                  Live 1-second device telemetry (CPU, RAM, GPU, network RX/TX, SSH & host details)
  update check|list|inspect|all|history|schedule|<tool>
                                  Metadata-only discovery & authorized tool updates
  schema status | sync [--check]  Inspect JSON pod schema drift or sync tool requirements & pods
  notifications [--banner]        Inspect startup update availability banner
  query <search>                  Search registry tools
  resolve <tool_id>...            Resolve topological dependency order
  resolve-pod <pod> [--tools a,b] [--offline]
                                  Resolve pod APT/Python packages & lockfile conflicts
  analyze <tool_id>               Analyze workload footprint & routing options
  route <tool_id>                 Evaluate routing and require explicit confirmation
  cancel <job_id>                 Cancel job & terminate child PID if running
  config get | set [flags]        Read or configure workspace/projects/results/WSL paths
  tools inspect|install|update    Demand-driven tool & container digest management
  containers list | build <cat>   List local Podman digests or Buildah-build category
  projects create|list|get|add-tool Manage local engineering projects in SQLite
  --project n|o|ls|d <name> [--confirm]
                                  Create, open active context, list, or staged-delete project
  --mutation status|activate|deactivate|restrict|capabilities
                                  Inspect or toggle project-scoped Mutation Mode policy state
  context status|reconcile|query|traverse|tombstone|purge|export|import
                                  Query, reconcile & export project-scoped context graph
  agent creds|select|session|invoke|cancel|logs
                                  Provider-neutral agent gateway credentials & sessions
  --device ls [--project <name>]  List local & ACL-scoped connected devices
  --config [--human | --json]     Inspect local hardware/OS/runtime telemetry & discovery status
  --connected --acc ls|edit       List or manage connected external accounts (GitHub/Drive/Collab)
  --ssh <profile> [--user <u>]    Open pinned-host SSH identity session (or --project o <p> --ssh <profile>)
  env [plan|open|status|resize|cleanup|reconcile|audit ...]
                                  Resource-aware project environment admission, OpenPBS & cleanup
  cuda status | plan --tool <t> [--authorize] [--require-cuda] [--vram-mb N]
                                  Inspect NVIDIA CUDA readiness & authorized GPU execution plan
  rocm status | plan --tool <t> [--authorize] [--require-rocm] [--vram-mb N]
                                  Inspect AMD ROCm readiness & authorized scoped GPU execution plan
  session status|start|events     View or create persistent workstation sessions
  backup create | list            Create or list verified SHA-256 .tar.gz backups
  restore <archive> [--sha256 ..] [--target-workspace ..]
  release verify --manifest <file> [--signature <sig>] --artifact <tar> --arch <amd64|arm64> [--cert <pem>] [--version <ver>] [--cosign-bundle <bundle>] [--require-provenance] [--allow-unsigned-dev]
                                  Verify release signatures, checksums, identity, arch, and provenance
  shutdown [--no-backup]          Clean shutdown flushing SQLite session + backup
  provision [install-prereqs --approve]
                                  Inspect provisioning status or install missing host prereqs
  auth <login|status|accounts|switch|logout|revoke|configure>
                                  User-owned OAuth2/OIDC multi-account management
  drive <status|account|history|auth|picker|connect|initialize|sync|list|conflicts|resolve-conflict|disconnect|revoke>
                                  External Google Drive adapter commands via Rust core
  colab <detect|capabilities|auth|sessions|new|exec|notebook|upload|download|ls|logs|stop>
                                  External Google Colab CLI adapter commands via Rust core
  hpc <inventory|preflight|scheduler --backend <openpbs|slurm>|exec-in-pbs|accounting|provenance|mcp|bootstrap> ...
                                  Read-only Linux host inventory/preflight, OpenPBS/Slurm, accounting, provenance, stdio MCP & H8 cluster bootstrap"
}

pub async fn run_cli(
    raw_args: &[String],
    explicit_endpoint: Option<ClientEndpoint>,
) -> Result<Value, CliError> {
    let mut i = 0usize;
    let mut sock_opt = None;
    while i < raw_args.len() {
        match raw_args[i].as_str() {
            "--socket" if i + 1 < raw_args.len() => {
                sock_opt = Some(raw_args[i + 1].clone());
                i += 2;
            }
            "--help" | "-h" => {
                return Ok(json!({ "help": usage_text() }));
            }
            _ => break,
        }
    }
    if let Some(opts) =
        activation::parse_activate_options(raw_args).map_err(|e| CliError::Usage(e.to_string()))?
    {
        let rep = activation::activate_cuprum(&opts)
            .await
            .map_err(|e| CliError::Rpc {
                code: "ACTIVATION_FAILED".to_string(),
                message: e.to_string(),
            })?;
        return Ok(serde_json::to_value(rep)?);
    }

    let endpoint = explicit_endpoint.unwrap_or_else(|| ClientEndpoint::discover(sock_opt));
    let rest = &raw_args[i..];
    if let Some(ssh_req) = parse_ssh_cli_args(rest)? {
        return match ssh_req {
            SshCliAction::Open {
                profile_name,
                project,
                username,
                host_key_sha256,
                remote_workdir,
            } => {
                endpoint
                    .call(
                        "ssh_session_open",
                        json!({
                            "profile_name": profile_name,
                            "project": project,
                            "username": username,
                            "presented_host_key_sha256": host_key_sha256,
                            "remote_workdir": remote_workdir,
                        }),
                    )
                    .await
            }
            SshCliAction::SessionStatus { session_id } => {
                endpoint
                    .call("ssh_session_status", json!({ "session_id": session_id }))
                    .await
            }
            SshCliAction::SessionAttach { session_id } => {
                endpoint
                    .call("ssh_session_attach", json!({ "session_id": session_id }))
                    .await
            }
            SshCliAction::SessionDetach { session_id } => {
                endpoint
                    .call("ssh_session_detach", json!({ "session_id": session_id }))
                    .await
            }
            SshCliAction::SessionTerminate { session_id } => {
                endpoint
                    .call("ssh_session_terminate", json!({ "session_id": session_id }))
                    .await
            }
            SshCliAction::Cleanup => endpoint.call("ssh_session_cleanup", json!({})).await,
            SshCliAction::Audit { cuprum_user_id } => {
                endpoint
                    .call(
                        "ssh_audit_list",
                        json!({ "cuprum_user_id": cuprum_user_id }),
                    )
                    .await
            }
        };
    }
    if rest.first().map(|s| s.as_str()) == Some("cuda") {
        let sub = rest.get(1).map(|s| s.as_str()).unwrap_or("status");
        return match sub {
            "status" => endpoint.call("cuda_compute_status", json!({})).await,
            "plan" => {
                let tail = &rest[2..];
                let Some(tool_id) = flag_value(tail, "--tool") else {
                    return Err(CliError::Usage(
                        "Usage: cuprum cuda plan --tool <tool_id> [--authorize] [--require-cuda] [--vram-mb N]".into(),
                    ));
                };
                let authorize = has_flag(tail, "--authorize");
                let cuda_required = has_flag(tail, "--require-cuda");
                let vram_mb = flag_value(tail, "--vram-mb").and_then(|s| s.parse::<u64>().ok());
                endpoint
                    .call(
                        "cuda_compute_plan",
                        json!({
                            "tool_id": tool_id,
                            "explicit_user_authorization": authorize,
                            "cuda_required": cuda_required,
                            "required_vram_mb": vram_mb,
                        }),
                    )
                    .await
            }
            _ => Err(CliError::Usage(
                "Usage: cuprum cuda status | plan --tool <tool_id> [--authorize] [--require-cuda] [--vram-mb N]".into(),
            )),
        };
    }
    if rest.first().map(|s| s.as_str()) == Some("rocm") {
        let sub = rest.get(1).map(|s| s.as_str()).unwrap_or("status");
        return match sub {
            "status" => endpoint.call("rocm_compute_status", json!({})).await,
            "plan" => {
                let tail = &rest[2..];
                let Some(tool_id) = flag_value(tail, "--tool") else {
                    return Err(CliError::Usage(
                        "Usage: cuprum rocm plan --tool <tool_id> [--authorize] [--require-rocm] [--vram-mb N]".into(),
                    ));
                };
                let authorize = has_flag(tail, "--authorize");
                let rocm_required = has_flag(tail, "--require-rocm");
                let vram_mb = flag_value(tail, "--vram-mb").and_then(|s| s.parse::<u64>().ok());
                endpoint
                    .call(
                        "rocm_compute_plan",
                        json!({
                            "tool_id": tool_id,
                            "explicit_user_authorization": authorize,
                            "rocm_required": rocm_required,
                            "required_vram_mb": vram_mb,
                        }),
                    )
                    .await
            }
            _ => Err(CliError::Usage(
                "Usage: cuprum rocm status | plan --tool <tool_id> [--authorize] [--require-rocm] [--vram-mb N]".into(),
            )),
        };
    }
    if let Some(env_req) = parse_env_cli_args(rest)? {
        return match env_req {
            EnvCliAction::Plan {
                tool_id,
                cpu_cores,
                memory_bytes,
                runtime_kind,
            } => {
                endpoint
                    .call(
                        "env_resource_plan",
                        json!({
                            "requirements": {
                                "tool_id": tool_id,
                                "cpu_cores": cpu_cores,
                                "memory_bytes": memory_bytes,
                                "runtime_kind": runtime_kind,
                            }
                        }),
                    )
                    .await
            }
            EnvCliAction::Open {
                project,
                tool_id,
                cpu_cores,
                memory_bytes,
                runtime_kind,
            } => {
                endpoint
                    .call(
                        "env_open",
                        json!({
                            "project": project,
                            "requirements": {
                                "tool_id": tool_id,
                                "cpu_cores": cpu_cores,
                                "memory_bytes": memory_bytes,
                                "runtime_kind": runtime_kind,
                            }
                        }),
                    )
                    .await
            }
            EnvCliAction::Status { env_id } => {
                endpoint
                    .call("env_status", json!({ "env_id": env_id }))
                    .await
            }
            EnvCliAction::Resize {
                env_id,
                cpu_cores,
                memory_bytes,
            } => {
                endpoint
                    .call(
                        "env_resize_request",
                        json!({
                            "env_id": env_id,
                            "cpu_cores": cpu_cores,
                            "memory_bytes": memory_bytes,
                        }),
                    )
                    .await
            }
            EnvCliAction::Cleanup { env_id } => {
                endpoint
                    .call("env_cleanup", json!({ "env_id": env_id }))
                    .await
            }
            EnvCliAction::ReconcileOrphans => {
                endpoint.call("env_reconcile_orphans", json!({})).await
            }
            EnvCliAction::Audit { project_id } => {
                endpoint
                    .call("env_audit_list", json!({ "project_id": project_id }))
                    .await
            }
        };
    }
    if let Some(proj_req) = parse_project_cli_args(rest)? {
        return match proj_req {
            ProjectCliAction::Create {
                name,
                description,
                primary_tool_id,
                idempotency_key,
            } => {
                endpoint
                    .call(
                        "project_create",
                        json!({
                            "name": name,
                            "description": description,
                            "primary_tool_id": primary_tool_id,
                            "idempotency_key": idempotency_key,
                        }),
                    )
                    .await
            }
            ProjectCliAction::Open { name } => {
                endpoint
                    .call("project_open", json!({ "project": name }))
                    .await
            }
            ProjectCliAction::List => endpoint.call("project_list", json!({})).await,
            ProjectCliAction::Delete { name, confirmed } => {
                endpoint
                    .call(
                        "project_delete",
                        json!({ "project": name, "confirmed": confirmed }),
                    )
                    .await
            }
            ProjectCliAction::Active => endpoint.call("project_active", json!({})).await,
        };
    }
    if let Some(mut_req) = parse_mutation_cli_args(rest)? {
        return match mut_req {
            MutationCliAction::Status { project } => {
                endpoint
                    .call("mutation_mode_status", json!({ "project": project }))
                    .await
            }
            MutationCliAction::Activate {
                project,
                reason,
                approve,
            } => {
                endpoint
                    .call(
                        "mutation_mode_activate",
                        json!({
                            "project": project,
                            "reason": reason,
                            "approve": approve,
                        }),
                    )
                    .await
            }
            MutationCliAction::Deactivate { project, reason } => {
                endpoint
                    .call(
                        "mutation_mode_deactivate",
                        json!({ "project": project, "reason": reason }),
                    )
                    .await
            }
            MutationCliAction::Restrict { project, reason } => {
                endpoint
                    .call(
                        "mutation_mode_restrict",
                        json!({ "project": project, "reason": reason }),
                    )
                    .await
            }
            MutationCliAction::Capabilities => {
                endpoint
                    .call("mutation_declared_capabilities", json!({}))
                    .await
            }
        };
    }
    if let Some(ctx_req) = parse_context_cli_args(rest)? {
        return match ctx_req {
            ContextCliAction::Status { project } => {
                endpoint
                    .call("context_status", json!({ "project": project }))
                    .await
            }
            ContextCliAction::Reconcile { project } => {
                endpoint
                    .call("context_reconcile", json!({ "project": project }))
                    .await
            }
            ContextCliAction::Query {
                project,
                entity_kind,
                label_contains,
                limit,
            } => {
                endpoint
                    .call(
                        "context_query",
                        json!({
                            "project": project,
                            "entity_kind": entity_kind,
                            "label_contains": label_contains,
                            "limit": limit,
                        }),
                    )
                    .await
            }
            ContextCliAction::Traverse {
                project,
                start_node_id,
                max_depth,
                rel_type,
            } => {
                endpoint
                    .call(
                        "context_traverse",
                        json!({
                            "project": project,
                            "start_node_id": start_node_id,
                            "max_depth": max_depth,
                            "rel_type": rel_type,
                        }),
                    )
                    .await
            }
            ContextCliAction::Tombstone { project, node_id } => {
                endpoint
                    .call(
                        "context_tombstone",
                        json!({ "project": project, "node_id": node_id }),
                    )
                    .await
            }
            ContextCliAction::Purge { project } => {
                endpoint
                    .call("context_purge", json!({ "project": project }))
                    .await
            }
            ContextCliAction::Export { project, out_path } => {
                let res = endpoint
                    .call("context_export", json!({ "project": project }))
                    .await?;
                if let Some(out) = out_path {
                    std::fs::write(&out, serde_json::to_string_pretty(&res)?)?;
                    return Ok(
                        json!({ "exported_to": out, "sha256": res.get("sha256").cloned().unwrap_or(Value::Null) }),
                    );
                }
                Ok(res)
            }
            ContextCliAction::Import { project, in_path } => {
                let raw = std::fs::read_to_string(&in_path)?;
                let bundle: Value = serde_json::from_str(&raw)?;
                endpoint
                    .call(
                        "context_import",
                        json!({ "project": project, "bundle": bundle }),
                    )
                    .await
            }
        };
    }
    if let Some(agent_req) = parse_agent_cli_args(rest)? {
        return match agent_req {
            AgentCliAction::CredsAdd {
                provider,
                label,
                api_key,
            } => {
                endpoint
                    .call(
                        "agent_credential_add",
                        json!({
                            "provider": provider,
                            "label": label,
                            "api_key": api_key,
                        }),
                    )
                    .await
            }
            AgentCliAction::CredsList { provider } => {
                endpoint
                    .call("agent_credential_list", json!({ "provider": provider }))
                    .await
            }
            AgentCliAction::CredsValidate { credential_id } => {
                endpoint
                    .call(
                        "agent_credential_validate",
                        json!({ "credential_id": credential_id }),
                    )
                    .await
            }
            AgentCliAction::CredsRotate {
                credential_id,
                api_key,
            } => {
                endpoint
                    .call(
                        "agent_credential_rotate",
                        json!({ "credential_id": credential_id, "api_key": api_key }),
                    )
                    .await
            }
            AgentCliAction::CredsRevoke { credential_id } => {
                endpoint
                    .call(
                        "agent_credential_revoke",
                        json!({ "credential_id": credential_id }),
                    )
                    .await
            }
            AgentCliAction::Select {
                project,
                provider,
                model_id,
                credential_id,
            } => {
                endpoint
                    .call(
                        "agent_preference_set",
                        json!({
                            "project": project,
                            "provider": provider,
                            "model_id": model_id,
                            "credential_id": credential_id,
                        }),
                    )
                    .await
            }
            AgentCliAction::SessionStart {
                project,
                provider,
                model_id,
                credential_id,
            } => {
                endpoint
                    .call(
                        "agent_session_create",
                        json!({
                            "project": project,
                            "provider": provider,
                            "model_id": model_id,
                            "credential_id": credential_id,
                        }),
                    )
                    .await
            }
            AgentCliAction::Invoke { session_id, prompt } => {
                endpoint
                    .call(
                        "agent_session_invoke",
                        json!({ "session_id": session_id, "prompt": prompt }),
                    )
                    .await
            }
            AgentCliAction::Cancel { session_id } => {
                endpoint
                    .call("agent_session_cancel", json!({ "session_id": session_id }))
                    .await
            }
            AgentCliAction::Logs { project, limit } => {
                endpoint
                    .call(
                        "agent_session_logs",
                        json!({ "project": project, "limit": limit }),
                    )
                    .await
            }
        };
    }
    if let Some(dev_req) = parse_device_cli_args(rest)? {
        return match dev_req {
            DeviceCliAction::List { project } => {
                endpoint
                    .call("device_list", json!({ "project": project }))
                    .await
            }
            DeviceCliAction::Config { human } => {
                endpoint
                    .call("device_config_inspect", json!({ "human": human }))
                    .await
            }
        };
    }
    if let Some(conn_req) = parse_connected_cli_args(rest)? {
        return match conn_req {
            ConnectedCliAction::List { provider } => {
                endpoint
                    .call("connected_acc_list", json!({ "provider": provider }))
                    .await
            }
            ConnectedCliAction::EditInteractive => {
                let mut action = String::new();
                eprint!("Connected Account Action [add|default|reauth|disconnect]: ");
                std::io::stderr().flush()?;
                std::io::stdin().read_line(&mut action)?;
                match action.trim() {
                    "add" => {
                        let (mut prov, mut lbl, mut scp, mut cred) =
                            (String::new(), String::new(), String::new(), String::new());
                        eprint!("Provider (github|google_drive|nextcloud|linear|slack): ");
                        std::io::stderr().flush()?;
                        std::io::stdin().read_line(&mut prov)?;
                        eprint!("Account label: ");
                        std::io::stderr().flush()?;
                        std::io::stdin().read_line(&mut lbl)?;
                        eprint!("Comma-separated scopes: ");
                        std::io::stderr().flush()?;
                        std::io::stdin().read_line(&mut scp)?;
                        eprint!("Token/Credential: ");
                        std::io::stderr().flush()?;
                        std::io::stdin().read_line(&mut cred)?;
                        let scopes: Vec<String> = scp
                            .split(',')
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .collect();
                        endpoint
                            .call(
                                "connected_acc_add",
                                json!({
                                    "provider": prov.trim(),
                                    "account_label": lbl.trim(),
                                    "scopes": scopes,
                                    "credential": cred.trim(),
                                    "make_default": true,
                                }),
                            )
                            .await
                    }
                    "default" => {
                        let mut id = String::new();
                        eprint!("Account ID: ");
                        std::io::stderr().flush()?;
                        std::io::stdin().read_line(&mut id)?;
                        endpoint
                            .call(
                                "connected_acc_select_default",
                                json!({ "account_id": id.trim() }),
                            )
                            .await
                    }
                    "disconnect" => {
                        let mut id = String::new();
                        eprint!("Account ID: ");
                        std::io::stderr().flush()?;
                        std::io::stdin().read_line(&mut id)?;
                        endpoint
                            .call(
                                "connected_acc_disconnect",
                                json!({ "account_id": id.trim() }),
                            )
                            .await
                    }
                    other => Err(CliError::Usage(format!(
                        "unsupported interactive action `{other}`"
                    ))),
                }
            }
            ConnectedCliAction::EditAdd {
                provider,
                account_label,
                scopes,
                credential,
                make_default,
            } => {
                endpoint
                    .call(
                        "connected_acc_add",
                        json!({
                            "provider": provider,
                            "account_label": account_label,
                            "scopes": scopes,
                            "credential": credential,
                            "make_default": make_default,
                        }),
                    )
                    .await
            }
            ConnectedCliAction::EditSelectDefault { account_id } => {
                endpoint
                    .call(
                        "connected_acc_select_default",
                        json!({ "account_id": account_id }),
                    )
                    .await
            }
            ConnectedCliAction::EditDisconnect { account_id } => {
                endpoint
                    .call(
                        "connected_acc_disconnect",
                        json!({ "account_id": account_id }),
                    )
                    .await
            }
            ConnectedCliAction::EditReauth {
                account_id,
                credential,
            } => {
                endpoint
                    .call(
                        "connected_acc_reauth",
                        json!({ "account_id": account_id, "credential": credential }),
                    )
                    .await
            }
            ConnectedCliAction::GitHubPublish {
                project,
                owner,
                repo,
                visibility,
                branch,
                account_id,
                approval_id,
                confirmed,
            } => {
                endpoint
                    .call(
                        "connected_acc_github_publish",
                        json!({
                            "project": project,
                            "owner": owner,
                            "repo": repo,
                            "visibility": visibility,
                            "branch": branch,
                            "account_id": account_id,
                            "approval_id": approval_id,
                            "confirmed": confirmed,
                            "auth_verified": confirmed,
                        }),
                    )
                    .await
            }
        };
    }
    if rest.is_empty() {
        return endpoint.call("app_status", json!({})).await;
    }

    let cmd = rest[0].as_str();
    let args = &rest[1..];

    match cmd {
        "architecture" => match endpoint.call("environment.architecture_report", json!({})).await {
            Ok(v) => Ok(v),
            Err(CliError::IpcConnection(_)) => {
                let rep = environment_engine::discover_architecture_report(false);
                Ok(serde_json::to_value(rep).unwrap_or_default())
            }
            Err(e) => Err(e),
        },
        "platform" => {
            if has_flag(args, "--offline") {
                let host = environment_engine::discover_host_diagnostics(None);
                Ok(serde_json::to_value(host.linux_platform).unwrap_or_default())
            } else {
                match endpoint.call("environment.linux_platform", json!({})).await {
                    Ok(v) => Ok(v),
                    Err(CliError::IpcConnection(_)) => {
                        let host = environment_engine::discover_host_diagnostics(None);
                        Ok(serde_json::to_value(host.linux_platform).unwrap_or_default())
                    }
                    Err(e) => Err(e),
                }
            }
        }
        "health" => endpoint.call("health_check", json!({})).await,
        "version" | "--version" | "-V" => {
            let probe_wait = if std::env::var_os("CUPRUM_IPC_WAIT_MS").is_some() {
                endpoint.default_wait_ms()
            } else {
                250
            };
            match endpoint.call_with_wait("app_version", json!({}), probe_wait).await {
                Ok(mut v) => {
                    if let Some(obj) = v.as_object_mut() {
                        obj.insert("daemon_connected".to_string(), json!(true));
                    }
                    Ok(v)
                }
                Err(CliError::IpcConnection(_)) => Ok(json!({
                    "application": "cuprum",
                    "version": env!("CARGO_PKG_VERSION"),
                    "build_commit": option_env!("CUPRUM_BUILD_COMMIT").unwrap_or("unknown"),
                    "build_target": option_env!("CUPRUM_TARGET_TRIPLE").unwrap_or("unknown"),
                    "build_channel": option_env!("CUPRUM_BUILD_CHANNEL").unwrap_or("dev"),
                    "rustc_version": option_env!("CUPRUM_RUSTC_VERSION").unwrap_or("unknown"),
                    "source_date_epoch": option_env!("CUPRUM_BUILD_SOURCE_DATE_EPOCH").unwrap_or("0"),
                    "daemon_connected": false,
                    "application_update_policy": "notify_only",
                    "tool_update_policy": "user_authorized",
                    "release_repository": "https://github.com/callmetechnophile/cuprum",
                })),
                Err(e) => Err(e),
            }
        }
        "status" => {
            let probe_wait = if std::env::var_os("CUPRUM_IPC_WAIT_MS").is_some() {
                endpoint.default_wait_ms()
            } else {
                250
            };
            match endpoint.call_with_wait("app_status", json!({}), probe_wait).await {
                Ok(mut v) => {
                    if let Some(obj) = v.as_object_mut() {
                        obj.insert("daemon_connected".to_string(), json!(true));
                        obj.insert("daemon_state".to_string(), json!("running"));
                        obj.insert("endpoint".to_string(), json!(endpoint.endpoint_string()));
                    }
                    Ok(v)
                }
                Err(CliError::IpcConnection(reason)) => {
                    let host = environment_engine::discover_host_diagnostics(None);
                    let ws = environment_engine::discover_workspace_info(None, None, true)
                        .map(|w| serde_json::to_value(w).unwrap_or_default())
                        .unwrap_or_else(|e| {
                            json!({ "found": false, "valid": false, "error": e.to_string() })
                        });
                    Ok(json!({
                        "daemon_connected": false,
                        "daemon_state": "stopped",
                        "endpoint": endpoint.endpoint_string(),
                        "application": {
                            "application": "cuprum",
                            "version": env!("CARGO_PKG_VERSION"),
                            "daemon_connected": false,
                        },
                        "workspace": ws,
                        "podman_available": host.podman_available,
                        "buildah_available": host.buildah_available,
                        "connection_detail": reason,
                        "message": "Cuprum daemon is stopped. Run `cuprum --activate` to start.",
                    }))
                }
                Err(e) => Err(e),
            }
        }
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
            Ok(mut v) => {
                if let Some(obj) = v.as_object_mut() {
                    obj.insert(
                        "terminal".to_string(),
                        crate::terminal::inspect_terminal_summary(),
                    );
                }
                Ok(v)
            }
            Err(CliError::IpcConnection(_)) => {
                // Offline fallback strictly inside Rust when daemon isn't started yet
                let host = environment_engine::discover_host_diagnostics(None);
                let ws = environment_engine::discover_workspace_info(None, None, true)
                    .map(|w| serde_json::to_value(w).unwrap_or_default())
                    .unwrap_or_else(|e| json!({ "found": false, "valid": false, "error": e.to_string() }));
                let lp = &host.linux_platform;
                let plat_status = if lp.tier
                    == environment_engine::PlatformSupportTier::Tier3UnsupportedOrBlocked
                {
                    "FAIL"
                } else {
                    "PASS"
                };
                let checks = vec![
                    json!({
                        "name": "linux_execution_platform",
                        "status": plat_status,
                        "detail": format!(
                            "distro={} {:?} version={:?} libc={} init={:?} pm={:?} tier={:?}",
                            lp.os_release.id, lp.family, lp.os_release.version_id, lp.libc.kind, lp.init_system, lp.package_manager, lp.tier
                        ),
                    }),
                    json!({
                        "name": "rootless_podman_buildah_skopeo",
                        "status": if host.podman_available && host.buildah_available && host.skopeo_available { "PASS" } else { "FAIL" },
                        "detail": format!("podman={} buildah={} skopeo={}", host.podman_available, host.buildah_available, host.skopeo_available),
                    }),
                ];
                Ok(json!({
                    "workspace": ws,
                    "host": host,
                    "checks": checks,
                    "terminal": crate::terminal::inspect_terminal_summary(),
                    "daemon_connected": false,
                }))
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
                        "overall_status": if podman_ok { "WARNING" } else { "FAIL" },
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
        "storage" => match args.first().map(String::as_str) {
            Some("cleanup") => {
                let buckets: Vec<String> = flag_value(args, "--bucket")
                    .map(|s| s.split(',').map(|b| b.trim().to_string()).filter(|b| !b.is_empty()).collect())
                    .unwrap_or_default();
                let confirmed = has_flag(args, "--confirm");
                if confirmed {
                    endpoint
                        .call(
                            "storage_cleanup",
                            json!({ "buckets": buckets, "confirmed": true }),
                        )
                        .await
                } else {
                    endpoint
                        .call("storage_cleanup_preview", json!({ "buckets": buckets }))
                        .await
                }
            }
            _ => endpoint
                .call(
                    "get_storage_status",
                    json!({ "refresh": has_flag(args, "--refresh") }),
                )
                .await,
        },
        "diagnostics" => endpoint
            .call(
                "diagnostics_bundle",
                json!({ "output_path": flag_value(args, "--out") }),
            )
            .await,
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
                let confirmed = has_flag(args, "--execute") || has_flag(args, "--yes") || has_flag(args, "--confirm");
                let mut edition = flag_value(args, "--edition");
                let mut has_license = has_flag(args, "--has-license") || has_flag(args, "--confirm-license");
                if confirmed && edition.is_none() && std::io::stdin().is_terminal() {
                    if let Ok(insp) = endpoint.call("library_inspect", json!({ "tool_id": tid })).await {
                        if let Some(eds) = insp
                            .get("tool")
                            .and_then(|t| t.get("editions"))
                            .and_then(|v| v.as_array())
                            .filter(|arr| !arr.is_empty())
                        {
                            let tname = insp
                                .get("tool")
                                .and_then(|t| t.get("name"))
                                .and_then(|v| v.as_str())
                                .unwrap_or(tid);
                            let stdin = std::io::stdin();
                            let mut reader = BufReader::new(stdin.lock());
                            let mut stderr = std::io::stderr();
                            let (picked, lic) = resolve_interactive_edition_choice(
                                tname,
                                eds,
                                &mut reader,
                                &mut stderr,
                            )?;
                            edition = Some(picked);
                            has_license = has_license || lic;
                        }
                    }
                }
                endpoint
                    .call(
                        "library_tool_install",
                        json!({
                            "tool_id": tid,
                            "requested_version": flag_value(args, "--version"),
                            "project": flag_value(args, "--project"),
                            "confirmed": confirmed,
                            "edition": edition,
                            "has_license": has_license,
                        }),
                    )
                    .await
            }
            Some("uninstall") => {
                let tid = args.get(1).ok_or_else(|| CliError::Usage("Missing <tool>".into()))?;
                let confirmed = has_flag(args, "--execute") || has_flag(args, "--yes") || has_flag(args, "--confirm");
                let force = has_flag(args, "--force");
                let remove_image = !has_flag(args, "--keep-image");
                endpoint
                    .call(
                        "library_tool_uninstall",
                        json!({
                            "tool_id": tid,
                            "confirmed": confirmed,
                            "force": force,
                            "remove_image": remove_image,
                        }),
                    )
                    .await
            }
            Some("rollback") => {
                let tid = args.get(1).ok_or_else(|| CliError::Usage("Missing <tool>".into()))?;
                let confirmed = has_flag(args, "--execute") || has_flag(args, "--yes") || has_flag(args, "--confirm");
                endpoint
                    .call(
                        "library_tool_rollback",
                        json!({ "tool_id": tid, "confirmed": confirmed }),
                    )
                    .await
            }
            Some("update") => {
                let tid = args.get(1).ok_or_else(|| CliError::Usage("Missing <tool>".into()))?;
                let confirmed = has_flag(args, "--execute") || has_flag(args, "--yes") || has_flag(args, "--confirm");
                endpoint
                    .call("update_tool", json!({ "tool_id": tid, "confirmed": confirmed }))
                    .await
            }
            Some("connect") => {
                let tid = args.get(1).ok_or_else(|| {
                    CliError::Usage(
                        "Usage: cuprum tool connect <tool_id> [--purpose <text>] [--registry <path>]".into(),
                    )
                })?;
                let purpose = flag_value(args, "--purpose");
                let reg_path = flag_value(args, "--registry")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| {
                        resolve_repo_root_for_cli().join("registry/data/electronics-tools.json")
                    });
                build_tool_connection_descriptor(&reg_path, tid, purpose.as_deref())
            }
            Some("manifest") => {
                let category = flag_value(args, "--category");
                let reg_path = flag_value(args, "--registry")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| {
                        resolve_repo_root_for_cli().join("registry/data/electronics-tools.json")
                    });
                build_tool_connection_manifest(&reg_path, category.as_deref())
            }
            Some(tid) => endpoint.call("get_tool", json!({ "tool_id": tid })).await,
            None => Err(CliError::Usage(
                "Usage: cuprum tool <list|status <tool>|connect <tool> [--purpose <text>]|manifest [--category <id>]|install <tool> [--execute]|uninstall <tool> [--execute]|rollback <tool> [--execute]|update <tool> [--execute]|<tool_id>>".into(),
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
                let confirmed = has_flag(args, "--yes") || has_flag(args, "--confirm") || has_flag(args, "--execute");
                if confirmed || !std::io::stdin().is_terminal() {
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
                } else {
                    let preview = endpoint
                        .call(
                            "update_all",
                            json!({
                                "exclude": exclude,
                                "selected": selected,
                                "confirmed": false,
                            }),
                        )
                        .await?;
                    let stdin = std::io::stdin();
                    let mut reader = BufReader::new(stdin.lock());
                    let mut stderr = std::io::stderr();
                    if prompt_batch_update_confirmation(&preview, &mut reader, &mut stderr)? {
                        endpoint
                            .call(
                                "update_all",
                                json!({
                                    "exclude": exclude,
                                    "selected": selected,
                                    "confirmed": true,
                                }),
                            )
                            .await
                    } else {
                        Ok(preview)
                    }
                }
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
        "resolve-pod" => {
            let pod = args
                .iter()
                .find(|a| !a.starts_with('-'))
                .ok_or_else(|| {
                    CliError::Usage(
                        "Usage: cuprum resolve-pod <pod> [--tools <a,b>] [--repo-root <path>] [--offline]".into(),
                    )
                })?;
            let tools: Option<Vec<String>> = flag_value(args, "--tools").map(|raw| {
                raw.split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .collect()
            });
            let offline = has_flag(args, "--offline");
            if !offline {
                match endpoint
                    .call(
                        "resolve_pod_dependencies",
                        json!({
                            "pod": pod,
                            "tool_ids": tools,
                        }),
                    )
                    .await
                {
                    Ok(resp) => return Ok(resp),
                    Err(CliError::IpcConnection(_)) => {}
                    Err(e) => return Err(e),
                }
            }
            let repo_root = match flag_value(args, "--repo-root") {
                Some(p) => PathBuf::from(p),
                None => environment_engine::discover_workspace_info(None, None, false)
                    .map(|w| w.root)
                    .map_err(|e| CliError::Rpc {
                        code: "WORKSPACE_ERROR".to_string(),
                        message: e.to_string(),
                    })?,
            };
            let manifest = repo_root
                .join("registry")
                .join("data")
                .join("electronics-tools.json");
            let store = registry_engine::RegistryStore::from_json_file(&manifest, None)
                .map_err(|e| CliError::Rpc {
                    code: "REGISTRY_ERROR".to_string(),
                    message: e.to_string(),
                })?;
            let plan = resolver_engine::resolve_pod_dependencies(
                &store,
                &repo_root,
                pod,
                tools.as_deref(),
            )
            .map_err(|e| CliError::Rpc {
                code: "RESOLVER_ERROR".to_string(),
                message: e.to_string(),
            })?;
            Ok(serde_json::to_value(plan)?)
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
        "jobs" => match args.first().map(String::as_str) {
            None | Some("list") => endpoint.call("list_jobs", json!({})).await,
            Some("queue") => endpoint.call("queue_status", json!({})).await,
            Some("inspect") => {
                let jid = args.get(1).ok_or_else(|| CliError::Usage("Missing <job_id>".into()))?;
                endpoint.call("inspect_job", json!({ "job_id": jid })).await
            }
            Some("logs") => {
                let jid = args.get(1).ok_or_else(|| CliError::Usage("Missing <job_id>".into()))?;
                let limit = flag_value(args, "--limit")
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(200);
                endpoint
                    .call("job_logs", json!({ "job_id": jid, "limit": limit }))
                    .await
            }
            Some("cancel") => {
                let jid = args.get(1).ok_or_else(|| CliError::Usage("Missing <job_id>".into()))?;
                endpoint.call("cancel_job", json!({ "job_id": jid })).await
            }
            Some("retry") => {
                let jid = args.get(1).ok_or_else(|| CliError::Usage("Missing <job_id>".into()))?;
                endpoint
                    .call(
                        "retry_job",
                        json!({
                            "job_id": jid,
                            "confirmed_non_idempotent": has_flag(args, "--confirm-non-idempotent"),
                        }),
                    )
                    .await
            }
            Some("submit") => {
                let tid = args.get(1).ok_or_else(|| CliError::Usage("Missing <tool_id>".into()))?;
                let sep_pos = args.iter().position(|a| a == "--");
                let flag_slice = sep_pos.map(|idx| &args[..idx]).unwrap_or(args);
                let cmd: Vec<String> = match sep_pos {
                    Some(idx) => args[idx + 1..].to_vec(),
                    None => Vec::new(),
                };
                if cmd.is_empty() {
                    return Err(CliError::Usage(
                        "Usage: cuprum jobs submit <tool_id> [--project <dir>] [--priority <n>] [--depends-on <id1,id2>] [--cpu <n>] [--memory-mb <mb>] [--gpu] [--max-retries <n>] [--idempotent] -- <command...>".into(),
                    ));
                }
                let deps: Vec<String> = flag_value(flag_slice, "--depends-on")
                    .map(|s| {
                        s.split(',')
                            .map(str::trim)
                            .filter(|x| !x.is_empty())
                            .map(ToString::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                endpoint
                    .call(
                        "submit_job",
                        json!({
                            "tool_id": tid,
                            "project_path": flag_value(flag_slice, "--project"),
                            "priority": flag_value(flag_slice, "--priority").and_then(|s| s.parse::<i64>().ok()).unwrap_or(0),
                            "depends_on": deps,
                            "cpu_cores": flag_value(flag_slice, "--cpu").and_then(|s| s.parse::<f64>().ok()),
                            "memory_mb": flag_value(flag_slice, "--memory-mb").and_then(|s| s.parse::<u64>().ok()),
                            "gpu_required": has_flag(flag_slice, "--gpu"),
                            "allow_hardware_access": has_flag(flag_slice, "--allow-hardware") || has_flag(flag_slice, "--gpu"),
                            "max_retries": flag_value(flag_slice, "--max-retries").and_then(|s| s.parse::<u64>().ok()).unwrap_or(0),
                            "idempotent": has_flag(flag_slice, "--idempotent"),
                            "command": cmd,
                        }),
                    )
                    .await
            }
            _ => Err(CliError::Usage(
                "Usage: cuprum jobs <list|submit|inspect|cancel|retry|logs|queue>".into(),
            )),
        },
        "hpc" => match args.first().map(String::as_str) {
            Some("inventory") | Some("preflight") => {
                let role_str =
                    flag_value(args, "--role").unwrap_or_else(|| "execution".to_string());
                let role = match role_str.to_ascii_lowercase().as_str() {
                    "control" => hpc_contracts::HostRole::Control,
                    "login" => hpc_contracts::HostRole::Login,
                    "execution" => hpc_contracts::HostRole::Execution,
                    other => {
                        return Err(CliError::Usage(format!(
                            "Invalid --role `{other}` (expected control, login, or execution)"
                        )));
                    }
                };
                let mut custom_paths: Vec<PathBuf> = Vec::new();
                for window in args.windows(2) {
                    if window[0] == "--path" {
                        custom_paths.push(PathBuf::from(&window[1]));
                    }
                }
                let path_refs: Vec<&std::path::Path> =
                    custom_paths.iter().map(PathBuf::as_path).collect();
                let rep = environment_engine::collect_host_preflight_read_only(
                    role,
                    if path_refs.is_empty() {
                        None
                    } else {
                        Some(&path_refs)
                    },
                );
                Ok(serde_json::to_value(&rep)?)
            }
            Some("scheduler") => {
                use hpc_contracts::SchedulerAdapter;
                let backend = flag_value(args, "--backend")
                    .unwrap_or_else(|| "openpbs".to_string())
                    .to_ascii_lowercase();
                let openpbs_adapter = scheduler_engine::openpbs::OpenPbsAdapter::system_default();
                let slurm_adapter = scheduler_engine::slurm::SlurmAdapter::system_default();
                let adapter: &dyn SchedulerAdapter = match backend.as_str() {
                    "openpbs" | "pbs" => &openpbs_adapter,
                    "slurm" => &slurm_adapter,
                    other => {
                        return Err(CliError::Usage(format!(
                            "Invalid --backend `{other}` (expected openpbs or slurm)"
                        )));
                    }
                };
                let map_err = |e: hpc_contracts::ContractError| CliError::Rpc {
                    code: "SCHEDULER_ERROR".to_string(),
                    message: e.to_string(),
                };
                match args.get(1).map(String::as_str) {
                    Some("capabilities") => {
                        let caps = adapter.discover_capabilities().map_err(map_err)?;
                        Ok(serde_json::to_value(&caps)?)
                    }
                    Some("queues") => {
                        let queues = adapter.list_partitions_or_queues().map_err(map_err)?;
                        Ok(serde_json::to_value(&queues)?)
                    }
                    Some("nodes") => {
                        let nodes = adapter.list_nodes().map_err(map_err)?;
                        Ok(serde_json::to_value(&nodes)?)
                    }
                    Some("jobs") => {
                        let user = flag_value(args, "--user");
                        let jobs = adapter.list_jobs(user.as_deref()).map_err(map_err)?;
                        Ok(serde_json::to_value(&jobs)?)
                    }
                    Some("cluster-check") => {
                        if backend == "slurm" {
                            return Err(CliError::Usage(
                                "`cluster-check` is currently implemented for --backend openpbs only".into(),
                            ));
                        }
                        let min_nodes = flag_value(args, "--min-nodes")
                            .and_then(|s| s.parse::<usize>().ok())
                            .unwrap_or(2);
                        let rep = openpbs_adapter
                            .check_multinode_cluster(min_nodes)
                            .map_err(map_err)?;
                        Ok(serde_json::to_value(&rep)?)
                    }
                    Some("reconcile") => {
                        let mut keys = Vec::new();
                        for window in args.windows(2) {
                            if window[0] == "--key" {
                                keys.push(
                                    hpc_contracts::SubmissionIdempotencyKey::new(&window[1])
                                        .map_err(map_err)?,
                                );
                            }
                        }
                        if backend == "slurm" {
                            let jobs = slurm_adapter.reconcile(&keys).map_err(map_err)?;
                            Ok(serde_json::to_value(&jobs)?)
                        } else {
                            let rep = openpbs_adapter
                                .reconcile_cluster_state(&keys)
                                .map_err(map_err)?;
                            Ok(serde_json::to_value(&rep)?)
                        }
                    }
                    _ => Err(CliError::Usage(
                        "Usage: cuprum hpc scheduler <capabilities|queues|nodes|jobs|cluster-check|reconcile> [--backend openpbs|slurm] [--user <name>] [--min-nodes <n>] [--key <idempotency_key>] [--json]".into(),
                    )),
                }
            }
            Some("exec-in-pbs") => {
                use container_manager::pbs_podman::{
                    HpcRuntimeAdapter, PbsPodmanExecSpec, RootlessPodmanPbsRunner,
                };
                use std::sync::atomic::AtomicBool;
                use std::sync::Arc;
                let spec_path = flag_value(args, "--spec").ok_or_else(|| {
                    CliError::Usage(
                        "Usage: cuprum hpc exec-in-pbs --spec <spec.json> [--plan-only] [--json]".into(),
                    )
                })?;
                let raw = std::fs::read_to_string(&spec_path)?;
                let spec: PbsPodmanExecSpec = serde_json::from_str(&raw)?;
                let runner = RootlessPodmanPbsRunner::system_default();
                let map_err = |e: container_manager::pbs_podman::HpcRuntimeError| CliError::Rpc {
                    code: "HPC_RUNTIME_ERROR".to_string(),
                    message: e.to_string(),
                };
                if has_flag(args, "--plan-only") {
                    let plan = runner.plan_execution(&spec).map_err(map_err)?;
                    Ok(serde_json::to_value(&plan)?)
                } else {
                    let prov = runner
                        .execute_in_allocation(&spec, &[], Arc::new(AtomicBool::new(false)))
                        .map_err(map_err)?;
                    Ok(serde_json::to_value(&prov)?)
                }
            }
            Some("accounting") => {
                use hpc_control_plane::accounting::{render_prometheus_metrics, AccountingLedger};
                let db_path = flag_value(args, "--db").ok_or_else(|| {
                    CliError::Usage(
                        "Usage: cuprum hpc accounting --db <sqlite_path> [--scope <uuid>] [--prometheus] [--json]".into(),
                    )
                })?;
                let scope_id = match flag_value(args, "--scope") {
                    Some(raw) => Some(uuid::Uuid::parse_str(&raw).map_err(|e| {
                        CliError::Usage(format!("invalid --scope UUID `{raw}`: {e}"))
                    })?),
                    None => None,
                };
                let ledger = AccountingLedger::open(std::path::Path::new(&db_path)).map_err(|e| {
                    CliError::Rpc {
                        code: "HPC_ACCOUNTING_ERROR".to_string(),
                        message: e.to_string(),
                    }
                })?;
                let samples = ledger.list_samples(scope_id).map_err(|e| CliError::Rpc {
                    code: "HPC_ACCOUNTING_ERROR".to_string(),
                    message: e.to_string(),
                })?;
                if has_flag(args, "--prometheus") {
                    Ok(json!({
                        "count": samples.len(),
                        "prometheus_text": render_prometheus_metrics(&samples),
                    }))
                } else {
                    Ok(serde_json::to_value(&samples)?)
                }
            }
            Some("provenance") => {
                use hpc_control_plane::accounting::AccountingLedger;
                let db_path = flag_value(args, "--db").ok_or_else(|| {
                    CliError::Usage(
                        "Usage: cuprum hpc provenance --db <sqlite_path> --workload <uuid> [--json]".into(),
                    )
                })?;
                let raw_wid = flag_value(args, "--workload").ok_or_else(|| {
                    CliError::Usage(
                        "Usage: cuprum hpc provenance --db <sqlite_path> --workload <uuid> [--json]".into(),
                    )
                })?;
                let wid = uuid::Uuid::parse_str(&raw_wid).map_err(|e| {
                    CliError::Usage(format!("invalid --workload UUID `{raw_wid}`: {e}"))
                })?;
                let ledger = AccountingLedger::open(std::path::Path::new(&db_path)).map_err(|e| {
                    CliError::Rpc {
                        code: "HPC_PROVENANCE_ERROR".to_string(),
                        message: e.to_string(),
                    }
                })?;
                let summary = ledger
                    .get_workload_summary(wid)
                    .map_err(|e| CliError::Rpc {
                        code: "HPC_PROVENANCE_ERROR".to_string(),
                        message: e.to_string(),
                    })?;
                match summary {
                    Some(s) => Ok(serde_json::to_value(&s)?),
                    None => Err(CliError::Rpc {
                        code: "HPC_WORKLOAD_NOT_FOUND".to_string(),
                        message: format!("no provenance found for workload `{wid}`"),
                    }),
                }
            }
            Some("mcp") => {
                use hpc_control_plane::accounting::AccountingLedger;
                use hpc_control_plane::mcp::{
                    load_registry_if_present, LocalLabOpenPbsAdapter, McpAuthStore, McpServer,
                    McpServerConfig, MAX_MCP_TOOL_OUTPUT_BYTES,
                };
                use hpc_control_plane::store::ControllerStore;
                use scheduler_engine::openpbs::OpenPbsAdapter;

                let usage = "Usage: cuprum hpc mcp --db <sqlite_path> --cluster-id <uuid> --client-id <uuid> [--registry <json>] [--mock-openpbs]";
                let db_path = flag_value(args, "--db").ok_or_else(|| CliError::Usage(usage.into()))?;
                let cluster_id = flag_value(args, "--cluster-id")
                    .and_then(|s| uuid::Uuid::parse_str(&s).ok())
                    .ok_or_else(|| CliError::Usage(usage.into()))?;
                let client_id = flag_value(args, "--client-id")
                    .and_then(|s| uuid::Uuid::parse_str(&s).ok())
                    .ok_or_else(|| CliError::Usage(usage.into()))?;
                let reg_path = flag_value(args, "--registry").map(std::path::PathBuf::from);
                let mock_openpbs = has_flag(args, "--mock-openpbs");

                let map_mcp_err = |e: hpc_control_plane::ControlPlaneError| CliError::Rpc {
                    code: "HPC_MCP_ERROR".to_string(),
                    message: e.to_string(),
                };
                let db = std::path::Path::new(&db_path);
                let store = ControllerStore::open(db).map_err(map_mcp_err)?;
                let accounting = AccountingLedger::open(db).map_err(map_mcp_err)?;
                let auth = McpAuthStore::open(db).map_err(map_mcp_err)?;
                let registry = load_registry_if_present(reg_path.as_deref());
                let config = McpServerConfig {
                    active_client_id: client_id,
                    default_cluster_id: cluster_id,
                    max_output_bytes: MAX_MCP_TOOL_OUTPUT_BYTES,
                };
                let stdin = std::io::BufReader::new(std::io::stdin().lock());
                let stdout = std::io::BufWriter::new(std::io::stdout().lock());
                if mock_openpbs {
                    let server = McpServer {
                        store,
                        accounting,
                        auth,
                        scheduler: LocalLabOpenPbsAdapter::new(),
                        registry,
                        config,
                    };
                    server.serve_stdio(stdin, stdout).map_err(map_mcp_err)?;
                } else {
                    let server = McpServer {
                        store,
                        accounting,
                        auth,
                        scheduler: OpenPbsAdapter::system_default(),
                        registry,
                        config,
                    };
                    server.serve_stdio(stdin, stdout).map_err(map_mcp_err)?;
                }
                Ok(json!({ "stdio_raw_completed": true }))
            }
            Some("bootstrap") => {
                use hpc_control_plane::bootstrap::{
                    apply_bootstrap_plan, current_bootstrap_timestamp, generate_bootstrap_plan,
                    load_bootstrap_state, rollback_bootstrap_cluster, run_bootstrap_preflight,
                    uninstall_bootstrap_cluster, BootstrapApproval, HostBootstrapSnapshot,
                    ManifestSmokeVerifier,
                };
                use hpc_contracts::ClusterManifest;

                let map_boot_err = |e: hpc_control_plane::ControlPlaneError| CliError::Rpc {
                    code: "HPC_BOOTSTRAP_ERROR".to_string(),
                    message: e.to_string(),
                };
                let sub = args.get(1).map(String::as_str);
                match sub {
                    Some("preflight") => {
                        let m_path = flag_value(args, "--manifest").ok_or_else(|| {
                            CliError::Usage("Usage: cuprum hpc bootstrap preflight --manifest <cluster.json> --hosts <hosts.json> [--json]".into())
                        })?;
                        let h_path = flag_value(args, "--hosts").ok_or_else(|| {
                            CliError::Usage("Usage: cuprum hpc bootstrap preflight --manifest <cluster.json> --hosts <hosts.json> [--json]".into())
                        })?;
                        let manifest: ClusterManifest =
                            serde_json::from_str(&std::fs::read_to_string(&m_path)?)?;
                        let hosts: Vec<HostBootstrapSnapshot> =
                            serde_json::from_str(&std::fs::read_to_string(&h_path)?)?;
                        let rep = run_bootstrap_preflight(&manifest, &hosts).map_err(map_boot_err)?;
                        Ok(serde_json::to_value(&rep)?)
                    }
                    Some("plan") => {
                        let m_path = flag_value(args, "--manifest").ok_or_else(|| {
                            CliError::Usage("Usage: cuprum hpc bootstrap plan --manifest <cluster.json> --hosts <hosts.json> --target-root <dir> [--version <ver>] [--json]".into())
                        })?;
                        let h_path = flag_value(args, "--hosts").ok_or_else(|| {
                            CliError::Usage("Usage: cuprum hpc bootstrap plan --manifest <cluster.json> --hosts <hosts.json> --target-root <dir> [--version <ver>] [--json]".into())
                        })?;
                        let target_root = flag_value(args, "--target-root").ok_or_else(|| {
                            CliError::Usage("Usage: cuprum hpc bootstrap plan --manifest <cluster.json> --hosts <hosts.json> --target-root <dir> [--version <ver>] [--json]".into())
                        })?;
                        let version = flag_value(args, "--version")
                            .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string());
                        let manifest: ClusterManifest =
                            serde_json::from_str(&std::fs::read_to_string(&m_path)?)?;
                        let hosts: Vec<HostBootstrapSnapshot> =
                            serde_json::from_str(&std::fs::read_to_string(&h_path)?)?;
                        let plan = generate_bootstrap_plan(
                            &manifest,
                            &hosts,
                            std::path::Path::new(&target_root),
                            &version,
                        )
                        .map_err(map_boot_err)?;
                        Ok(serde_json::to_value(&plan)?)
                    }
                    Some("apply") | Some("upgrade") => {
                        let m_path = flag_value(args, "--manifest").ok_or_else(|| {
                            CliError::Usage("Usage: cuprum hpc bootstrap apply --manifest <cluster.json> --hosts <hosts.json> --target-root <dir> --approved-by <admin> [--approve] [--version <ver>] [--json]".into())
                        })?;
                        let h_path = flag_value(args, "--hosts").ok_or_else(|| {
                            CliError::Usage("Usage: cuprum hpc bootstrap apply --manifest <cluster.json> --hosts <hosts.json> --target-root <dir> --approved-by <admin> [--approve] [--version <ver>] [--json]".into())
                        })?;
                        let target_root = flag_value(args, "--target-root").ok_or_else(|| {
                            CliError::Usage("Usage: cuprum hpc bootstrap apply --manifest <cluster.json> --hosts <hosts.json> --target-root <dir> --approved-by <admin> [--approve] [--version <ver>] [--json]".into())
                        })?;
                        if !has_flag(args, "--approve") {
                            return Err(CliError::Rpc {
                                code: "HPC_APPROVAL_REQUIRED".to_string(),
                                message: "explicit `--approve` flag is required to mutate target cluster".to_string(),
                            });
                        }
                        let approved_by = flag_value(args, "--approved-by").ok_or_else(|| {
                            CliError::Usage("`--approved-by <admin>` is required with `--approve`".into())
                        })?;
                        let version = flag_value(args, "--version")
                            .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string());
                        let manifest: ClusterManifest =
                            serde_json::from_str(&std::fs::read_to_string(&m_path)?)?;
                        let hosts: Vec<HostBootstrapSnapshot> =
                            serde_json::from_str(&std::fs::read_to_string(&h_path)?)?;
                        let target = std::path::Path::new(&target_root);
                        let plan = generate_bootstrap_plan(&manifest, &hosts, target, &version)
                            .map_err(map_boot_err)?;
                        let now = current_bootstrap_timestamp();
                        let approval = BootstrapApproval {
                            approved_by,
                            approved_at: now,
                            plan_sha256: plan.plan_sha256.clone(),
                        };
                        let state = apply_bootstrap_plan(
                            &manifest,
                            &plan,
                            &approval,
                            target,
                            &ManifestSmokeVerifier,
                            now,
                        )
                        .map_err(map_boot_err)?;
                        Ok(serde_json::to_value(&state)?)
                    }
                    Some("rollback") => {
                        let target_root = flag_value(args, "--target-root").ok_or_else(|| {
                            CliError::Usage("Usage: cuprum hpc bootstrap rollback --target-root <dir> [--json]".into())
                        })?;
                        let state = rollback_bootstrap_cluster(
                            std::path::Path::new(&target_root),
                            current_bootstrap_timestamp(),
                        )
                        .map_err(map_boot_err)?;
                        Ok(serde_json::to_value(&state)?)
                    }
                    Some("uninstall") => {
                        let target_root = flag_value(args, "--target-root").ok_or_else(|| {
                            CliError::Usage("Usage: cuprum hpc bootstrap uninstall --target-root <dir> [--json]".into())
                        })?;
                        let state = uninstall_bootstrap_cluster(
                            std::path::Path::new(&target_root),
                            current_bootstrap_timestamp(),
                        )
                        .map_err(map_boot_err)?;
                        Ok(serde_json::to_value(&state)?)
                    }
                    Some("status") => {
                        let target_root = flag_value(args, "--target-root").ok_or_else(|| {
                            CliError::Usage("Usage: cuprum hpc bootstrap status --target-root <dir> [--json]".into())
                        })?;
                        let state = load_bootstrap_state(std::path::Path::new(&target_root))
                            .map_err(map_boot_err)?;
                        Ok(serde_json::to_value(&state)?)
                    }
                    _ => Err(CliError::Usage(
                        "Usage: cuprum hpc bootstrap <preflight|plan|apply|upgrade|rollback|uninstall|status> ...".into(),
                    )),
                }
            }
            _ => Err(CliError::Usage(
                "Usage: cuprum hpc <inventory|preflight|scheduler|exec-in-pbs|accounting|provenance|mcp|bootstrap> ...".into(),
            )),
        },
        "config" => match args.first().map(String::as_str) {
            Some("get") => endpoint.call("config_get", json!({})).await,
            Some("show") => endpoint.call("config_show", json!({})).await,
            Some("validate") => endpoint.call("config_validate", json!({})).await,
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
            _ => Err(CliError::Usage("Usage: cuprum config <show|validate|get|set ...>".into())),
        },
        "tools" => match (args.first().map(String::as_str), args.get(1)) {
            (Some("inspect"), Some(tid)) => endpoint.call("tool_inspect_local", json!({ "tool_id": tid })).await,
            (Some("install"), Some(tid)) => {
                let confirmed = has_flag(args, "--execute") || has_flag(args, "--yes") || has_flag(args, "--confirm");
                endpoint
                    .call(
                        "tool_install",
                        json!({
                            "tool_id": tid,
                            "project": flag_value(args, "--project"),
                            "requested_version": flag_value(args, "--version"),
                            "edition": flag_value(args, "--edition"),
                            "has_license": has_flag(args, "--has-license") || has_flag(args, "--confirm-license"),
                            "confirmed": confirmed,
                            "execute_build": confirmed,
                        }),
                    )
                    .await
            }
            (Some("uninstall"), Some(tid)) => {
                let confirmed = has_flag(args, "--execute") || has_flag(args, "--yes") || has_flag(args, "--confirm");
                endpoint
                    .call(
                        "library_tool_uninstall",
                        json!({
                            "tool_id": tid,
                            "confirmed": confirmed,
                            "force": has_flag(args, "--force"),
                            "remove_image": !has_flag(args, "--keep-image"),
                        }),
                    )
                    .await
            }
            (Some("rollback"), Some(tid)) => {
                let confirmed = has_flag(args, "--execute") || has_flag(args, "--yes") || has_flag(args, "--confirm");
                endpoint
                    .call(
                        "library_tool_rollback",
                        json!({ "tool_id": tid, "confirmed": confirmed }),
                    )
                    .await
            }
            (Some("update"), Some(tid)) => endpoint
                .call(
                    "tool_update",
                    json!({
                        "tool_id": tid,
                        "execute_build": has_flag(args, "--execute"),
                    }),
                )
                .await,
            _ => Err(CliError::Usage("Usage: cuprum tools <inspect|install|uninstall|rollback|update> <tool_id>".into())),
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
        "provision" => match args.first().map(String::as_str) {
            Some("install-prereqs") => {
                let approve = has_flag(args, "--approve");
                let pkgs: Vec<String> = flag_value(args, "--packages")
                    .map(|s| {
                        s.split(',')
                            .map(str::trim)
                            .filter(|x| !x.is_empty())
                            .map(ToString::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                endpoint
                    .call(
                        "provision_install_prerequisites",
                        json!({ "approve_privilege": approve, "packages": pkgs }),
                    )
                    .await
            }
            _ => endpoint.call("provision_plan", json!({})).await,
        },
        "auth" => match args.first().map(String::as_str) {
            Some("login") => {
                let print_only = has_flag(args, "--print-url-only");
                let env_val = flag_value(args, "--env").unwrap_or_else(|| "prod".to_string());
                let auth_mode = flag_value(args, "--mode").unwrap_or_else(|| "oauth2".to_string());
                let email_arg = flag_value(args, "--email").or_else(|| flag_value(args, "--account"));
                let mut auth_out = endpoint
                    .call(
                        "adapter_external_op",
                        json!({
                            "service": "google_oauth",
                            "operation": "authenticate",
                            "idempotent": false,
                            "timeout_secs": 180,
                            "adapter_payload": {
                                "account_email": email_arg,
                                "auth_mode": auth_mode,
                                "print_url_only": print_only,
                                "open_browser": !has_flag(args, "--no-browser"),
                                "environment": env_val,
                            }
                        }),
                    )
                    .await?;
                if !print_only && !has_flag(args, "--no-auto-folder") {
                    let authed_email = auth_out
                        .get("account_email")
                        .and_then(|v| v.as_str())
                        .map(str::to_string);
                    let authed_sub = auth_out
                        .get("provider_sub")
                        .and_then(|v| v.as_str())
                        .map(str::to_string);
                    if let Some(acct) = authed_email {
                        match endpoint
                            .call(
                                "adapter_external_op",
                                json!({
                                    "service": "google_drive",
                                    "operation": "ensure_cuprum_folder",
                                    "idempotent": true,
                                    "timeout_secs": 60,
                                    "adapter_payload": {
                                        "account_email": acct,
                                        "account_sub": authed_sub,
                                        "auth_mode": auth_mode,
                                        "environment": env_val,
                                        "folder_name": flag_value(args, "--folder-name").unwrap_or_else(|| "CUPRUM".to_string()),
                                        "verify_write": true,
                                    }
                                }),
                            )
                            .await
                        {
                            Ok(ws) => {
                                if let Some(obj) = auth_out.as_object_mut() {
                                    obj.insert("drive_workspace".to_string(), ws);
                                }
                            }
                            Err(e) => {
                                if let Some(obj) = auth_out.as_object_mut() {
                                    obj.insert(
                                        "drive_workspace_error".to_string(),
                                        json!(e.to_string()),
                                    );
                                }
                            }
                        }
                    }
                }
                Ok(auth_out)
            }
            Some("status") => endpoint
                .call(
                    "auth_status",
                    json!({
                        "environment": flag_value(args, "--env").unwrap_or_else(|| "prod".to_string()),
                    }),
                )
                .await,
            Some("accounts") => endpoint
                .call(
                    "auth_accounts",
                    json!({
                        "environment": flag_value(args, "--env").unwrap_or_else(|| "prod".to_string()),
                    }),
                )
                .await,
            Some("switch") => {
                let target = args
                    .get(1)
                    .ok_or_else(|| CliError::Usage("Usage: cuprum auth switch <email_or_sub>".into()))?;
                endpoint
                    .call(
                        "auth_switch",
                        json!({
                            "account": target,
                            "environment": flag_value(args, "--env").unwrap_or_else(|| "prod".to_string()),
                        }),
                    )
                    .await
            }
            Some("logout") => endpoint
                .call(
                    "auth_logout",
                    json!({
                        "account": flag_value(args, "--account"),
                        "environment": flag_value(args, "--env").unwrap_or_else(|| "prod".to_string()),
                        "revoke_tokens": !has_flag(args, "--keep-tokens"),
                    }),
                )
                .await,
            Some("revoke") => endpoint
                .call(
                    "auth_revoke",
                    json!({
                        "account": flag_value(args, "--account"),
                        "environment": flag_value(args, "--env").unwrap_or_else(|| "prod".to_string()),
                    }),
                )
                .await,
            Some("configure") => {
                let env_name = flag_value(args, "--env").unwrap_or_else(|| "prod".to_string());
                let suffix = format!("_{}", env_name.to_ascii_uppercase());
                let default_oauth_json = std::env::var("CUPRUM_HOME")
                    .ok()
                    .filter(|s| !s.is_empty())
                    .map(|h| std::path::PathBuf::from(h).join("secrets").join("google-oauth-client.json"))
                    .filter(|p| p.is_file())
                    .or_else(|| {
                        let p = std::path::PathBuf::from("/mnt/d/Electronics/secrets/google-oauth-client.json");
                        p.is_file().then_some(p)
                    });
                let client_configured = std::env::var(format!("CUPRUM_GOOGLE_CLIENT_ID{suffix}"))
                    .ok()
                    .filter(|v| !v.is_empty())
                    .or_else(|| std::env::var("CUPRUM_GOOGLE_CLIENT_ID").ok().filter(|v| !v.is_empty()))
                    .or_else(|| {
                        std::env::var(format!("CUPRUM_GOOGLE_OAUTH_CLIENT{suffix}"))
                            .ok()
                            .filter(|v| std::path::Path::new(v).is_file())
                    })
                    .or_else(|| {
                        std::env::var("CUPRUM_GOOGLE_OAUTH_CLIENT")
                            .ok()
                            .filter(|v| std::path::Path::new(v).is_file())
                    })
                    .is_some()
                    || default_oauth_json.is_some();
                let secrets_env_has_picker = std::env::var("XDG_CONFIG_HOME")
                    .ok()
                    .filter(|s| !s.is_empty())
                    .map(std::path::PathBuf::from)
                    .or_else(|| std::env::var("HOME").ok().map(|h| std::path::PathBuf::from(h).join(".config")))
                    .map(|cfg| cfg.join("cuprum").join("secrets.env"))
                    .filter(|p| p.is_file())
                    .and_then(|p| std::fs::read_to_string(p).ok())
                    .is_some_and(|raw| {
                        raw.lines().any(|line| {
                            let l = line.trim().trim_start_matches("export ").trim();
                            l.starts_with("CUPRUM_GOOGLE_PICKER_API_KEY")
                                && l.split_once('=').is_some_and(|(_, v)| !v.trim().is_empty())
                        })
                    });
                let picker_configured = std::env::var(format!("CUPRUM_GOOGLE_PICKER_API_KEY{suffix}"))
                    .ok()
                    .filter(|v| !v.is_empty())
                    .or_else(|| std::env::var("CUPRUM_GOOGLE_PICKER_API_KEY").ok().filter(|v| !v.is_empty()))
                    .is_some()
                    || secrets_env_has_picker;
                Ok(json!({
                    "environment": env_name,
                    "oauth_client_configured": client_configured,
                    "picker_api_key_configured": picker_configured,
                    "oauth_client_path": default_oauth_json,
                    "required_env_vars": [
                        "CUPRUM_GOOGLE_CLIENT_ID",
                        "CUPRUM_GOOGLE_PICKER_API_KEY",
                    ],
                    "note": "Each builder authenticates via `cuprum auth login` with their own Google identity; secrets are stored only in OS-backed credential stores.",
                }))
            }
            _ => Err(CliError::Usage(
                "Usage: cuprum auth <login|status|accounts|switch|logout|revoke|configure>".into(),
            )),
        },
        "drive" => match args.first().map(String::as_str) {
            Some("status") => endpoint.call("google_sync_status", json!({})).await,
            Some("account") => endpoint.call("google_account_status", json!({})).await,
            Some("history") => endpoint.call("google_sync_history", json!({})).await,
            Some("conflicts") => endpoint.call("google_sync_history", json!({ "limit": 100 })).await,
            Some("disconnect") => endpoint
                .call(
                    "google_disconnect",
                    json!({
                        "account_email": flag_value(args, "--account"),
                        "revoke_tokens": true,
                    }),
                )
                .await,
            Some("revoke") => endpoint
                .call(
                    "google_revoke_access",
                    json!({
                        "account_email": flag_value(args, "--account"),
                        "revoke_tokens": true,
                    }),
                )
                .await,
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
                        "timeout_secs": 180,
                        "adapter_payload": {
                            "account_email": flag_value(args, "--email").or_else(|| flag_value(args, "--account")),
                            "auth_mode": flag_value(args, "--mode").unwrap_or_else(|| "oauth2".to_string()),
                            "print_url_only": has_flag(args, "--print-url-only"),
                            "open_browser": !has_flag(args, "--no-browser"),
                            "environment": flag_value(args, "--env").unwrap_or_else(|| "prod".to_string()),
                        }
                    }),
                )
                .await,
            Some("picker") => endpoint
                .call(
                    "adapter_external_op",
                    json!({
                        "service": "google_drive",
                        "operation": "open_picker",
                        "idempotent": false,
                        "timeout_secs": 240,
                        "adapter_payload": {
                            "account_email": flag_value(args, "--account"),
                            "open_browser": !has_flag(args, "--no-browser"),
                            "environment": flag_value(args, "--env").unwrap_or_else(|| "prod".to_string()),
                        }
                    }),
                )
                .await,
            Some("ensure") => endpoint
                .call(
                    "adapter_external_op",
                    json!({
                        "service": "google_drive",
                        "operation": "ensure_cuprum_folder",
                        "idempotent": true,
                        "timeout_secs": 60,
                        "adapter_payload": {
                            "account_email": flag_value(args, "--account").or_else(|| flag_value(args, "--email")),
                            "environment": flag_value(args, "--env").unwrap_or_else(|| "prod".to_string()),
                            "folder_name": flag_value(args, "--name").unwrap_or_else(|| "CUPRUM".to_string()),
                            "verify_write": !has_flag(args, "--no-verify-write"),
                            "sync_projects": has_flag(args, "--sync-projects"),
                            "sync_results": has_flag(args, "--sync-results"),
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
                                "account_email": flag_value(args, "--account"),
                                "allow_public_link": has_flag(args, "--allow-public-link"),
                                "sync_projects": has_flag(args, "--sync-projects"),
                                "sync_results": has_flag(args, "--sync-results"),
                            }
                        }),
                    )
                    .await
            }
            Some("initialize") => {
                let url = args.get(1).ok_or_else(|| CliError::Usage("Missing <folder_url>".into()))?;
                endpoint
                    .call(
                        "adapter_external_op",
                        json!({
                            "service": "google_drive",
                            "operation": "initialize_folder",
                            "idempotent": false,
                            "adapter_payload": {
                                "folder_url": url,
                                "account_email": flag_value(args, "--account"),
                                "verify_write": !has_flag(args, "--no-verify-write"),
                                "allow_public_link": has_flag(args, "--allow-public-link"),
                                "sync_projects": has_flag(args, "--sync-projects"),
                                "sync_results": has_flag(args, "--sync-results"),
                            }
                        }),
                    )
                    .await
            }
            Some("list") => {
                let fid = args.get(1).ok_or_else(|| CliError::Usage("Missing <folder_id>".into()))?;
                endpoint
                    .call(
                        "adapter_external_op",
                        json!({
                            "service": "google_drive",
                            "operation": "list_files",
                            "idempotent": true,
                            "adapter_payload": {
                                "folder_id": fid,
                                "account_email": flag_value(args, "--account"),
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
                                "account_email": flag_value(args, "--account"),
                            }
                        }),
                    )
                    .await
            }
            _ => Err(CliError::Usage("Usage: cuprum drive <status|account|history|auth|ensure|picker|connect|initialize|sync|list|conflicts|resolve-conflict|disconnect|revoke>".into())),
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
            Some("capabilities") => endpoint
                .call(
                    "adapter_external_op",
                    json!({
                        "service": "google_colab",
                        "operation": "discover_capabilities",
                        "idempotent": true,
                        "adapter_payload": {}
                    }),
                )
                .await,
            Some("auth") => endpoint
                .call(
                    "adapter_external_op",
                    json!({
                        "service": "google_colab",
                        "operation": "authenticate",
                        "idempotent": false,
                        "adapter_payload": {
                            "account_email": flag_value(args, "--account"),
                            "session_id": flag_value(args, "--session"),
                            "auth_mode": flag_value(args, "--mode").unwrap_or_else(|| "oauth2".to_string()),
                            "client_oauth_config": flag_value(args, "--client-config"),
                        }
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
                        "adapter_payload": { "account_email": flag_value(args, "--account") }
                    }),
                )
                .await,
            Some("new") => endpoint
                .call(
                    "adapter_external_op",
                    json!({
                        "service": "google_colab",
                        "operation": "create_session",
                        "idempotent": false,
                        "timeout_secs": 120,
                        "adapter_payload": {
                            "account_email": flag_value(args, "--account"),
                            "name": flag_value(args, "--name").or_else(|| args.get(1).cloned().filter(|s| !s.starts_with('-'))),
                            "gpu": flag_value(args, "--gpu"),
                            "tpu": flag_value(args, "--tpu"),
                            "high_mem": has_flag(args, "--high-mem"),
                            "ensure_workspace": !has_flag(args, "--no-workspace"),
                        }
                    }),
                )
                .await,
            Some("ensure-workspace") => endpoint
                .call(
                    "adapter_external_op",
                    json!({
                        "service": "google_colab",
                        "operation": "ensure_workspace",
                        "idempotent": true,
                        "timeout_secs": 90,
                        "adapter_payload": {
                            "account_email": flag_value(args, "--account"),
                            "session_id": flag_value(args, "--session"),
                            "workspace_dir": flag_value(args, "--dir").unwrap_or_else(|| "/content/CUPRUM".to_string()),
                        }
                    }),
                )
                .await,
            Some("exec") => {
                let script = args.get(1).ok_or_else(|| CliError::Usage("Usage: cuprum colab exec <script_path>".into()))?;
                let timeout = flag_value(args, "--timeout").and_then(|s| s.parse::<f64>().ok()).unwrap_or(300.0);
                endpoint
                    .call(
                        "adapter_external_op",
                        json!({
                            "service": "google_colab",
                            "operation": "execute_script",
                            "idempotent": false,
                            "timeout_secs": (timeout as u64).max(60),
                            "adapter_payload": {
                                "account_email": flag_value(args, "--account"),
                                "script_path": script,
                                "session_id": flag_value(args, "--session"),
                                "timeout_seconds": timeout,
                            }
                        }),
                    )
                    .await
            }
            Some("notebook") => {
                let nb = args.get(1).ok_or_else(|| CliError::Usage("Usage: cuprum colab notebook <notebook_path>".into()))?;
                let timeout = flag_value(args, "--timeout").and_then(|s| s.parse::<f64>().ok()).unwrap_or(300.0);
                endpoint
                    .call(
                        "adapter_external_op",
                        json!({
                            "service": "google_colab",
                            "operation": "execute_notebook",
                            "idempotent": false,
                            "timeout_secs": (timeout as u64).max(60),
                            "adapter_payload": {
                                "account_email": flag_value(args, "--account"),
                                "notebook_path": nb,
                                "session_id": flag_value(args, "--session"),
                                "timeout_seconds": timeout,
                            }
                        }),
                    )
                    .await
            }
            Some("upload") => {
                let local = args.get(1).ok_or_else(|| CliError::Usage("Usage: cuprum colab upload <local> <remote> --authorize".into()))?;
                let remote = args.get(2).ok_or_else(|| CliError::Usage("Usage: cuprum colab upload <local> <remote> --authorize".into()))?;
                endpoint
                    .call(
                        "adapter_external_op",
                        json!({
                            "service": "google_colab",
                            "operation": "upload_file",
                            "idempotent": true,
                            "adapter_payload": {
                                "account_email": flag_value(args, "--account"),
                                "local_path": local,
                                "remote_path": remote,
                                "session_id": flag_value(args, "--session"),
                                "user_authorized": has_flag(args, "--authorize"),
                            }
                        }),
                    )
                    .await
            }
            Some("download") => {
                let remote = args.get(1).ok_or_else(|| CliError::Usage("Usage: cuprum colab download <remote> <local>".into()))?;
                let local = args.get(2).ok_or_else(|| CliError::Usage("Usage: cuprum colab download <remote> <local>".into()))?;
                endpoint
                    .call(
                        "adapter_external_op",
                        json!({
                            "service": "google_colab",
                            "operation": "download_file",
                            "idempotent": true,
                            "adapter_payload": {
                                "account_email": flag_value(args, "--account"),
                                "remote_path": remote,
                                "local_path": local,
                                "session_id": flag_value(args, "--session"),
                            }
                        }),
                    )
                    .await
            }
            Some("ls") => endpoint
                .call(
                    "adapter_external_op",
                    json!({
                        "service": "google_colab",
                        "operation": "list_remote_files",
                        "idempotent": true,
                        "adapter_payload": {
                            "account_email": flag_value(args, "--account"),
                            "remote_dir": args.get(1).cloned().filter(|s| !s.starts_with('-')).unwrap_or_else(|| "/content".to_string()),
                            "session_id": flag_value(args, "--session"),
                        }
                    }),
                )
                .await,
            Some("logs") => {
                let out_path = args.get(1).ok_or_else(|| CliError::Usage("Usage: cuprum colab logs <output_path>".into()))?;
                endpoint
                    .call(
                        "adapter_external_op",
                        json!({
                            "service": "google_colab",
                            "operation": "get_job_logs",
                            "idempotent": true,
                            "adapter_payload": {
                                "account_email": flag_value(args, "--account"),
                                "output_path": out_path,
                                "session_id": flag_value(args, "--session"),
                                "lines": flag_value(args, "--lines").and_then(|s| s.parse::<u64>().ok()),
                                "log_type": flag_value(args, "--type"),
                            }
                        }),
                    )
                    .await
            }
            Some("stop") => endpoint
                .call(
                    "adapter_external_op",
                    json!({
                        "service": "google_colab",
                        "operation": "stop_session",
                        "idempotent": true,
                        "adapter_payload": {
                            "account_email": flag_value(args, "--account"),
                            "session_id": flag_value(args, "--session").or_else(|| args.get(1).cloned().filter(|s| !s.starts_with('-'))),
                        }
                    }),
                )
                .await,
            _ => Err(CliError::Usage("Usage: cuprum colab <detect|capabilities|auth|sessions|new|ensure-workspace|exec|notebook|upload|download|ls|logs|stop>".into())),
        },
        "register" => endpoint.call("registration_status", json!({})).await,
        "registration" => match args.first().map(String::as_str) {
            None | Some("status") => endpoint.call("registration_status", json!({})).await,
            Some("repair") => endpoint.call("registration_repair", json!({})).await,
            Some("sync") => endpoint
                .call(
                    "registration_sync_drive",
                    json!({
                        "environment": flag_value(args, "--env").unwrap_or_else(|| "prod".to_string()),
                    }),
                )
                .await,
            _ => Err(CliError::Usage("Usage: cuprum registration <status|repair|sync [--env prod]>".into())),
        },
        "profile" => match args.first().map(String::as_str) {
            None | Some("show") => endpoint.call("profile_show", json!({})).await,
            Some("edit") => {
                let mut payload = serde_json::Map::new();
                if let Some(v) = flag_value(args, "--full-name") {
                    payload.insert("full_name".to_string(), json!(v));
                }
                if let Some(v) = flag_value(args, "--username") {
                    payload.insert("username".to_string(), json!(v));
                }
                if let Some(v) = flag_value(args, "--email") {
                    payload.insert("email".to_string(), json!(v));
                }
                if has_flag(args, "--clear-dob") {
                    payload.insert("date_of_birth".to_string(), serde_json::Value::Null);
                } else if let Some(v) = flag_value(args, "--dob") {
                    payload.insert("date_of_birth".to_string(), json!(v));
                }
                if let Some(v) = flag_value(args, "--logo") {
                    payload.insert("logo_file_path".to_string(), json!(v));
                }
                if let Some(v) = flag_value(args, "--folder-url") {
                    payload.insert("folder_url".to_string(), json!(v));
                }
                if let Some(v) = flag_value(args, "--folder-name") {
                    payload.insert("folder_name".to_string(), json!(v));
                }
                if let Some(v) = flag_value(args, "--oauth-client-id") {
                    payload.insert("oauth_client_id".to_string(), json!(v));
                }
                if let Some(v) = flag_value(args, "--picker-project-number") {
                    payload.insert("picker_project_number".to_string(), json!(v));
                }
                if let Some(v) = flag_value(args, "--sync-dob") {
                    payload.insert("synchronize_date_of_birth".to_string(), json!(v == "true" || v == "1"));
                }
                if let Some(v) = flag_value(args, "--sync-logo") {
                    payload.insert("synchronize_profile_logo".to_string(), json!(v == "true" || v == "1"));
                }
                if let Some(v) = flag_value(args, "--drive-sync") {
                    payload.insert("drive_synchronization".to_string(), json!(v == "true" || v == "1"));
                }
                if flag_value(args, "--theme").is_some() || flag_value(args, "--accent").is_some() {
                    payload.insert(
                        "appearance".to_string(),
                        json!({
                            "theme": flag_value(args, "--theme").unwrap_or_else(|| "dark-technical".to_string()),
                            "accent": flag_value(args, "--accent").unwrap_or_else(|| "copper".to_string()),
                        }),
                    );
                }
                endpoint
                    .call("profile_edit", serde_json::Value::Object(payload))
                    .await
            }
            Some("delete") => endpoint
                .call(
                    "profile_delete",
                    json!({ "confirm": has_flag(args, "--yes") || has_flag(args, "--confirm") }),
                )
                .await,
            _ => Err(CliError::Usage(
                "Usage: cuprum profile <show|edit [--full-name ... --username ... --email ... --dob YYYY-MM-DD|--clear-dob --logo <path> --folder-url <url> --sync-dob true|false --sync-logo true|false --drive-sync true|false]|delete --yes>".into(),
            )),
        },
        "credentials" => match args.first().map(String::as_str) {
            None | Some("status") => endpoint.call("credentials_status", json!({})).await,
            Some("rotate-key") => endpoint.call("credentials_rotate_key", json!({})).await,
            Some("export-recovery") => {
                let passphrase = flag_value(args, "--passphrase")
                    .ok_or_else(|| CliError::Usage("Missing --passphrase for export-recovery".into()))?;
                endpoint
                    .call(
                        "credentials_export_recovery",
                        json!({
                            "passphrase": passphrase,
                            "output_path": flag_value(args, "--out"),
                        }),
                    )
                    .await
            }
            Some("import-recovery") => {
                let passphrase = flag_value(args, "--passphrase")
                    .ok_or_else(|| CliError::Usage("Missing --passphrase for import-recovery".into()))?;
                let bundle_path = flag_value(args, "--bundle")
                    .ok_or_else(|| CliError::Usage("Missing --bundle <path> for import-recovery".into()))?;
                endpoint
                    .call(
                        "credentials_import_recovery",
                        json!({
                            "passphrase": passphrase,
                            "bundle_path": bundle_path,
                        }),
                    )
                    .await
            }
            _ => Err(CliError::Usage(
                "Usage: cuprum credentials <status|rotate-key|export-recovery --passphrase ... [--out <path>]|import-recovery --bundle <path> --passphrase ...>".into(),
            )),
        },
        "release" => match args.first().map(String::as_str) {
            Some("verify") => {
                let sub_args = &args[1..];
                let manifest_path = flag_value(sub_args, "--manifest")
                    .ok_or_else(|| CliError::Usage("Missing --manifest <path>".into()))?;
                let artifact_path = flag_value(sub_args, "--artifact")
                    .ok_or_else(|| CliError::Usage("Missing --artifact <path>".into()))?;
                let target_arch = flag_value(sub_args, "--arch")
                    .ok_or_else(|| CliError::Usage("Missing --arch <amd64|arm64>".into()))?;
                let opts = crate::release_verify::ReleaseVerifyOptions {
                    manifest_path: PathBuf::from(manifest_path),
                    signature_path: flag_value(sub_args, "--signature").map(PathBuf::from),
                    artifact_path: PathBuf::from(artifact_path),
                    target_arch,
                    cert_path: flag_value(sub_args, "--cert").map(PathBuf::from),
                    expected_version: flag_value(sub_args, "--version"),
                    expected_identity_regex: flag_value(sub_args, "--expected-identity")
                        .unwrap_or_else(|| {
                            crate::release_verify::DEFAULT_EXPECTED_IDENTITY_REGEX.to_string()
                        }),
                    expected_oidc_issuer: flag_value(sub_args, "--expected-oidc-issuer")
                        .unwrap_or_else(|| {
                            crate::release_verify::DEFAULT_EXPECTED_OIDC_ISSUER.to_string()
                        }),
                    cosign_bundle_path: flag_value(sub_args, "--cosign-bundle").map(PathBuf::from),
                    require_provenance: has_flag(sub_args, "--require-provenance"),
                    allow_unsigned_dev: has_flag(sub_args, "--allow-unsigned-dev"),
                };
                let res = crate::release_verify::verify_release(&opts).map_err(|e| CliError::Rpc {
                    code: "RELEASE_VERIFICATION_FAILED".to_string(),
                    message: e.to_string(),
                })?;
                Ok(serde_json::to_value(res)?)
            }
            _ => Err(CliError::Usage(
                "Usage: cuprum release verify --manifest <path> [--signature <path>] --artifact <path> --arch <amd64|arm64> [--cert <pem>] [--version <ver>] [--cosign-bundle <path>] [--require-provenance] [--allow-unsigned-dev]".into(),
            )),
        },
        "schema" => match args.first().map(String::as_str) {
            Some("status") => match endpoint.call("schema_status", json!({})).await {
                Ok(v) => Ok(v),
                Err(CliError::IpcConnection(_)) => {
                    let repo = resolve_repo_root_for_cli();
                    cuprum_core::inspect_repo_schema_status(&repo).map_err(|e| CliError::Rpc {
                        code: "SCHEMA_STATUS_FAILED".to_string(),
                        message: e.to_string(),
                    })
                }
                Err(e) => Err(e),
            },
            Some("sync") => {
                let check_only = has_flag(args, "--check");
                match endpoint
                    .call("schema_sync", json!({ "check_only": check_only }))
                    .await
                {
                    Ok(v) => Ok(v),
                    Err(CliError::IpcConnection(_)) => {
                        let repo = resolve_repo_root_for_cli();
                        cuprum_core::run_repo_schema_sync(&repo, check_only).map_err(|e| {
                            CliError::Rpc {
                                code: "SCHEMA_SYNC_FAILED".to_string(),
                                message: e.to_string(),
                            }
                        })
                    }
                    Err(e) => Err(e),
                }
            }
            _ => Err(CliError::Usage(
                "Usage: cuprum schema <status|sync [--check]>".into(),
            )),
        },
        "admin" => handle_admin_cli(args),
        "cache" => handle_cache_cli(args),
        "circuit" => handle_circuit_cli(args),
        "monitor" => {
            let interval_ms = flag_value(args, "--interval-ms")
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(1000);
            let iterations = if has_flag(args, "--once") {
                Some(1)
            } else {
                flag_value(args, "--iterations").and_then(|s| s.parse::<u64>().ok())
            };
            let json_mode = has_flag(args, "--json");
            monitor::run_live_monitor(interval_ms, iterations, json_mode).map_err(|e| {
                CliError::Rpc {
                    code: "MONITOR_FAILED".to_string(),
                    message: e,
                }
            })?;
            Ok(json!({ "status": "monitor_stopped" }))
        }
        other => Err(CliError::Usage(format!("Unknown command `{other}`\n\n{}", usage_text()))),
    }
}

fn admin_http_call(
    base_url: &str,
    method: &str,
    path_and_query: &str,
    token: &str,
    body_json: Option<&str>,
) -> Result<Value, CliError> {
    use std::io::{Read, Write};
    use std::net::TcpStream;
    let trimmed = base_url.trim().trim_end_matches('/');
    let host_port = trimmed.strip_prefix("http://").ok_or_else(|| {
        CliError::Usage("Only loopback http:// Admin Panel URLs are supported".into())
    })?;
    let host = host_port.split(':').next().unwrap_or("");
    if !matches!(host, "127.0.0.1" | "localhost") {
        return Err(CliError::Usage(format!(
            "Refusing non-loopback Admin Panel host `{host}` (must be 127.0.0.1 or localhost)"
        )));
    }
    let mut stream = TcpStream::connect(host_port).map_err(|e| {
        CliError::IpcConnection(format!("Admin Panel unreachable at {trimmed}: {e}"))
    })?;
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(std::time::Duration::from_secs(5)));
    let body = body_json.unwrap_or("");
    let req = format!(
        "{method} {path_and_query} HTTP/1.1\r\nHost: {host_port}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream
        .write_all(req.as_bytes())
        .map_err(|e| CliError::IpcConnection(format!("Admin Panel write failed: {e}")))?;
    let mut raw = String::new();
    stream
        .read_to_string(&mut raw)
        .map_err(|e| CliError::IpcConnection(format!("Admin Panel read failed: {e}")))?;
    let (head, resp_body) = raw.split_once("\r\n\r\n").unwrap_or((&raw, ""));
    let status_code = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);
    let parsed: Value = serde_json::from_str(resp_body.trim())
        .unwrap_or_else(|_| json!({ "raw": resp_body.trim() }));
    if status_code >= 400 || status_code == 0 {
        return Err(CliError::Rpc {
            code: format!("ADMIN_HTTP_{status_code}"),
            message: parsed.to_string(),
        });
    }
    Ok(parsed)
}

fn load_admin_token(args: &[String]) -> Result<String, CliError> {
    if let Some(p) = flag_value(args, "--token-file") {
        let tok = std::fs::read_to_string(&p)
            .map_err(|e| CliError::Usage(format!("failed to read --token-file `{p}`: {e}")))?;
        let trimmed = tok.trim().to_string();
        if !trimmed.is_empty() {
            return Ok(trimmed);
        }
    }
    if let Ok(env_tok) = std::env::var("CUPRUM_ADMIN_TOKEN") {
        let trimmed = env_tok.trim().to_string();
        if !trimmed.is_empty() {
            return Ok(trimmed);
        }
    }
    Err(CliError::Usage(
        "Admin Panel token required via --token-file <path> or CUPRUM_ADMIN_TOKEN".into(),
    ))
}

fn handle_admin_cli(args: &[String]) -> Result<Value, CliError> {
    let base_url = flag_value(args, "--url")
        .or_else(|| std::env::var("CUPRUM_ADMIN_URL").ok())
        .unwrap_or_else(|| "http://127.0.0.1:8444".to_string());
    match args.first().map(String::as_str) {
        Some("list") => {
            let tok = load_admin_token(args)?;
            let mut qs = Vec::new();
            if let Some(s) = flag_value(args, "--status") {
                qs.push(format!("status={s}"));
            }
            if let Some(src) = flag_value(args, "--source") {
                qs.push(format!("source={src}"));
            }
            let path = if qs.is_empty() {
                "/api/admin/requests".to_string()
            } else {
                format!("/api/admin/requests?{}", qs.join("&"))
            };
            admin_http_call(&base_url, "GET", &path, &tok, None)
        }
        Some("submit") => {
            let tok = load_admin_token(args)?;
            let tool_id = flag_value(args, "--tool")
                .ok_or_else(|| CliError::Usage("Missing --tool <tool_id>".into()))?;
            let action = flag_value(args, "--action").unwrap_or_else(|| "simulate".to_string());
            let requester =
                flag_value(args, "--requester").unwrap_or_else(|| "cuprum-cli".to_string());
            let source = flag_value(args, "--source").unwrap_or_else(|| "client".to_string());
            let project_id = flag_value(args, "--project");
            let reason = flag_value(args, "--reason");
            let resources_json =
                flag_value(args, "--resources-json").unwrap_or_else(|| "{}".to_string());
            let body = serde_json::to_string(&json!({
                "source": source,
                "requester": requester,
                "project_id": project_id,
                "tool_id": tool_id,
                "action": action,
                "requested_resources_json": resources_json,
                "reason": reason,
            }))
            .map_err(|e| CliError::Usage(e.to_string()))?;
            admin_http_call(&base_url, "POST", "/api/admin/requests", &tok, Some(&body))
        }
        Some("approve") | Some("reject") => {
            let verb = args[0].as_str();
            let req_id = args
                .get(1)
                .ok_or_else(|| CliError::Usage(format!("Usage: cuprum admin {verb} <request_id> [--by <actor>] [--reason <text>] [--token-file <path>]")))?;
            let tok = load_admin_token(args)?;
            let by = flag_value(args, "--by").unwrap_or_else(|| "admin".to_string());
            let reason = flag_value(args, "--reason");
            let body = serde_json::to_string(&json!({ "decided_by": by, "reason": reason }))
                .map_err(|e| CliError::Usage(e.to_string()))?;
            admin_http_call(
                &base_url,
                "POST",
                &format!("/api/admin/requests/{req_id}/{verb}"),
                &tok,
                Some(&body),
            )
        }
        _ => Err(CliError::Usage(
            "Usage: cuprum admin <list [--status <s>] [--source <src>]|submit --tool <id> [--action <a>] [--project <p>] [--reason <r>]|approve <id>|reject <id>> [--url <http://127.0.0.1:8444>] [--token-file <path>]".into(),
        )),
    }
}

fn handle_cache_cli(args: &[String]) -> Result<Value, CliError> {
    use storage_manager::cache::{
        build_namespaced_key, build_scoped_key, CacheNamespace, NamespacedRedisCache,
        RedisCacheConfig,
    };
    match args.first().map(String::as_str) {
        Some("namespaces") => Ok(json!({
            "redis_default": "127.0.0.1:6379",
            "circuit_owned_prefix": "circuit:awareness:{project_id}:*",
            "cuprum_namespaces": {
                "tool": "cuprum:tool:{tool_id}:{key}",
                "sim": "cuprum:sim:{sha256}",
                "agent": "cuprum:agent:{run_id}:{key}",
                "circuit": "cuprum:circuit:{project_id}:{key}",
                "admin": "cuprum:admin:{request_id}",
            },
            "binary_artifacts_policy": "ContentAddressedCache (SHA-256 disk store with LRU eviction; never stored in Redis)",
        })),
        Some("key") => {
            let ns_raw = args.get(1).ok_or_else(|| {
                CliError::Usage("Usage: cuprum cache key <tool|sim|agent|circuit|admin> <scope_or_id> [key]".into())
            })?;
            let scope = args.get(2).ok_or_else(|| {
                CliError::Usage("Missing <scope_or_id>".into())
            })?;
            let ns = match ns_raw.to_ascii_lowercase().as_str() {
                "tool" => CacheNamespace::Tool,
                "sim" => CacheNamespace::Sim,
                "agent" => CacheNamespace::Agent,
                "circuit" => CacheNamespace::Circuit,
                "admin" => CacheNamespace::Admin,
                other => {
                    return Err(CliError::Usage(format!(
                        "Unknown cache namespace `{other}` (expected tool|sim|agent|circuit|admin)"
                    )));
                }
            };
            let built = if let Some(k) = args.get(3) {
                build_namespaced_key(ns, scope, k)
            } else {
                build_scoped_key(ns, scope)
            }
            .map_err(|e| CliError::Usage(e.to_string()))?;
            Ok(json!({ "namespace": ns.as_str(), "key": built }))
        }
        Some("health") => {
            let host = flag_value(args, "--host").unwrap_or_else(|| "127.0.0.1".to_string());
            let port = flag_value(args, "--port")
                .and_then(|p| p.parse::<u16>().ok())
                .unwrap_or(6379);
            let cache = NamespacedRedisCache::new(RedisCacheConfig {
                enabled: true,
                host: host.clone(),
                port,
                ..RedisCacheConfig::default()
            })
            .map_err(|e| CliError::Usage(e.to_string()))?;
            let h = cache.health();
            Ok(json!({
                "host": host,
                "port": port,
                "enabled": h.enabled,
                "available": h.available,
                "mode": h.mode,
                "loopback_only": h.loopback_only,
            }))
        }
        _ => Err(CliError::Usage(
            "Usage: cuprum cache <namespaces|key <tool|sim|agent|circuit|admin> <scope_or_id> [key]|health [--host 127.0.0.1] [--port 6379]>".into(),
        )),
    }
}

fn handle_circuit_cli(args: &[String]) -> Result<Value, CliError> {
    match args.first().map(String::as_str) {
        Some("status") | Some("bridge") => Ok(json!({
            "integration": "callmetechnophile/circuit <-> callmetechnophile/cuprum",
            "adapter_path": "adapters/circuit/circuit_bridge.py",
            "mcp_server_binary": "cuprum_mcp --db <sqlite> --cluster-id <uuid> --client-id <uuid> [--registry <json>]",
            "mcp_read_tools": [
                "list_clusters",
                "list_nodes",
                "get_node_resources",
                "get_cluster_capacity",
                "list_queues",
                "list_jobs",
                "get_job_status",
                "get_job_allocation",
                "get_resource_utilization",
                "search_engineering_tools",
                "get_execution_provenance"
            ],
            "mcp_mutation_tools": ["submit_workload", "cancel_workload"],
            "admin_api": {
                "list": "GET /api/admin/requests",
                "create": "POST /api/admin/requests (requester, tool_id, action, requested_resources_json, source, project_id, reason)",
                "approve": "POST /api/admin/requests/{id}/approve",
                "reject": "POST /api/admin/requests/{id}/reject"
            },
            "metrics_endpoint": "GET http://127.0.0.1:9108/metrics",
            "nats_subjects": [
                "cuprum.tools.{tool_id}.{event}",
                "cuprum.jobs.{state}",
                "cuprum.circuit.{project_id}.{event}",
                "cuprum.admin.requests.{state}"
            ],
            "redis_namespaces": {
                "cuprum": "cuprum:{tool|sim|agent|circuit|admin}:*",
                "circuit_untouched": "circuit:awareness:{project_id}:*"
            },
            "cli_helpers": [
                "cuprum tool connect <tool_id> [--purpose <text>]",
                "cuprum tool manifest [--category <id>]",
                "cuprum admin list|submit|approve|reject",
                "cuprum cache namespaces|key|health"
            ]
        })),
        _ => Err(CliError::Usage(
            "Usage: cuprum circuit <status|bridge>".into(),
        )),
    }
}

fn tool_descriptor_value(category_id: &str, tool: &Value, task_purpose: Option<&str>) -> Value {
    let tid = tool.get("tool_id").and_then(Value::as_str).unwrap_or("");
    let name = tool.get("name").and_then(Value::as_str).unwrap_or(tid);
    let subcategory = tool
        .get("subcategory")
        .and_then(Value::as_str)
        .unwrap_or("");
    let canonical_purpose = tool.get("purpose").and_then(Value::as_str).unwrap_or("");
    let version = tool
        .get("version")
        .and_then(|v| v.get("latest_stable"))
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let verification_status = tool
        .get("version")
        .and_then(|v| v.get("verification_status"))
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let package_source = tool
        .get("sources")
        .and_then(|s| s.get("package_source"))
        .and_then(Value::as_str)
        .unwrap_or("");

    json!({
        "tool_id": tid,
        "name": name,
        "category_id": category_id,
        "subcategory": subcategory,
        "purpose": canonical_purpose,
        "task_purpose": task_purpose.unwrap_or(canonical_purpose),
        "version": version,
        "verification_status": verification_status,
        "package_source": package_source,
        "mcp_binding": {
            "discovery_tool": "search_engineering_tools",
            "execution_tool": "submit_workload",
            "provenance_tool": "get_execution_provenance",
            "requires_approval_id": true,
            "requires_idempotency_key": true,
        },
        "redis_namespaces": {
            "tool_cache": format!("cuprum:tool:{tid}:*"),
            "sim_cache": "cuprum:sim:<sha256>",
            "agent_state": "cuprum:agent:<run_id>:*",
            "circuit_handoff": "cuprum:circuit:<project_id>:*",
        },
        "nats_subject": format!("cuprum.tools.{tid}.<event>"),
        "admin_request_endpoint": "POST /api/admin/requests",
        "cli_commands": {
            "inspect": format!("cuprum library inspect {tid}"),
            "status": format!("cuprum tool status {tid}"),
            "connect": format!("cuprum tool connect {tid}"),
            "install": format!("cuprum tool install {tid} --execute"),
            "update": format!("cuprum tool update {tid} --execute"),
            "uninstall": format!("cuprum tool uninstall {tid} --execute"),
        }
    })
}

pub fn build_tool_connection_descriptor(
    registry_path: &std::path::Path,
    tool_id: &str,
    task_purpose: Option<&str>,
) -> Result<Value, CliError> {
    let raw = std::fs::read_to_string(registry_path).map_err(|e| {
        CliError::Usage(format!(
            "failed to read tool registry `{}`: {e}",
            registry_path.display()
        ))
    })?;
    let parsed: Value = serde_json::from_str(&raw)
        .map_err(|e| CliError::Usage(format!("invalid registry JSON: {e}")))?;
    let target = tool_id.trim();
    if let Some(cats) = parsed.get("categories").and_then(Value::as_array) {
        for cat in cats {
            let cid = cat.get("category_id").and_then(Value::as_str).unwrap_or("");
            if let Some(tools) = cat.get("tools").and_then(Value::as_array) {
                for tool in tools {
                    if tool.get("tool_id").and_then(Value::as_str) == Some(target) {
                        return Ok(tool_descriptor_value(cid, tool, task_purpose));
                    }
                }
            }
        }
    }
    Err(CliError::Usage(format!(
        "tool `{target}` not found in registry `{}`",
        registry_path.display()
    )))
}

pub fn build_tool_connection_manifest(
    registry_path: &std::path::Path,
    category_filter: Option<&str>,
) -> Result<Value, CliError> {
    let raw = std::fs::read_to_string(registry_path).map_err(|e| {
        CliError::Usage(format!(
            "failed to read tool registry `{}`: {e}",
            registry_path.display()
        ))
    })?;
    let parsed: Value = serde_json::from_str(&raw)
        .map_err(|e| CliError::Usage(format!("invalid registry JSON: {e}")))?;
    let mut entries = Vec::new();
    if let Some(cats) = parsed.get("categories").and_then(Value::as_array) {
        for cat in cats {
            let cid = cat.get("category_id").and_then(Value::as_str).unwrap_or("");
            if let Some(filter) = category_filter {
                if cid != filter.trim() {
                    continue;
                }
            }
            if let Some(tools) = cat.get("tools").and_then(Value::as_array) {
                for tool in tools {
                    entries.push(tool_descriptor_value(cid, tool, None));
                }
            }
        }
    }
    Ok(json!({
        "registry_version": parsed.get("registry_version").and_then(Value::as_str).unwrap_or("unknown"),
        "category_filter": category_filter,
        "tool_count": entries.len(),
        "tools": entries,
    }))
}

pub fn resolve_repo_root_for_cli() -> PathBuf {
    if let Ok(explicit) = std::env::var("CUPRUM_REPO_ROOT") {
        let p = PathBuf::from(explicit);
        if p.join("registry/data/electronics-tools.json").exists() {
            return p;
        }
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    if cwd.join("registry/data/electronics-tools.json").exists() {
        return cwd;
    }
    let ws = cuprum_core::WorkspaceLayoutConfig::discover_default().workspace_root;
    if ws.join("registry/data/electronics-tools.json").exists() {
        return ws;
    }
    cwd
}

pub fn is_local_profile_registered() -> bool {
    let paths = cuprum_core::admin_config::AdminStoragePaths::discover_default();
    cuprum_core::admin_config::load_admin_config(&paths)
        .map(|c| c.registration.completed)
        .unwrap_or(false)
}

pub async fn run_local_registration_flow(
    open_browser: bool,
    port: Option<u16>,
    env_name: &str,
) -> Result<serde_json::Value, CliError> {
    let ws_root = std::env::var("CUPRUM_WORKSPACE_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|_| cuprum_core::WorkspaceLayoutConfig::discover_default().workspace_root);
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
    let engine = cuprum_core::CuprumEngine::open(
        &manifest_path,
        db_path.as_deref(),
        storage_manager::StorageUsage::default(),
    )
    .map_err(|e| CliError::Rpc {
        code: "ENGINE_OPEN_FAILED".to_string(),
        message: e.to_string(),
    })?;
    let engine = std::sync::Arc::new(tokio::sync::Mutex::new(engine));
    let mut cfg = registration_server::RegistrationServerConfig {
        open_browser,
        environment: env_name.to_string(),
        ..Default::default()
    };
    if let Some(p) = port {
        cfg.port = p;
    }
    let outcome = registration_server::run_registration_server(
        std::sync::Arc::clone(&engine),
        cfg,
        std::sync::Arc::new(registration_server::SubprocessRegistrationExternalOps),
    )
    .await
    .map_err(|e| CliError::Rpc {
        code: "REGISTRATION_FAILED".to_string(),
        message: e.to_string(),
    })?;

    match outcome {
        registration_server::RegistrationOutcome::Completed(saved) => Ok(json!({
            "registered": true,
            "sync_status": saved.storage.sync_status,
            "profile": cuprum_core::admin_config::redact_admin_config_for_display(&saved),
        })),
        registration_server::RegistrationOutcome::SavedPendingSync(saved) => Ok(json!({
            "registered": true,
            "sync_status": saved.storage.sync_status,
            "profile": cuprum_core::admin_config::redact_admin_config_for_display(&saved),
        })),
        registration_server::RegistrationOutcome::Cancelled => Ok(json!({
            "registered": false,
            "cancelled": true,
        })),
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
        assert!(st["tools_loaded"].as_u64().unwrap_or(0) >= 137);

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
        assert_eq!(lib_list["total"].as_u64(), Some(137));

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

    #[tokio::test]
    async fn rust_cli_executes_profile_config_repair_and_credentials_commands() {
        let tmp = std::env::temp_dir().join(format!("cuprum-cli-admin-{}", Uuid::new_v4()));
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
        let admin_paths =
            cuprum_core::admin_config::AdminStoragePaths::from_base_dir(tmp.join("admin"));
        let key_store = security_manager::MasterKeyStore::open(
            tmp.join("keys"),
            security_manager::current_os_user_id(),
            security_manager::KeystorePolicy::InMemoryTest,
        );
        let mut engine_val =
            CuprumEngine::open(&reg_path, Some(&db_path), StorageUsage::default()).unwrap();
        engine_val.set_admin_storage(admin_paths.clone(), key_store.clone());

        let picker_enc = key_store
            .encrypt_field("picker_api_key", b"AIzaSyCliTestPickerKey123456")
            .unwrap();
        let cfg = cuprum_core::admin_config::AdminConfig {
            schema_version: cuprum_core::admin_config::ADMIN_SCHEMA_VERSION.to_string(),
            application: cuprum_core::admin_config::AdminApplicationMeta::default(),
            profile: cuprum_core::admin_config::AdminProfile {
                user_id: Uuid::new_v4().to_string(),
                full_name: "Grace Hopper".to_string(),
                username: "ghopper".to_string(),
                email: "grace@example.com".to_string(),
                date_of_birth: Some("1985-12-09".to_string()),
                profile_logo: None,
            },
            appearance: Some(cuprum_core::admin_config::AdminAppearance::default()),
            authentication: cuprum_core::admin_config::AdminAuthentication {
                provider: "google".to_string(),
                provider_subject: "google-sub-cli-1".to_string(),
                account_email: "grace@example.com".to_string(),
                authentication_status: "verified".to_string(),
            },
            google: cuprum_core::admin_config::AdminGoogleConfig {
                oauth_client_id:
                    "783686068776-dm0a078ennducrkpop645hlbu30pijp9.apps.googleusercontent.com"
                        .to_string(),
                drive_api_enabled: true,
                picker_api_enabled: true,
                picker_project_number: Some("783686068776".to_string()),
                picker_api_key_reference: picker_enc.key_reference.clone(),
                encrypted_picker_api_key: Some(picker_enc),
                encrypted_google_api_key: None,
                drive_folder: cuprum_core::admin_config::AdminDriveFolder {
                    folder_id: "1FolderCliAdmin01".to_string(),
                    folder_name: "Cuprum".to_string(),
                    folder_url: "https://drive.google.com/drive/folders/1FolderCliAdmin01"
                        .to_string(),
                    permissions: None,
                },
            },
            third_party_credentials: std::collections::BTreeMap::new(),
            storage: cuprum_core::admin_config::AdminStorageSection {
                local_configuration: true,
                local_config_path: Some(admin_paths.config_path.display().to_string()),
                drive_synchronization: true,
                synchronize_date_of_birth: false,
                synchronize_profile_logo: false,
                sync_status: "pending".to_string(),
                last_sync_at: None,
                drive_file_id: None,
                drive_file_sha256: None,
                last_sync_error: None,
            },
            registration: cuprum_core::admin_config::AdminRegistrationMeta {
                completed: true,
                created_at: "2026-12-14T12:00:00Z".to_string(),
                last_updated: "2026-12-14T12:00:00Z".to_string(),
            },
        };
        engine_val.save_admin_registration(cfg).unwrap();

        let engine = Arc::new(Mutex::new(engine_val));
        let (tx, rx) = tokio::sync::watch::channel(false);
        let endpoint = {
            let sock = tmp.join("cuprum.sock");
            let sock_clone = sock.clone();
            let eng_clone = Arc::clone(&engine);
            tokio::spawn(async move {
                let _ = ipc_server::serve_unix_socket(&sock_clone, eng_clone, rx).await;
            });
            tokio::time::sleep(std::time::Duration::from_millis(80)).await;
            ClientEndpoint::UnixSocket(sock)
        };

        let prof = run_cli(&["profile".into()], Some(endpoint.clone()))
            .await
            .unwrap();
        assert_eq!(prof["profile"]["profile"]["username"], "ghopper");
        assert!(!serde_json::to_string(&prof)
            .unwrap()
            .contains("AIzaSyCliTestPickerKey"));

        let cshow = run_cli(&["config".into(), "show".into()], Some(endpoint.clone()))
            .await
            .unwrap();
        assert_eq!(cshow["registration"]["registered"], true);

        let cval = run_cli(
            &["config".into(), "validate".into()],
            Some(endpoint.clone()),
        )
        .await
        .unwrap();
        assert_eq!(cval["valid"], true);

        let cred = run_cli(
            &["credentials".into(), "status".into()],
            Some(endpoint.clone()),
        )
        .await
        .unwrap();
        assert_eq!(cred["picker_api_key_configured"], true);

        let rot = run_cli(
            &["credentials".into(), "rotate-key".into()],
            Some(endpoint.clone()),
        )
        .await
        .unwrap();
        assert_eq!(rot["rotated"], true);

        std::fs::write(&admin_paths.config_path, b"corrupt-cli").unwrap();
        let rep = run_cli(
            &["registration".into(), "repair".into()],
            Some(endpoint.clone()),
        )
        .await
        .unwrap();
        assert_eq!(rep["repaired"], true);

        let edited = run_cli(
            &[
                "profile".into(),
                "edit".into(),
                "--full-name".into(),
                "Rear Admiral Hopper".into(),
            ],
            Some(endpoint.clone()),
        )
        .await
        .unwrap();
        assert_eq!(
            edited["profile"]["profile"]["full_name"],
            "Rear Admiral Hopper"
        );

        let _ = tx.send(true);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn interactive_ovito_edition_selector_handles_pro_decline_links_and_basic_fallback() {
        let editions = vec![
            json!({
                "id": "basic",
                "label": "OVITO Basic",
                "license": "MIT",
                "requires_license": false,
                "is_default": true
            }),
            json!({
                "id": "pro",
                "label": "OVITO Pro",
                "license": "Proprietary (OVITO Pro Commercial License)",
                "requires_license": true,
                "is_default": false,
                "license_prompt": "Do you own an active OVITO Pro commercial license?",
                "denied_message": "OVITO Pro requires a license.",
                "sales_url": "https://www.ovito.org/sales/",
                "faq_url": "https://www.ovito.org/faqs/"
            }),
        ];

        // Select Pro (2), decline license (n), return to selector and press Enter for Basic default
        let mut input = std::io::Cursor::new(b"2\nn\n\n".to_vec());
        let mut out = Vec::new();
        let (picked, lic) =
            resolve_interactive_edition_choice("OVITO", &editions, &mut input, &mut out).unwrap();
        let out_str = String::from_utf8_lossy(&out);
        assert_eq!(picked, "basic");
        assert!(!lic);
        assert!(out_str.contains("https://www.ovito.org/sales/"));
        assert!(out_str.contains("https://www.ovito.org/faqs/"));
        assert!(out_str.contains("Returning to edition selector"));

        // Select Pro (2), confirm license (y)
        let mut input2 = std::io::Cursor::new(b"2\ny\n".to_vec());
        let mut out2 = Vec::new();
        let (picked2, lic2) =
            resolve_interactive_edition_choice("OVITO", &editions, &mut input2, &mut out2).unwrap();
        assert_eq!(picked2, "pro");
        assert!(lic2);
    }

    #[test]
    fn batch_update_confirmation_prompt_summarizes_eligible_and_skipped() {
        let plan = json!({
            "plan": {
                "eligible_updates": [
                    { "tool_id": "ovito", "installed_version": "3.17.2", "available_version": "3.18.0", "installed_edition": "pro" }
                ],
                "excluded_or_ineligible": [
                    { "tool_id": "saleae_logic", "reasons": ["Proprietary vendor download required"] }
                ]
            }
        });
        let mut out_no = Vec::new();
        let confirmed_no = prompt_batch_update_confirmation(
            &plan,
            &mut std::io::Cursor::new(b"n\n".to_vec()),
            &mut out_no,
        )
        .unwrap();
        assert!(!confirmed_no);
        let msg = String::from_utf8_lossy(&out_no);
        assert!(msg.contains("ovito: 3.17.2 -> 3.18.0 [edition: pro]"));
        assert!(msg.contains("SKIP saleae_logic"));

        let mut out_yes = Vec::new();
        let confirmed_yes = prompt_batch_update_confirmation(
            &plan,
            &mut std::io::Cursor::new(b"y\n".to_vec()),
            &mut out_yes,
        )
        .unwrap();
        assert!(confirmed_yes);
    }

    #[tokio::test]
    async fn p1_6_p1_7_cli_jobs_submit_queue_inspect_logs_and_cancel_over_ipc() {
        let tmp = std::env::temp_dir().join(format!("cuprum-cli-jobs-{}", Uuid::new_v4()));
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

        let engine_val =
            CuprumEngine::open(&reg_path, Some(&db_path), StorageUsage::default()).unwrap();
        let engine = Arc::new(Mutex::new(engine_val));
        let (tx, rx) = tokio::sync::watch::channel(false);
        let sock = tmp.join("jobs.sock");
        let sock_srv = sock.clone();
        let eng_srv = Arc::clone(&engine);
        let srv_handle = tokio::spawn(async move {
            let _ = ipc_server::serve_unix_socket_with_shutdown(&sock_srv, eng_srv, rx, None).await;
        });
        for _ in 0..40 {
            if sock.exists() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let endpoint = ClientEndpoint::UnixSocket(sock);

        // Submit an empty-command blocked child by first testing `process_request_json` via CLI `jobs submit`
        // Use a harmless nonexistent tool fails cleanly, while submitting a real queued job with `-- echo ok` works:
        let bad = run_cli(
            &[
                "jobs".into(),
                "submit".into(),
                "nonexistent_tool_xyz".into(),
                "--".into(),
                "echo".into(),
            ],
            Some(endpoint.clone()),
        )
        .await;
        assert!(bad.is_err());

        let q = run_cli(&["jobs".into(), "queue".into()], Some(endpoint.clone()))
            .await
            .unwrap();
        assert!(q["queue"]["queued_count"].as_u64().is_some());
        assert!(q["capacity"]["max_cpu_cores"].as_f64().unwrap_or(0.0) >= 1.0);

        let dep = endpoint
            .call(
                "submit_job",
                json!({
                    "tool_id": "iverilog",
                    "priority": 5,
                    "max_retries": 1,
                    "idempotent": true,
                    "command": [],
                }),
            )
            .await
            .unwrap();
        let dep_id = dep["job_id"].as_str().unwrap().to_string();
        let child = run_cli(
            &[
                "jobs".into(),
                "submit".into(),
                "yosys".into(),
                "--priority".into(),
                "10".into(),
                "--depends-on".into(),
                dep_id.to_string(),
                "--idempotent".into(),
                "--".into(),
                "yosys".into(),
                "-V".into(),
            ],
            Some(endpoint.clone()),
        )
        .await
        .unwrap();
        let child_id = child["job_id"].as_str().unwrap().to_string();

        let insp = run_cli(
            &["jobs".into(), "inspect".into(), child_id.clone()],
            Some(endpoint.clone()),
        )
        .await
        .unwrap();
        assert_eq!(insp["job"]["priority"], 10);
        assert!(!insp["traces"].as_array().unwrap().is_empty());

        let logs = run_cli(
            &["jobs".into(), "logs".into(), child_id.clone()],
            Some(endpoint.clone()),
        )
        .await
        .unwrap();
        assert_eq!(logs["tool_id"], "yosys");

        let cancelled = run_cli(
            &["jobs".into(), "cancel".into(), child_id.clone()],
            Some(endpoint.clone()),
        )
        .await
        .unwrap();
        assert_eq!(cancelled["state"], "cancelled");

        let _ = tx.send(true);
        let _ = tokio::time::timeout(std::time::Duration::from_secs(2), srv_handle).await;
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn drive_and_auth_login_forward_mode_adc_and_account_flags() {
        let tmp = std::env::temp_dir().join(format!("cuprum-cli-drive-adc-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let sock = tmp.join("cuprum.sock");
        let listener = tokio::net::UnixListener::bind(&sock).unwrap();

        let server = tokio::spawn(async move {
            for _ in 0..2 {
                let (stream, _) = listener.accept().await.unwrap();
                let (reader, mut writer) = stream.into_split();
                let mut lines = TokioBufReader::new(reader);
                let mut line = String::new();
                lines.read_line(&mut line).await.unwrap();
                let req: IpcRequest = serde_json::from_str(line.trim()).unwrap();
                let resp = IpcResponse {
                    protocol_version: PROTOCOL_VERSION.to_string(),
                    request_id: req.request_id,
                    status: "ok".to_string(),
                    data: Some(req.payload),
                    error: None,
                };
                let mut out = serde_json::to_string(&resp).unwrap();
                out.push('\n');
                writer.write_all(out.as_bytes()).await.unwrap();
            }
        });

        let endpoint = ClientEndpoint::UnixSocket(sock);
        let auth_res = run_cli(
            &[
                "auth".into(),
                "login".into(),
                "--email".into(),
                "builder@example.com".into(),
                "--mode".into(),
                "adc".into(),
            ],
            Some(endpoint.clone()),
        )
        .await
        .unwrap();
        assert_eq!(auth_res["service"], "google_oauth");
        assert_eq!(auth_res["operation"], "authenticate");
        assert_eq!(
            auth_res["adapter_payload"]["account_email"],
            "builder@example.com"
        );
        assert_eq!(auth_res["adapter_payload"]["auth_mode"], "adc");

        let drive_res = run_cli(
            &[
                "drive".into(),
                "auth".into(),
                "--account".into(),
                "builder@example.com".into(),
                "--mode".into(),
                "adc".into(),
            ],
            Some(endpoint.clone()),
        )
        .await
        .unwrap();
        assert_eq!(drive_res["service"], "google_oauth");
        assert_eq!(drive_res["operation"], "authenticate");
        assert_eq!(
            drive_res["adapter_payload"]["account_email"],
            "builder@example.com"
        );
        assert_eq!(drive_res["adapter_payload"]["auth_mode"], "adc");

        server.await.unwrap();

        // Verify `drive ensure` and `colab ensure-workspace` IPC payloads
        let listener2 = tokio::net::UnixListener::bind(tmp.join("cuprum2.sock")).unwrap();
        let server2 = tokio::spawn(async move {
            for _ in 0..2 {
                let (stream, _) = listener2.accept().await.unwrap();
                let (reader, mut writer) = stream.into_split();
                let mut lines = TokioBufReader::new(reader);
                let mut line = String::new();
                lines.read_line(&mut line).await.unwrap();
                let req: IpcRequest = serde_json::from_str(line.trim()).unwrap();
                let resp = IpcResponse {
                    protocol_version: PROTOCOL_VERSION.to_string(),
                    request_id: req.request_id,
                    status: "ok".to_string(),
                    data: Some(req.payload),
                    error: None,
                };
                let mut out = serde_json::to_string(&resp).unwrap();
                out.push('\n');
                writer.write_all(out.as_bytes()).await.unwrap();
            }
        });
        let ep2 = ClientEndpoint::UnixSocket(tmp.join("cuprum2.sock"));
        let ensure_drive = run_cli(
            &[
                "drive".into(),
                "ensure".into(),
                "--account".into(),
                "builder@example.com".into(),
            ],
            Some(ep2.clone()),
        )
        .await
        .unwrap();
        assert_eq!(ensure_drive["service"], "google_drive");
        assert_eq!(ensure_drive["operation"], "ensure_cuprum_folder");
        assert_eq!(ensure_drive["adapter_payload"]["folder_name"], "CUPRUM");

        let ensure_colab = run_cli(
            &[
                "colab".into(),
                "ensure-workspace".into(),
                "--account".into(),
                "builder@example.com".into(),
            ],
            Some(ep2),
        )
        .await
        .unwrap();
        assert_eq!(ensure_colab["service"], "google_colab");
        assert_eq!(ensure_colab["operation"], "ensure_workspace");
        assert_eq!(
            ensure_colab["adapter_payload"]["workspace_dir"],
            "/content/CUPRUM"
        );
        server2.await.unwrap();

        let hpc_dir = tmp.join("hpc_ro_probe");
        std::fs::create_dir_all(&hpc_dir).unwrap();
        let sentinel = hpc_dir.join("keep.txt");
        std::fs::write(&sentinel, "ro").unwrap();
        let inv = run_cli(
            &[
                "hpc".into(),
                "inventory".into(),
                "--role".into(),
                "control".into(),
                "--path".into(),
                hpc_dir.display().to_string(),
                "--json".into(),
            ],
            None,
        )
        .await
        .unwrap();
        assert_eq!(inv["schema_version"], "hpc.v1");
        assert_eq!(inv["read_only"], true);
        assert_eq!(inv["target_role"], "control");
        assert!(inv["preflight"]["checks"]
            .as_array()
            .is_some_and(|c| !c.is_empty()));
        assert_eq!(std::fs::read_to_string(&sentinel).unwrap(), "ro");

        let sched_bad = run_cli(&["hpc".into(), "scheduler".into(), "badsub".into()], None).await;
        assert!(matches!(sched_bad, Err(CliError::Usage(_))));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn m0_project_cli_parser_covers_all_commands_and_rejects_invalid_combos() {
        let mk = |items: &[&str]| items.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();

        assert_eq!(
            parse_project_cli_args(&mk(&["--project", "n", "rf-amp-v1"])).unwrap(),
            Some(ProjectCliAction::Create {
                name: "rf-amp-v1".into(),
                description: String::new(),
                primary_tool_id: None,
                idempotency_key: None,
            })
        );
        assert_eq!(
            parse_project_cli_args(&mk(&["--project", "o", "rf-amp-v1"])).unwrap(),
            Some(ProjectCliAction::Open {
                name: "rf-amp-v1".into()
            })
        );
        assert_eq!(
            parse_project_cli_args(&mk(&["--project", "ls"])).unwrap(),
            Some(ProjectCliAction::List)
        );
        assert_eq!(
            parse_project_cli_args(&mk(&["--project", "d", "rf-amp-v1"])).unwrap(),
            Some(ProjectCliAction::Delete {
                name: "rf-amp-v1".into(),
                confirmed: false,
            })
        );
        assert_eq!(
            parse_project_cli_args(&mk(&["--project", "d", "rf-amp-v1", "--confirm"])).unwrap(),
            Some(ProjectCliAction::Delete {
                name: "rf-amp-v1".into(),
                confirmed: true,
            })
        );
        assert_eq!(
            parse_project_cli_args(&mk(&["--project", "active"])).unwrap(),
            Some(ProjectCliAction::Active)
        );
        assert_eq!(parse_project_cli_args(&mk(&["status"])).unwrap(), None);

        // Invalid combinations must fail cleanly with Usage error
        for invalid in [
            vec!["--project"],
            vec!["--project", "n"],
            vec!["--project", "o"],
            vec!["--project", "o", "a", "extra"],
            vec!["--project", "ls", "extra"],
            vec!["--project", "d"],
            vec!["--project", "d", "a", "--bogus"],
            vec!["--project", "z", "a"],
            vec!["--project", "active", "extra"],
        ] {
            let owned = mk(&invalid);
            assert!(
                matches!(parse_project_cli_args(&owned), Err(CliError::Usage(_))),
                "expected usage error for {:?}",
                invalid
            );
        }
    }

    #[test]
    fn m1_mutation_cli_parser_covers_all_commands_and_rejects_invalid_combos() {
        let mk = |items: &[&str]| items.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();

        assert_eq!(
            parse_mutation_cli_args(&mk(&["--mutation", "status"])).unwrap(),
            Some(MutationCliAction::Status { project: None })
        );
        assert_eq!(
            parse_mutation_cli_args(&mk(&["--mutation", "status", "--project", "rf-amp"])).unwrap(),
            Some(MutationCliAction::Status {
                project: Some("rf-amp".into())
            })
        );
        assert_eq!(
            parse_mutation_cli_args(&mk(&[
                "--mutation",
                "activate",
                "--project",
                "rf-amp",
                "--reason",
                "deploy board",
                "--approve",
            ]))
            .unwrap(),
            Some(MutationCliAction::Activate {
                project: "rf-amp".into(),
                reason: "deploy board".into(),
                approve: true,
            })
        );
        assert_eq!(
            parse_mutation_cli_args(&mk(&["--mutation", "deactivate"])).unwrap(),
            Some(MutationCliAction::Deactivate {
                project: None,
                reason: "cli_deactivate".into(),
            })
        );
        assert_eq!(
            parse_mutation_cli_args(&mk(&["--mutation", "restrict", "--project", "rf-amp"]))
                .unwrap(),
            Some(MutationCliAction::Restrict {
                project: Some("rf-amp".into()),
                reason: "cli_emergency_restrict".into(),
            })
        );
        assert_eq!(
            parse_mutation_cli_args(&mk(&["--mutation", "capabilities"])).unwrap(),
            Some(MutationCliAction::Capabilities)
        );
        assert_eq!(parse_mutation_cli_args(&mk(&["status"])).unwrap(), None);

        for invalid in [
            vec!["--mutation"],
            vec!["--mutation", "activate"],
            vec!["--mutation", "status", "--bogus"],
            vec!["--mutation", "capabilities", "extra"],
            vec!["--mutation", "unknown"],
        ] {
            let owned = mk(&invalid);
            assert!(
                matches!(parse_mutation_cli_args(&owned), Err(CliError::Usage(_))),
                "expected usage error for {:?}",
                invalid
            );
        }
    }

    #[test]
    fn m2_context_cli_parser_covers_all_subcommands_and_rejects_invalid_combos() {
        let mk = |items: &[&str]| items.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();

        assert_eq!(
            parse_context_cli_args(&mk(&["context", "status", "--project", "rf-amp"])).unwrap(),
            Some(ContextCliAction::Status {
                project: Some("rf-amp".into())
            })
        );
        assert_eq!(
            parse_context_cli_args(&mk(&["context", "reconcile"])).unwrap(),
            Some(ContextCliAction::Reconcile { project: None })
        );
        assert_eq!(
            parse_context_cli_args(&mk(&[
                "context", "query", "--kind", "tool", "--label", "iverilog", "--limit", "10",
            ]))
            .unwrap(),
            Some(ContextCliAction::Query {
                project: None,
                entity_kind: Some("tool".into()),
                label_contains: Some("iverilog".into()),
                limit: 10,
            })
        );
        assert_eq!(
            parse_context_cli_args(&mk(&[
                "context",
                "traverse",
                "--start",
                "gn_123",
                "--depth",
                "2",
                "--rel",
                "uses_tool",
            ]))
            .unwrap(),
            Some(ContextCliAction::Traverse {
                project: None,
                start_node_id: "gn_123".into(),
                max_depth: 2,
                rel_type: Some("uses_tool".into()),
            })
        );
        assert_eq!(parse_context_cli_args(&mk(&["status"])).unwrap(), None);

        for invalid in [
            vec!["context"],
            vec!["context", "traverse"],
            vec!["context", "tombstone", "--project", "p"],
            vec!["context", "purge"],
            vec!["context", "import"],
            vec!["context", "status", "--bogus"],
        ] {
            let owned = mk(&invalid);
            assert!(
                matches!(parse_context_cli_args(&owned), Err(CliError::Usage(_))),
                "expected usage error for {:?}",
                invalid
            );
        }
    }

    #[test]
    fn m3_agent_cli_parser_covers_all_subcommands_and_rejects_invalid_combos() {
        let mk = |items: &[&str]| items.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();

        assert_eq!(
            parse_agent_cli_args(&mk(&[
                "agent",
                "creds",
                "add",
                "--provider",
                "openai",
                "--key",
                "sk-test-12345678",
            ]))
            .unwrap(),
            Some(AgentCliAction::CredsAdd {
                provider: "openai".into(),
                label: "default".into(),
                api_key: "sk-test-12345678".into(),
            })
        );
        assert_eq!(
            parse_agent_cli_args(&mk(&["agent", "creds", "list"])).unwrap(),
            Some(AgentCliAction::CredsList { provider: None })
        );
        assert_eq!(
            parse_agent_cli_args(&mk(&[
                "agent",
                "select",
                "--project",
                "rf-amp",
                "--provider",
                "gemini",
                "--model",
                "gemini-2.5-pro",
            ]))
            .unwrap(),
            Some(AgentCliAction::Select {
                project: Some("rf-amp".into()),
                provider: "gemini".into(),
                model_id: "gemini-2.5-pro".into(),
                credential_id: None,
            })
        );
        assert_eq!(parse_agent_cli_args(&mk(&["status"])).unwrap(), None);

        for invalid in [
            vec!["agent"],
            vec!["agent", "creds"],
            vec!["agent", "creds", "add", "--provider", "openai"],
            vec!["agent", "invoke", "--session", "s1"],
            vec!["agent", "cancel"],
        ] {
            let owned = mk(&invalid);
            assert!(
                matches!(parse_agent_cli_args(&owned), Err(CliError::Usage(_))),
                "expected usage error for {:?}",
                invalid
            );
        }
    }

    #[test]
    fn m4_device_cli_parser_covers_device_ls_and_config() {
        let mk = |items: &[&str]| items.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();

        assert_eq!(
            parse_device_cli_args(&mk(&["--device", "ls"])).unwrap(),
            Some(DeviceCliAction::List { project: None })
        );
        assert_eq!(
            parse_device_cli_args(&mk(&["--device", "ls", "--project", "rf-amp"])).unwrap(),
            Some(DeviceCliAction::List {
                project: Some("rf-amp".into())
            })
        );
        assert_eq!(
            parse_device_cli_args(&mk(&["--config"])).unwrap(),
            Some(DeviceCliAction::Config { human: false })
        );
        assert_eq!(
            parse_device_cli_args(&mk(&["--config", "--human"])).unwrap(),
            Some(DeviceCliAction::Config { human: true })
        );
        assert_eq!(
            parse_device_cli_args(&mk(&["config", "get"])).unwrap(),
            None
        );

        for invalid in [
            vec!["--device"],
            vec!["--device", "rm"],
            vec!["--device", "ls", "--bogus"],
            vec!["--config", "--bogus"],
        ] {
            let owned = mk(&invalid);
            assert!(
                matches!(parse_device_cli_args(&owned), Err(CliError::Usage(_))),
                "expected usage error for {:?}",
                invalid
            );
        }
    }

    #[test]
    fn m5_connected_cli_parser_covers_acc_ls_edit_and_github_publish() {
        let mk = |items: &[&str]| items.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();

        assert_eq!(
            parse_connected_cli_args(&mk(&["--connected", "--acc", "ls"])).unwrap(),
            Some(ConnectedCliAction::List { provider: None })
        );
        assert_eq!(
            parse_connected_cli_args(&mk(&["--connected", "--acc", "edit"])).unwrap(),
            Some(ConnectedCliAction::EditInteractive)
        );
        assert_eq!(
            parse_connected_cli_args(&mk(&[
                "--connected",
                "--acc",
                "edit",
                "--action",
                "add",
                "--provider",
                "github",
                "--label",
                "work",
                "--scopes",
                "repo,read:user",
                "--credential",
                "ghp_example1234",
                "--default",
            ]))
            .unwrap(),
            Some(ConnectedCliAction::EditAdd {
                provider: "github".into(),
                account_label: "work".into(),
                scopes: vec!["repo".into(), "read:user".into()],
                credential: "ghp_example1234".into(),
                make_default: true,
            })
        );
        assert_eq!(parse_connected_cli_args(&mk(&["status"])).unwrap(), None);

        for invalid in [
            vec!["--connected"],
            vec!["--connected", "--acc"],
            vec!["--connected", "--acc", "edit", "--action", "add"],
            vec!["--connected", "github-publish", "--project", "p1"],
        ] {
            let owned = mk(&invalid);
            assert!(
                matches!(parse_connected_cli_args(&owned), Err(CliError::Usage(_))),
                "expected usage error for {:?}",
                invalid
            );
        }
    }

    #[test]
    fn m6_ssh_cli_parser_covers_standalone_and_project_bound_sessions() {
        let mk = |items: &[&str]| items.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();

        assert_eq!(
            parse_ssh_cli_args(&mk(&["--ssh", "lab-node", "--user", "alice"])).unwrap(),
            Some(SshCliAction::Open {
                profile_name: "lab-node".into(),
                project: None,
                username: Some("alice".into()),
                host_key_sha256: String::new(),
                remote_workdir: "/tmp".into(),
            })
        );
        assert_eq!(
            parse_ssh_cli_args(&mk(&[
                "--project",
                "o",
                "rtl-soc",
                "--ssh",
                "hpc-login",
                "--user",
                "alice",
            ]))
            .unwrap(),
            Some(SshCliAction::Open {
                profile_name: "hpc-login".into(),
                project: Some("rtl-soc".into()),
                username: Some("alice".into()),
                host_key_sha256: String::new(),
                remote_workdir: "/tmp".into(),
            })
        );
        assert_eq!(
            parse_ssh_cli_args(&mk(&["--ssh", "attach", "--session", "sshs_1"])).unwrap(),
            Some(SshCliAction::SessionAttach {
                session_id: "sshs_1".into()
            })
        );
        assert_eq!(parse_ssh_cli_args(&mk(&["status"])).unwrap(), None);

        for invalid in [
            vec!["--ssh"],
            vec!["--ssh", "status"],
            vec!["--ssh", "--bogus"],
            vec!["--project", "o", "rtl-soc", "--ssh"],
        ] {
            let owned = mk(&invalid);
            assert!(
                matches!(parse_ssh_cli_args(&owned), Err(CliError::Usage(_))),
                "expected usage error for {:?}",
                invalid
            );
        }
    }

    #[test]
    fn m7_env_cli_parser_covers_subcommands_and_preserves_bare_env() {
        let mk = |items: &[&str]| items.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(parse_env_cli_args(&mk(&["env"])).unwrap(), None);
        assert_eq!(
            parse_env_cli_args(&mk(&["env", "plan", "--tool", "verilator", "--cpu", "4"])).unwrap(),
            Some(EnvCliAction::Plan {
                tool_id: "verilator".into(),
                cpu_cores: 4,
                memory_bytes: 2 * 1024 * 1024 * 1024,
                runtime_kind: "rootless_podman".into(),
            })
        );
        assert_eq!(
            parse_env_cli_args(&mk(&[
                "--project",
                "o",
                "rtl-soc",
                "--env-open",
                "yosys",
                "--cpu",
                "8",
                "--mem-mb",
                "4096",
                "--runtime",
                "openpbs_allocation",
            ]))
            .unwrap(),
            Some(EnvCliAction::Open {
                project: "rtl-soc".into(),
                tool_id: "yosys".into(),
                cpu_cores: 8,
                memory_bytes: 4096 * 1024 * 1024,
                runtime_kind: "openpbs_allocation".into(),
            })
        );
        assert!(matches!(
            parse_env_cli_args(&mk(&["env", "plan"])),
            Err(CliError::Usage(_))
        ));
    }

    #[test]
    fn tool_connect_and_manifest_cover_all_137_canonical_tools() {
        let reg = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../registry/data/electronics-tools.json");
        let desc =
            build_tool_connection_descriptor(&reg, "verilator", Some("RTL lint & sim")).unwrap();
        assert_eq!(desc["tool_id"], "verilator");
        assert_eq!(desc["task_purpose"], "RTL lint & sim");
        assert_eq!(
            desc["redis_namespaces"]["tool_cache"],
            "cuprum:tool:verilator:*"
        );
        assert_eq!(desc["nats_subject"], "cuprum.tools.verilator.<event>");
        assert_eq!(
            desc["cli_commands"]["connect"],
            "cuprum tool connect verilator"
        );

        let manifest = build_tool_connection_manifest(&reg, None).unwrap();
        assert_eq!(manifest["tool_count"], 137);
        let tools = manifest["tools"].as_array().unwrap();
        assert!(tools.iter().all(|t| {
            t["tool_id"].as_str().is_some_and(|s| !s.is_empty())
                && t["purpose"].as_str().is_some_and(|s| !s.is_empty())
                && t["cli_commands"]["connect"].as_str().is_some()
        }));

        let ic_only = build_tool_connection_manifest(&reg, Some("ic_design")).unwrap();
        assert_eq!(ic_only["tool_count"], 14);
    }

    #[test]
    fn cache_circuit_and_admin_cli_helpers_work() {
        let ns = handle_cache_cli(&["namespaces".into()]).unwrap();
        assert_eq!(
            ns["cuprum_namespaces"]["tool"],
            "cuprum:tool:{tool_id}:{key}"
        );
        assert_eq!(
            ns["circuit_owned_prefix"],
            "circuit:awareness:{project_id}:*"
        );

        let key = handle_cache_cli(&["key".into(), "tool".into(), "yosys".into(), "latest".into()])
            .unwrap();
        assert_eq!(key["key"], "cuprum:tool:yosys:latest");

        let sim = handle_cache_cli(&["key".into(), "sim".into(), "deadbeef".into()]).unwrap();
        assert_eq!(sim["key"], "cuprum:sim:deadbeef");

        let bridge = handle_circuit_cli(&["bridge".into()]).unwrap();
        assert_eq!(bridge["mcp_read_tools"].as_array().unwrap().len(), 11);
        assert_eq!(bridge["mcp_mutation_tools"].as_array().unwrap().len(), 2);

        assert!(matches!(
            handle_admin_cli(&["unknown".into()]),
            Err(CliError::Usage(_))
        ));
    }
}
