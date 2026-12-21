//! Authoritative Cuprum CLI binary entrypoint (Linux-only).

#[cfg(not(target_os = "linux"))]
compile_error!(
    "Cuprum builds exclusively for Linux systems (including Linux/WSL2 hosted on Windows)."
);

use cuprum_cli::activation::{
    activate_cuprum_with_terminal, parse_activate_options, render_activation_output_with_detection,
};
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

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();

    match parse_activate_options(&args) {
        Ok(Some(opts)) => match activate_cuprum_with_terminal(&opts).await {
            Ok((report, detection)) => {
                render_activation_output_with_detection(&report, &opts, &detection);
                return;
            }
            Err(err) => {
                eprintln!("cuprum activation failed: {err}");
                std::process::exit(1);
            }
        },
        Ok(None) => {}
        Err(err) => {
            eprintln!("cuprum error: {err}");
            std::process::exit(1);
        }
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
            let show_banner = !args.windows(2).any(|w| w[0] == "hpc" && w[1] == "mcp")
                && (args.iter().any(|a| a == "--banner")
                    || std::env::var("CUPRUM_SHOW_STARTUP_BANNER").as_deref() == Ok("1")
                    || (std::io::stderr().is_terminal()
                        && !args.iter().any(|a| {
                            matches!(
                                a.as_str(),
                                "--help"
                                    | "-h"
                                    | "--version"
                                    | "-V"
                                    | "version"
                                    | "shutdown"
                                    | "notifications"
                                    | "update"
                            )
                        })));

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
                    let endpoint = cuprum_cli::ClientEndpoint::discover(sock);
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

            if val.get("stdio_raw_completed").and_then(|v| v.as_bool()) == Some(true) {
                return;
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
