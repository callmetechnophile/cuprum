//! Terminal graphics & formatting capability definitions.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GraphicsProtocol {
    Kitty,
    Iterm2,
    Sixel,
    AnsiUnicode,
    Ascii,
}

impl GraphicsProtocol {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Kitty => "kitty",
            Self::Iterm2 => "iterm2",
            Self::Sixel => "sixel",
            Self::AnsiUnicode => "ansi_unicode",
            Self::Ascii => "ascii",
        }
    }

    pub fn is_graphical(self) -> bool {
        matches!(self, Self::Kitty | Self::Iterm2 | Self::Sixel)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveProbeResult {
    pub attempted: bool,
    pub da1_attrs: Vec<u16>,
    pub xtversion: Option<String>,
    pub kitty_query_supported: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalCapabilities {
    pub kitty_graphics: bool,
    pub iterm2_graphics: bool,
    pub sixel_graphics: bool,
    pub true_color: bool,
    pub unicode: bool,
    pub selected_protocol: GraphicsProtocol,
    pub fallback_protocol: GraphicsProtocol,
    pub selection_reason: String,
    pub live_probe: LiveProbeResult,
}
