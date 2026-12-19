//! Terminal emulator identity and runtime environment inspection.

use serde::{Deserialize, Serialize};
use std::io::IsTerminal;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalSize {
    pub cols: u16,
    pub rows: u16,
    pub cell_px_width: Option<u16>,
    pub cell_px_height: Option<u16>,
}

impl Default for TerminalSize {
    fn default() -> Self {
        Self {
            cols: 80,
            rows: 24,
            cell_px_width: None,
            cell_px_height: None,
        }
    }
}

impl TerminalSize {
    pub fn from_cols_rows(cols: u16, rows: u16) -> Self {
        Self {
            cols,
            rows,
            cell_px_width: None,
            cell_px_height: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalIdentity {
    pub program: String,
    pub version: Option<String>,
    pub term: String,
    pub term_program: Option<String>,
    pub os: String,
    pub arch: String,
    pub is_tty: bool,
    pub stdin_is_tty: bool,
    pub dimensions: TerminalSize,
    pub true_color: bool,
    pub utf8_supported: bool,
    pub no_color: bool,
    pub is_dumb: bool,
    pub ssh_session: bool,
    pub tmux_session: bool,
    pub zellij_session: bool,
    pub inside_screen: bool,
    pub multiplexer: Option<String>,
    pub wsl_distro: Option<String>,
}

pub fn canonical_arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        "x86" => "386",
        "arm" => "armhf",
        other => other,
    }
}

pub fn detect_os_label() -> String {
    #[cfg(unix)]
    {
        if let Ok(content) = std::fs::read_to_string("/etc/os-release") {
            let mut id = None;
            let mut ver = None;
            for line in content.lines() {
                if let Some(rest) = line.strip_prefix("ID=") {
                    id = Some(rest.trim_matches(|c| c == '"' || c == '\'').to_string());
                } else if let Some(rest) = line.strip_prefix("VERSION_ID=") {
                    ver = Some(rest.trim_matches(|c| c == '"' || c == '\'').to_string());
                }
            }
            if let Some(id_val) = id {
                return match ver {
                    Some(v) if !v.is_empty() => format!("{id_val} {v}"),
                    _ => id_val,
                };
            }
        }
    }
    std::env::consts::OS.to_string()
}

pub fn query_stdout_size() -> Option<TerminalSize> {
    if !std::io::stdout().is_terminal() {
        return None;
    }

    #[cfg(unix)]
    {
        use std::os::unix::io::AsRawFd;
        let fd = std::io::stdout().as_raw_fd();
        let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
        // SAFETY: `fd` is stdout and `ws` is a valid mutable `libc::winsize` pointer.
        if unsafe { libc::ioctl(fd, libc::TIOCGWINSZ, &mut ws) } == 0
            && ws.ws_col > 0
            && ws.ws_row > 0
        {
            let cell_px_width = (ws.ws_xpixel > 0).then(|| (ws.ws_xpixel / ws.ws_col).max(4));
            let cell_px_height = (ws.ws_ypixel > 0).then(|| (ws.ws_ypixel / ws.ws_row).max(8));
            return Some(TerminalSize {
                cols: ws.ws_col,
                rows: ws.ws_row,
                cell_px_width,
                cell_px_height,
            });
        }
    }

    #[cfg(windows)]
    {
        use std::ffi::c_void;
        use std::os::windows::io::AsRawHandle;

        #[repr(C)]
        struct Coord {
            x: i16,
            y: i16,
        }
        #[repr(C)]
        struct SmallRect {
            left: i16,
            top: i16,
            right: i16,
            bottom: i16,
        }
        #[repr(C)]
        struct ConsoleScreenBufferInfo {
            size: Coord,
            cursor_position: Coord,
            attributes: u16,
            window: SmallRect,
            maximum_window_size: Coord,
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn GetConsoleScreenBufferInfo(
                h_console_output: *mut c_void,
                lp_console_screen_buffer_info: *mut ConsoleScreenBufferInfo,
            ) -> i32;
        }
        let handle = std::io::stdout().as_raw_handle();
        let mut info: ConsoleScreenBufferInfo = unsafe { std::mem::zeroed() };
        // SAFETY: `handle` is stdout console handle and `info` is valid out-pointer.
        if unsafe { GetConsoleScreenBufferInfo(handle, &mut info) } != 0 {
            let cols = (info.window.right - info.window.left + 1).max(1) as u16;
            let rows = (info.window.bottom - info.window.top + 1).max(1) as u16;
            return Some(TerminalSize::from_cols_rows(cols, rows));
        }
    }

    None
}
