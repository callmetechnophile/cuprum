//! Authoritative Cuprum CLI binary entrypoint.

use std::io::{ErrorKind, IsTerminal, Write};

fn write_stdout_line(line: &str) {
    let mut out = std::io::stdout().lock();
    if let Err(err) = writeln!(out, "{line}") {
        if err.kind() != ErrorKind::BrokenPipe {
            eprintln!("cuprum write error: {err}");
            std::process::exit(1);
        }
    }
}

const ADMIN_HELP_ROWS: &[(&str, &str)] = &[
    (
        "cuprum",
        "Show workstation status and pending notifications.",
    ),
    (
        "cuprum --activate",
        "Display the Cuprum logo and CLI readiness.",
    ),
    (
        "cuprum --help",
        "Show concise CLI usage and command groups.",
    ),
    (
        "cuprum status",
        "Show workspace, daemon, container, and update status.",
    ),
    (
        "cuprum version",
        "Show application version and update policy.",
    ),
    (
        "cuprum doctor",
        "Diagnose the host, Linux/WSL2, container runtime, and daemon.",
    ),
    (
        "cuprum architecture",
        "Report host, execution, and container architecture compatibility.",
    ),
    (
        "cuprum platform",
        "Inspect Linux distribution, libc, init, package manager, and support tier.",
    ),
    (
        "cuprum health",
        "Check daemon health and schema/protocol readiness.",
    ),
    (
        "cuprum preflight [pod|tool]",
        "Check runtime readiness, conflicts, and prerequisites.",
    ),
    (
        "cuprum env",
        "Discover operating system, memory, storage, Podman, and CUDA capabilities.",
    ),
    (
        "cuprum diagnostics",
        "Export a secret-redacted workstation diagnostics bundle.",
    ),
    (
        "cuprum storage [cleanup]",
        "Inspect storage usage or preview and perform cache cleanup.",
    ),
    (
        "cuprum uninstall",
        "Show the safe, data-preserving uninstall procedure.",
    ),
    (
        "cuprum library list",
        "List tools in the engineering tool catalog.",
    ),
    (
        "cuprum library categories",
        "List available tool categories.",
    ),
    (
        "cuprum library search <query>",
        "Search the engineering tool catalog.",
    ),
    (
        "cuprum library inspect <tool>",
        "Inspect catalog metadata and requirements for a tool.",
    ),
    (
        "cuprum category <category>",
        "List tools belonging to a registry category.",
    ),
    (
        "cuprum query <query>",
        "Search registered engineering tools.",
    ),
    (
        "cuprum tool list",
        "List catalog tools.",
    ),
    (
        "cuprum tool status <tool>",
        "Inspect local installation status for a tool.",
    ),
    (
        "cuprum tool install <tool>",
        "Resolve and install a tool into its managed environment.",
    ),
    (
        "cuprum tools inspect|install|update",
        "Inspect, install, or update a tool and its container digest.",
    ),
    (
        "cuprum update check|list|inspect|history|schedule",
        "Discover available tool updates and inspect update history or schedule.",
    ),
    (
        "cuprum update <tool> --yes",
        "Apply an eligible tool update after explicit authorization.",
    ),
    (
        "cuprum update all --yes",
        "Apply all eligible tool updates after explicit authorization.",
    ),
    (
        "cuprum containers list",
        "List locally available managed container images.",
    ),
    (
        "cuprum containers build <category>",
        "Build the managed container image for a tool category.",
    ),
    (
        "cuprum projects create|list|get|add-tool",
        "Create and manage local engineering projects and their tool associations.",
    ),
    (
        "cuprum analyze <tool>",
        "Analyze workload requirements and eligible execution targets.",
    ),
    (
        "cuprum route <tool>",
        "Evaluate workload routing and request explicit execution confirmation.",
    ),
    (
        "cuprum cancel <job>",
        "Cancel a running workload job.",
    ),
    (
        "cuprum config get|set",
        "Read or change workspace, project, results, and WSL configuration.",
    ),
    (
        "cuprum session status|start|events",
        "Inspect, start, or review persistent workstation sessions.",
    ),
    (
        "cuprum backup create|list",
        "Create or list verified local backups.",
    ),
    (
        "cuprum restore <archive>",
        "Restore a backup archive with optional checksum and target workspace.",
    ),
    (
        "cuprum shutdown",
        "Shut down Cuprum cleanly, optionally skipping backup creation.",
    ),
    (
        "cuprum provision install-prereqs",
        "Inspect or install required host prerequisites with approval.",
    ),
    (
        "cuprum auth login|status|accounts|switch|logout|revoke|configure",
        "Manage user-owned OAuth/OIDC accounts and authentication.",
    ),
    (
        "cuprum drive status|account|history|connect|sync|list",
        "Manage Google Drive connection, folder setup, and synchronization.",
    ),
    (
        "cuprum drive conflicts|resolve-conflict",
        "Inspect and resolve Google Drive synchronization conflicts.",
    ),
    (
        "cuprum drive disconnect|revoke",
        "Disconnect an account or revoke Google Drive access.",
    ),
    (
        "cuprum colab detect|capabilities|auth",
        "Inspect and authenticate the optional Google Colab adapter.",
    ),
    (
        "cuprum colab sessions|new|exec|notebook",
        "Manage Colab sessions and execute notebook workloads.",
    ),
    (
        "cuprum colab upload|download|ls|logs|stop",
        "Transfer files and inspect or stop Colab workloads.",
    ),
    (
        "cuprum register [--status]",
        "Open local registration or inspect registration status.",
    ),
    (
        "cuprum register repair|sync",
        "Repair local registration metadata or synchronize the profile.",
    ),
    (
        "cuprum profile show|edit|delete",
        "View, edit, or delete the local user profile.",
    ),
    (
        "cuprum credentials status|rotate-key",
        "Inspect or rotate local credential encryption keys.",
    ),
    (
        "cuprum credentials export-recovery|import-recovery",
        "Export or import credential recovery material.",
    ),
    (
        "cuprum notifications",
        "Inspect startup notifications and available update notices.",
    ),
];

