//! Modular terminal detection, graphics protocol selection, and fallback rendering.

pub mod capabilities;
pub mod detection;
pub mod fallback;
pub mod identity;
pub mod protocols;
pub mod renderer;

use serde::{Deserialize, Serialize};

pub const CUPRUM_ICON_PNG: &[u8] = include_bytes!("../../../../../../icon.png");

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalActivationSummary {
    pub program: String,
    pub version: Option<String>,
    pub term: String,
    pub is_tty: bool,
    pub cols: u16,
    pub rows: u16,
    pub true_color: bool,
    pub ssh_session: bool,
    pub multiplexer: Option<String>,
    pub selected_protocol: String,
    pub fallback_protocol: String,
    pub selection_reason: String,
}

impl TerminalActivationSummary {
    pub fn from_detection(det: &detection::TerminalDetection) -> Self {
        Self {
            program: det.identity.program.clone(),
            version: det.identity.version.clone(),
            term: det.identity.term.clone(),
            is_tty: det.identity.is_tty,
            cols: det.identity.dimensions.cols,
            rows: det.identity.dimensions.rows,
            true_color: det.identity.true_color,
            ssh_session: det.identity.ssh_session,
            multiplexer: det.identity.multiplexer.clone(),
            selected_protocol: det.capabilities.selected_protocol.as_str().to_string(),
            fallback_protocol: det.capabilities.fallback_protocol.as_str().to_string(),
            selection_reason: det.capabilities.selection_reason.clone(),
        }
    }
}

pub fn inspect_terminal_summary() -> serde_json::Value {
    let det = detection::detect_terminal(false, true);
    serde_json::json!({
        "identity": det.identity,
        "capabilities": det.capabilities,
    })
}
