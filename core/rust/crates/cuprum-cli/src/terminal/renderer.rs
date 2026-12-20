//! Terminal activation branding and startup panel renderer.

use super::capabilities::{GraphicsProtocol, TerminalCapabilities};
use super::detection::TerminalDetection;
use super::fallback::format_fallback_banner_for_width;
use super::identity::TerminalSize;
use super::protocols::{iterm2, kitty, sixel};
use crate::activation::{ActivationOptions, ActivationReport};
use std::io::Write;

pub fn format_startup_panel(report: &ActivationReport) -> String {
    let mut out = String::new();
    out.push_str(&format!("Cuprum v{} — Platform Active\n", report.version));
    out.push_str(&format!(
        "  Daemon       : {} ({})\n",
        report.daemon_state, report.startup_method
    ));
    out.push_str(&format!("  IPC Endpoint : {}\n", report.endpoint));
    out.push_str(&format!("  Session ID   : {}\n", report.session_id));
    out.push_str(&format!(
        "  Workspace    : {} ({}, {} tools, SQLite schema v{})\n",
        report.workspace_root, report.workspace_source, report.tools_loaded, report.schema_version
    ));
    out.push_str(&format!(
        "  Execution Env: {} ({})\n",
        report.execution_environment, report.host_architecture
    ));
    if let Some(ref term) = report.terminal {
        let ver = term
            .version
            .as_deref()
            .map(|v| format!(" {v}"))
            .unwrap_or_default();
        let mux = term
            .multiplexer
            .as_deref()
            .map(|m| format!(", mux={m}"))
            .unwrap_or_default();
        let ssh = if term.ssh_session { ", ssh=true" } else { "" };
        out.push_str(&format!(
            "  Terminal     : {}{} ({}x{}{}{}, protocol={})\n",
            term.program, ver, term.cols, term.rows, mux, ssh, term.selected_protocol
        ));
    }
    if report.rootless_runtime_detail.contains("podman=") {
        out.push_str(&format!(
            "  Runtime      : {} ({})\n",
            report.rootless_runtime_status, report.rootless_runtime_detail
        ));
    } else {
        out.push_str(&format!(
            "  Runtime      : {} (podman={}, buildah={}, {})\n",
            report.rootless_runtime_status,
            report.podman_available,
            report.buildah_available,
            report.rootless_runtime_detail
        ));
    }
    out.push_str(&format!(
        "  Google Drive : {} ({})\n",
        report.google_drive.status, report.google_drive.detail
    ));
    out.push_str(&format!(
        "  Google Colab : {} ({})",
        report.google_colab.status, report.google_colab.detail
    ));
    if report.updates_available > 0 {
        out.push_str(&format!(
            "\n  Updates      : {} tool update(s) available (run `cuprum update list`)",
            report.updates_available
        ));
    }
    out
}

pub fn render_branding_with<W: Write>(
    out: &mut W,
    version: &str,
    size: TerminalSize,
    caps: &TerminalCapabilities,
) -> std::io::Result<GraphicsProtocol> {
    let emitted = match caps.selected_protocol {
        GraphicsProtocol::Kitty => {
            if kitty::render_kitty_logo_for_size(out, size, version).is_ok() {
                GraphicsProtocol::Kitty
            } else {
                let use_color = caps.fallback_protocol == GraphicsProtocol::AnsiUnicode;
                writeln!(
                    out,
                    "{}",
                    format_fallback_banner_for_width(version, use_color, caps.unicode, size.cols)
                )?;
                caps.fallback_protocol
            }
        }
        GraphicsProtocol::Iterm2 => {
            if iterm2::render_iterm2_logo_for_size(out, size, version).is_ok() {
                GraphicsProtocol::Iterm2
            } else {
                let use_color = caps.fallback_protocol == GraphicsProtocol::AnsiUnicode;
                writeln!(
                    out,
                    "{}",
                    format_fallback_banner_for_width(version, use_color, caps.unicode, size.cols)
                )?;
                caps.fallback_protocol
            }
        }
        GraphicsProtocol::Sixel => {
            if sixel::render_sixel_logo_for_size(out, size, version).is_ok() {
                GraphicsProtocol::Sixel
            } else {
                let use_color = caps.fallback_protocol == GraphicsProtocol::AnsiUnicode;
                writeln!(
                    out,
                    "{}",
                    format_fallback_banner_for_width(version, use_color, caps.unicode, size.cols)
                )?;
                caps.fallback_protocol
            }
        }
        GraphicsProtocol::AnsiUnicode => {
            writeln!(
                out,
                "{}",
                format_fallback_banner_for_width(version, true, caps.unicode, size.cols)
            )?;
            GraphicsProtocol::AnsiUnicode
        }
        GraphicsProtocol::Ascii => {
            writeln!(
                out,
                "{}",
                format_fallback_banner_for_width(version, false, false, size.cols)
            )?;
            GraphicsProtocol::Ascii
        }
    };
    Ok(emitted)
}

pub fn render_activation_with_detection<W: Write>(
    out: &mut W,
    report: &ActivationReport,
    opts: &ActivationOptions,
    detection: &TerminalDetection,
) -> std::io::Result<()> {
    if opts.json_output {
        let json_str = serde_json::to_string_pretty(report).unwrap_or_else(|_| "{}".to_string());
        writeln!(out, "{json_str}")?;
        return out.flush();
    }

    render_branding_with(
        out,
        &report.version,
        detection.identity.dimensions,
        &detection.capabilities,
    )?;
    writeln!(out, "{}", format_startup_panel(report))?;
    out.flush()
}