fn admin_help() {
    println!("Cuprum — Command Reference");
    println!("Usage: cuprum --admin --help\n");
    println!("{:<49} | {}", "COMMAND", "PURPOSE");
    println!("{}-+-{}", "-".repeat(49), "-".repeat(78));
    for (command, purpose) in ADMIN_HELP_ROWS {
        println!("{command:<49} | {purpose}");
    }
    println!("\nFor issues, contact admin: ");
    if std::io::stdout().is_terminal() {
        // OSC 8 creates a clickable terminal hyperlink in supporting terminal emulators.
        println!("\x1b]8;;https://www.instagram.com/callmetechnophile\x1b\\@callmetechnophile\x1b]8;;\x1b\\");
    } else {
        println!("@callmetechnophile (https://www.instagram.com/callmetechnophile)");
    }
}

const CUPRUM_ICON_PNG: &[u8] = include_bytes!("../../../../../icon.png");

fn kitty_graphics_supported() -> bool {
    if !std::io::stdout().is_terminal() {
        return false;
    }
    if std::env::var("CUPRUM_FORCE_KITTY_GRAPHICS").as_deref() == Ok("1") {
        return true;
    }
    let term = std::env::var("TERM").unwrap_or_default();
    let program = std::env::var("TERM_PROGRAM")
        .unwrap_or_default()
        .to_ascii_lowercase();
    std::env::var_os("KITTY_WINDOW_ID").is_some()
        || term == "xterm-kitty"
        || term == "xterm-ghostty"
        || program == "wezterm"
        || program == "ghostty"
}

fn png_dimensions(png: &[u8]) -> Option<(u32, u32)> {
    if png.len() < 24 || &png[..8] != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let width = u32::from_be_bytes(png[16..20].try_into().ok()?);
    let height = u32::from_be_bytes(png[20..24].try_into().ok()?);
    (width > 0 && height > 0).then_some((width, height))
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut output = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let a = chunk[0] as u32;
        let b = chunk.get(1).copied().unwrap_or(0) as u32;
        let c = chunk.get(2).copied().unwrap_or(0) as u32;
        let value = (a << 16) | (b << 8) | c;
        output.push(TABLE[((value >> 18) & 63) as usize] as char);
        output.push(TABLE[((value >> 12) & 63) as usize] as char);
        output.push(if chunk.len() > 1 {
            TABLE[((value >> 6) & 63) as usize] as char
        } else {
            '='
        });
        output.push(if chunk.len() > 2 {
            TABLE[(value & 63) as usize] as char
        } else {
            '='
        });
    }
    output
}

fn render_kitty_logo() -> std::io::Result<()> {
    let (width, height) = png_dimensions(CUPRUM_ICON_PNG).ok_or_else(|| {
        std::io::Error::new(ErrorKind::InvalidData, "invalid embedded Cuprum PNG")
    })?;
    let aspect = (width as f64) / (height as f64);
    let max_cols = if aspect <= 2.0 { 24 } else { 120 };
    let terminal_cols = std::env::var("COLUMNS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(80)
        .clamp(24, max_cols);
    let display_cols = terminal_cols.saturating_sub(2).clamp(16, max_cols);
    let display_rows = ((display_cols as f64) / (aspect * 2.0)).round().max(1.0) as usize;
    let encoded = base64_encode(CUPRUM_ICON_PNG);
    let chunks: Vec<&[u8]> = encoded.as_bytes().chunks(4096).collect();
    let mut out = std::io::stdout().lock();
    for (index, chunk) in chunks.iter().enumerate() {
        let more = if index + 1 < chunks.len() { 1 } else { 0 };
        if index == 0 {
            write!(
                out,
                "\x1b_Ga=T,f=100,c={},r={},q=2,m={};",
                display_cols, display_rows, more
            )?;
        } else {
            write!(out, "\x1b_Gm={};", more)?;
        }
        out.write_all(chunk)?;
        out.write_all(b"\x1b\\")?;
    }
    out.write_all(b"\r\n")?;
    out.flush()
}

fn activate_cuprum() {
    if kitty_graphics_supported() {
        if let Err(error) = render_kitty_logo() {
            eprintln!("Cuprum logo rendering failed: {error}");
            eprintln!("\x1b[38;2;228;127;62mcuprum\x1b[0m");
        }
    } else if std::io::stdout().is_terminal() {
        println!("\x1b[38;2;228;127;62mcuprum\x1b[0m");
        eprintln!("Image logo requires a Kitty Graphics Protocol-compatible terminal.");
    } else {
        println!("cuprum");
    }
    println!("Cuprum CLI ready - v{}", env!("CARGO_PKG_VERSION"));
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() == 2 && args[0] == "--admin" && args[1] == "--help" {
        admin_help();
        return;
    }
    if args.len() == 1 && args[0] == "--activate" {
        activate_cuprum();
        return;
    }
    let wants_register_web = (args.first().map(String::as_str) == Some("register")
        && !args.iter().any(|a| a == "--status"))
        || (args.is_empty()
            && std::io::stdin().is_terminal()
            && std::io::stderr().is_terminal()
            && std::env::var("CUPRUM_SKIP_FIRST_RUN_WEB").as_deref() != Ok("1")
            && !cuprum_cli::is_local_profile_registered());

    if wants_register_web {
        let open_browser = !args.iter().any(|a| a == "--no-browser");
        let port = args.windows(2).find_map(|w| {
            if w[0] == "--port" {
                w[1].parse::<u16>().ok()
            } else {
                None
            }
        });
        let env_name = args
            .windows(2)
            .find_map(|w| {
                if w[0] == "--env" {
                    Some(w[1].clone())
                } else {
                    None
                }
            })
            .unwrap_or_else(|| "prod".to_string());
        match cuprum_cli::run_local_registration_flow(open_browser, port, &env_name).await {
            Ok(v) => {
                write_stdout_line(
                    &serde_json::to_string_pretty(&v).unwrap_or_else(|_| v.to_string()),
                );
                return;
            }
            Err(err) => {
                eprintln!("cuprum error: {err}");
                std::process::exit(1);
            }
        }
    }

    match cuprum_cli::run_cli(&args, None).await {
        Ok(val) => {
            // Non-blocking startup notification banner on interactive terminal (or explicit flag/env)
            let show_banner = args.iter().any(|a| a == "--banner")
                || std::env::var("CUPRUM_SHOW_STARTUP_BANNER").as_deref() == Ok("1")
                || (std::io::stderr().is_terminal()
                    && !args.iter().any(|a| {
                        a == "--help" || a == "-h" || a == "notifications" || a == "update"
                    }));

            if show_banner {
                if let Some(report) = val.get("formatted_report").and_then(|v| v.as_str()) {
                    if args.first().map(String::as_str) == Some("notifications") {
                        write_stdout_line(report);
                        return;
                    }
                }
                if args.first().map(String::as_str) != Some("notifications") {
                    let sock = args.windows(2).find_map(|w| {
                        if w[0] == "--socket" {
                            Some(w[1].clone())
                        } else {
                            None
                        }
                    });
                    let pipe = args.windows(2).find_map(|w| {
                        if w[0] == "--pipe" {
                            Some(w[1].clone())
                        } else {
                            None
                        }
                    });
                    let endpoint = cuprum_cli::ClientEndpoint::discover(sock, pipe);
                    if let Ok(Ok(notif)) = tokio::time::timeout(
                        std::time::Duration::from_millis(250),
                        endpoint.call("startup_notifications", serde_json::json!({})),
                    )
                    .await
                    {
                        if let Some(summary) = notif.get("summary_line").and_then(|v| v.as_str()) {
                            let updates = notif
                                .get("updates_available")
                                .and_then(|v| v.as_u64())
                                .unwrap_or(0);
                            if updates > 0 {
                                if let Some(banner) =
                                    notif.get("formatted_report").and_then(|v| v.as_str())
                                {
                                    eprintln!("{banner}\n");
                                }
                            } else {
                                eprintln!("[cuprum] {}", summary.lines().next().unwrap_or(summary));
                            }
                        }
                    }
                }
            }

            if let Some(help) = val.get("help").and_then(|v| v.as_str()) {
                write_stdout_line(help);
            } else {
                write_stdout_line(
                    &serde_json::to_string_pretty(&val).unwrap_or_else(|_| val.to_string()),
                );
            }
        }
        Err(err) => {
            eprintln!("cuprum error: {err}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod activation_tests {
    use super::*;

    #[test]
    fn embedded_icon_is_a_valid_png_header() {
        assert!(png_dimensions(CUPRUM_ICON_PNG).is_some());
    }

    #[test]
    fn base64_matches_rfc4648_vectors() {
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
    }

    #[test]
    fn png_dimensions_match_embedded_asset() {
        assert_eq!(png_dimensions(CUPRUM_ICON_PNG), Some((1024, 935)));
    }
}
