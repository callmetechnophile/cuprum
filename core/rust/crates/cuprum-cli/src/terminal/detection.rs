//! Non-blocking terminal capability probing and layered detection logic.

use super::capabilities::{GraphicsProtocol, LiveProbeResult, TerminalCapabilities};
use super::identity::{
    canonical_arch, detect_os_label, query_stdout_size, TerminalIdentity, TerminalSize,
};
use std::collections::HashMap;
use std::io::IsTerminal;

#[derive(Debug, Clone, Default)]
pub struct EnvSnapshot {
    vars: HashMap<String, String>,
}

impl EnvSnapshot {
    pub fn from_process() -> Self {
        Self {
            vars: std::env::vars().collect(),
        }
    }

    pub fn from_pairs<I, K, V>(pairs: I) -> Self
    where
        I: IntoIterator<Item = (K, V)>,
        K: Into<String>,
        V: Into<String>,
    {
        Self {
            vars: pairs
                .into_iter()
                .map(|(k, v)| (k.into(), v.into()))
                .collect(),
        }
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.vars.get(key).map(String::as_str)
    }

    pub fn non_empty(&self, key: &str) -> Option<&str> {
        self.get(key).map(str::trim).filter(|v| !v.is_empty())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProbeConfig {
    pub is_tty: bool,
    pub stdin_is_tty: bool,
    pub allow_interactive_probe: bool,
    pub no_graphics: bool,
    pub json_output: bool,
    pub probe_timeout_ms: u64,
    pub live_size: Option<TerminalSize>,
}

impl ProbeConfig {
    pub fn for_process(no_graphics: bool, json_output: bool) -> Self {
        let is_tty = std::io::stdout().is_terminal();
        let stdin_is_tty = std::io::stdin().is_terminal();
        Self {
            is_tty,
            stdin_is_tty,
            allow_interactive_probe: is_tty && stdin_is_tty && !no_graphics && !json_output,
            no_graphics,
            json_output,
            probe_timeout_ms: 60,
            live_size: query_stdout_size(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalDetection {
    pub identity: TerminalIdentity,
    pub capabilities: TerminalCapabilities,
}

pub fn parse_da1_attrs(raw: &str) -> Vec<u16> {
    let Some(start) = raw.find("\x1b[?") else {
        return Vec::new();
    };
    let tail = &raw[start + 3..];
    let Some(end) = tail.find('c') else {
        return Vec::new();
    };
    tail[..end]
        .split(';')
        .filter_map(|part| part.trim().parse::<u16>().ok())
        .collect()
}

pub fn parse_xtversion(raw: &str) -> Option<String> {
    let start = raw.find("\x1bP>|")?;
    let tail = &raw[start + 4..];
    let end = tail.find("\x1b\\").or_else(|| tail.find('\x07'))?;
    let ver = tail[..end].trim();
    (!ver.is_empty()).then(|| ver.to_string())
}

pub fn parse_kitty_query_ok(raw: &str) -> Option<bool> {
    let idx = raw.find("\x1b_Gi=31")?;
    let tail = &raw[idx..];
    let end = tail.find("\x1b\\")?;
    let frame = &tail[..end];
    if frame.contains(";OK") {
        Some(true)
    } else {
        Some(false)
    }
}

pub fn parse_probe_responses(raw: &str) -> LiveProbeResult {
    LiveProbeResult {
        attempted: true,
        da1_attrs: parse_da1_attrs(raw),
        xtversion: parse_xtversion(raw),
        kitty_query_supported: parse_kitty_query_ok(raw),
    }
}

#[cfg(unix)]
fn poll_tty_until_sentinel(stdin_fd: libc::c_int, timeout_ms: u64, buf: &mut Vec<u8>) {
    use std::time::{Duration, Instant};

    let deadline = Instant::now() + Duration::from_millis(timeout_ms.clamp(15, 200));
    let mut pfd = libc::pollfd {
        fd: stdin_fd,
        events: libc::POLLIN,
        revents: 0,
    };

    loop {
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        let rem_ms = (deadline - now).as_millis().min(200) as libc::c_int;
        pfd.revents = 0;
        // SAFETY: `pfd` points to valid `pollfd` of length 1.
        let rc = unsafe { libc::poll(&mut pfd as *mut libc::pollfd, 1, rem_ms) };
        if rc <= 0 {
            break;
        }
        if (pfd.revents & libc::POLLIN) != 0 {
            let mut chunk = [0u8; 256];
            // SAFETY: reads available bytes into `chunk`.
            let n = unsafe { libc::read(stdin_fd, chunk.as_mut_ptr().cast(), chunk.len()) };
            if n <= 0 {
                break;
            }
            buf.extend_from_slice(&chunk[..n as usize]);
            let text = String::from_utf8_lossy(buf);
            if let Some(pos) = text.find("\x1b[?") {
                if text[pos..].contains('c') {
                    break;
                }
            }
            if buf.len() >= 2048 {
                break;
            }
        }
    }
}

#[cfg(unix)]
fn probe_interactive_tty_unix(timeout_ms: u64, allow_apc_probe: bool) -> LiveProbeResult {
    use std::io::Write;
    use std::os::unix::io::AsRawFd;

    let stdin_fd = std::io::stdin().as_raw_fd();
    let mut orig: libc::termios = unsafe { std::mem::zeroed() };
    // SAFETY: `stdin_fd` is checked `is_terminal` before calling this probe.
    if unsafe { libc::tcgetattr(stdin_fd, &mut orig) } != 0 {
        return LiveProbeResult::default();
    }

    struct TermiosRestore {
        fd: libc::c_int,
        orig: libc::termios,
    }
    impl Drop for TermiosRestore {
        fn drop(&mut self) {
            // SAFETY: restores previously read `termios` on `self.fd`.
            unsafe {
                let _ = libc::tcsetattr(self.fd, libc::TCSAFLUSH, &self.orig);
            }
        }
    }

    let mut raw = orig;
    raw.c_lflag &= !(libc::ICANON | libc::ECHO | libc::ISIG);
    raw.c_iflag &= !(libc::IXON | libc::ICRNL);
    raw.c_cc[libc::VMIN] = 0;
    raw.c_cc[libc::VTIME] = 0;
    // SAFETY: `raw` is derived directly from `orig`.
    if unsafe { libc::tcsetattr(stdin_fd, libc::TCSANOW, &raw) } != 0 {
        return LiveProbeResult::default();
    }
    let _restore = TermiosRestore { fd: stdin_fd, orig };

    // Phase 1: Universal VT query (XTVERSION + DA1) with zero APC sequences.
    {
        let mut out = std::io::stdout().lock();
        let _ = out.write_all(b"\x1b[>0q\x1b[c");
        let _ = out.flush();
    }

    let mut buf = Vec::<u8>::with_capacity(256);
    poll_tty_until_sentinel(stdin_fd, timeout_ms, &mut buf);

    let phase1_str = String::from_utf8_lossy(&buf).into_owned();
    let mut parsed = parse_probe_responses(&phase1_str);

    // Phase 2: Only emit Kitty APC query when an interactive terminal actually responded and
    // either supports Kitty/Konsole/Ghostty/WezTerm or has not yet settled on Kitty capability.
    let xt_lower = parsed
        .xtversion
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();
    let xt_is_kitty_family = xt_lower.starts_with("kitty")
        || xt_lower.starts_with("ghostty")
        || xt_lower.starts_with("wezterm")
        || xt_lower.contains("konsole");

    if allow_apc_probe
        && parsed.kitty_query_supported.is_none()
        && (!parsed.da1_attrs.is_empty() || !xt_lower.is_empty())
        && (xt_is_kitty_family || xt_lower.is_empty())
    {
        let mut buf2 = Vec::<u8>::with_capacity(256);
        {
            let mut out = std::io::stdout().lock();
            let _ = out.write_all(b"\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\\x1b[c");
            let _ = out.flush();
        }
        poll_tty_until_sentinel(stdin_fd, (timeout_ms / 2).max(25), &mut buf2);
        let phase2_str = String::from_utf8_lossy(&buf2);
        if let Some(kq) = parse_kitty_query_ok(&phase2_str) {
            parsed.kitty_query_supported = Some(kq);
        }
    }

    parsed
}

#[cfg(not(unix))]
fn probe_interactive_tty_unix(_timeout_ms: u64, _allow_apc_probe: bool) -> LiveProbeResult {
    LiveProbeResult::default()
}

fn identify_from_xtversion(xtv: &str) -> Option<(String, Option<String>)> {
    let lower = xtv.to_ascii_lowercase();
    let extract_paren = |s: &str| -> Option<String> {
        let open = s.find('(')?;
        let close = s[open + 1..].find(')')?;
        let inner = s[open + 1..open + 1 + close].trim();
        (!inner.is_empty()).then(|| inner.to_string())
    };
    if lower.starts_with("kitty(") {
        return Some(("kitty".to_string(), extract_paren(xtv)));
    }
    if lower.starts_with("ghostty") {
        let ver = extract_paren(xtv).or_else(|| {
            xtv.split_whitespace()
                .nth(1)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
        });
        return Some(("ghostty".to_string(), ver));
    }
    if lower.starts_with("wezterm") {
        let ver = xtv
            .split_whitespace()
            .nth(1)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        return Some(("wezterm".to_string(), ver));
    }
    if lower.starts_with("foot(") {
        return Some(("foot".to_string(), extract_paren(xtv)));
    }
    if lower.starts_with("xterm(") {
        return Some(("xterm".to_string(), extract_paren(xtv)));
    }
    if lower.contains("alacritty") {
        return Some(("alacritty".to_string(), extract_paren(xtv)));
    }
    if lower.contains("konsole") {
        return Some(("konsole".to_string(), extract_paren(xtv)));
    }
    if lower.starts_with("tmux") {
        let ver = extract_paren(xtv).or_else(|| {
            xtv.split_whitespace()
                .nth(1)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
        });
        return Some(("tmux".to_string(), ver));
    }
    None
}

fn sixel_binary_available() -> bool {
    if std::env::var("CUPRUM_DISABLE_SIXEL_BIN").as_deref() == Ok("1") {
        return false;
    }
    if let Ok(explicit) = std::env::var("CUPRUM_IMG2SIXEL_BIN") {
        if !explicit.trim().is_empty() {
            return std::path::Path::new(explicit.trim()).exists();
        }
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            if dir.join("img2sixel").is_file() {
                return true;
            }
        }
    }
    false
}

pub fn detect_terminal_with(
    env: &EnvSnapshot,
    cfg: ProbeConfig,
    precomputed_probe: Option<LiveProbeResult>,
) -> TerminalDetection {
    let term = env.non_empty("TERM").unwrap_or("").to_string();
    let term_lower = term.to_ascii_lowercase();
    let term_program = env.non_empty("TERM_PROGRAM").map(ToString::to_string);
    let term_program_lower = term_program.as_deref().unwrap_or("").to_ascii_lowercase();

    let ssh_session = env.non_empty("SSH_CONNECTION").is_some()
        || env.non_empty("SSH_CLIENT").is_some()
        || env.non_empty("SSH_TTY").is_some();
    let tmux_session = env.non_empty("TMUX").is_some() || term_lower.starts_with("tmux");
    let zellij_session =
        env.non_empty("ZELLIJ").is_some() || env.non_empty("ZELLIJ_SESSION_NAME").is_some();
    let inside_screen = !tmux_session && term_lower.starts_with("screen");
    let multiplexer = if tmux_session {
        Some("tmux".to_string())
    } else if zellij_session {
        Some("zellij".to_string())
    } else if inside_screen {
        Some("screen".to_string())
    } else {
        None
    };

    let is_dumb = term_lower == "dumb";
    let no_color = is_dumb
        || env.non_empty("NO_COLOR").is_some()
        || env.non_empty("CLICOLOR").is_some_and(|v| v == "0");

    let utf8_supported = if is_dumb {
        false
    } else {
        match env
            .non_empty("LC_ALL")
            .or_else(|| env.non_empty("LC_CTYPE"))
            .or_else(|| env.non_empty("LANG"))
        {
            Some(loc) => {
                let lower = loc.to_ascii_lowercase();
                lower.contains("utf-8") || lower.contains("utf8")
            }
            None => true,
        }
    };

    let cols = cfg
        .live_size
        .map(|s| s.cols)
        .or_else(|| env.non_empty("COLUMNS").and_then(|v| v.parse::<u16>().ok()))
        .filter(|&c| c > 0)
        .unwrap_or(80);
    let rows = cfg
        .live_size
        .map(|s| s.rows)
        .or_else(|| env.non_empty("LINES").and_then(|v| v.parse::<u16>().ok()))
        .filter(|&r| r > 0)
        .unwrap_or(24);
    let live_cell = cfg
        .live_size
        .map(|s| (s.cell_px_width, s.cell_px_height))
        .unwrap_or((None, None));
    let dimensions = TerminalSize {
        cols,
        rows,
        cell_px_width: live_cell.0,
        cell_px_height: live_cell.1,
    };

    let force_kitty = env.non_empty("CUPRUM_FORCE_KITTY_GRAPHICS") == Some("1");
    let disable_kitty = env.non_empty("CUPRUM_DISABLE_KITTY_GRAPHICS") == Some("1");
    let disable_probe = env.non_empty("CUPRUM_TERMINAL_PROBE") == Some("0");

    let allow_apc_probe = (!tmux_session && !zellij_session && !inside_screen)
        || env.non_empty("CUPRUM_PROBE_MUX_KITTY") == Some("1");

    let live_probe = if let Some(p) = precomputed_probe {
        p
    } else if cfg.allow_interactive_probe
        && !disable_probe
        && !disable_kitty
        && !force_kitty
        && !is_dumb
        && !no_color
    {
        probe_interactive_tty_unix(cfg.probe_timeout_ms, allow_apc_probe)
    } else {
        LiveProbeResult::default()
    };

    // Resolve terminal emulator identity + version carefully without guessing.
    let xt_ident = live_probe
        .xtversion
        .as_deref()
        .and_then(identify_from_xtversion);

    let (program, mut version) = if tmux_session {
        (
            "tmux".to_string(),
            xt_ident
                .as_ref()
                .and_then(|(p, v)| (p == "tmux").then(|| v.clone()).flatten()),
        )
    } else if zellij_session {
        (
            "zellij".to_string(),
            xt_ident
                .as_ref()
                .and_then(|(p, v)| (p == "zellij").then(|| v.clone()).flatten()),
        )
    } else if inside_screen {
        ("screen".to_string(), None)
    } else if env.non_empty("KITTY_WINDOW_ID").is_some()
        || env.non_empty("KITTY_PID").is_some()
        || term_lower == "xterm-kitty"
    {
        (
            "kitty".to_string(),
            xt_ident
                .as_ref()
                .and_then(|(p, v)| (p == "kitty").then(|| v.clone()).flatten()),
        )
    } else if env.non_empty("GHOSTTY_RESOURCES_DIR").is_some()
        || term_lower == "xterm-ghostty"
        || term_program_lower == "ghostty"
    {
        (
            "ghostty".to_string(),
            env.non_empty("TERM_PROGRAM_VERSION")
                .map(ToString::to_string)
                .or_else(|| {
                    xt_ident
                        .as_ref()
                        .and_then(|(p, v)| (p == "ghostty").then(|| v.clone()).flatten())
                }),
        )
    } else if env.non_empty("WEZTERM_EXECUTABLE").is_some()
        || env.non_empty("WEZTERM_PANE").is_some()
        || term_program_lower == "wezterm"
    {
        (
            "wezterm".to_string(),
            env.non_empty("TERM_PROGRAM_VERSION")
                .map(ToString::to_string)
                .or_else(|| {
                    xt_ident
                        .as_ref()
                        .and_then(|(p, v)| (p == "wezterm").then(|| v.clone()).flatten())
                }),
        )
    } else if term_program_lower == "vscode"
        || env.non_empty("VSCODE_INJECTION").is_some()
        || env.non_empty("VSCODE_PID").is_some()
    {
        (
            "vscode".to_string(),
            env.non_empty("TERM_PROGRAM_VERSION")
                .map(ToString::to_string),
        )
    } else if let Some(kv) = env.non_empty("KONSOLE_VERSION") {
        ("konsole".to_string(), Some(kv.to_string()))
    } else if env.non_empty("KONSOLE_DBUS_SESSION").is_some() {
        (
            "konsole".to_string(),
            xt_ident
                .as_ref()
                .and_then(|(p, v)| (p == "konsole").then(|| v.clone()).flatten()),
        )
    } else if env.non_empty("GNOME_TERMINAL_SCREEN").is_some()
        || env.non_empty("GNOME_TERMINAL_SERVICE").is_some()
    {
        (
            "gnome-terminal".to_string(),
            env.non_empty("VTE_VERSION").map(|v| format!("VTE {v}")),
        )
    } else if env.non_empty("ALACRITTY_WINDOW_ID").is_some()
        || env.non_empty("ALACRITTY_SOCKET").is_some()
        || term_lower.starts_with("alacritty")
    {
        ("alacritty".to_string(), None)
    } else if term_lower == "foot" || term_lower.starts_with("foot-") {
        (
            "foot".to_string(),
            xt_ident
                .as_ref()
                .and_then(|(p, v)| (p == "foot").then(|| v.clone()).flatten()),
        )
    } else if env.non_empty("WT_SESSION").is_some() {
        ("windows-terminal".to_string(), None)
    } else if term_program_lower == "iterm.app" {
        (
            "iterm2".to_string(),
            env.non_empty("TERM_PROGRAM_VERSION")
                .map(ToString::to_string),
        )
    } else if let Some((xp, xv)) = xt_ident.clone() {
        (xp, xv)
    } else if env.non_empty("XTERM_VERSION").is_some() || term_lower.starts_with("xterm") {
        if !cfg.is_tty && env.non_empty("XTERM_VERSION").is_none() && term_program.is_none() {
            ("headless".to_string(), None)
        } else {
            (
                "xterm".to_string(),
                env.non_empty("XTERM_VERSION").map(ToString::to_string),
            )
        }
    } else if !cfg.is_tty {
        ("headless".to_string(), None)
    } else {
        (
            "unknown".to_string(),
            env.non_empty("TERM_PROGRAM_VERSION")
                .map(ToString::to_string),
        )
    };

    if version.is_none() {
        version = env
            .non_empty("TERM_PROGRAM_VERSION")
            .map(ToString::to_string);
    }

    let colorterm = env
        .non_empty("COLORTERM")
        .unwrap_or("")
        .to_ascii_lowercase();
    let true_color = !no_color
        && (colorterm == "truecolor"
            || colorterm == "24bit"
            || matches!(
                program.as_str(),
                "kitty"
                    | "ghostty"
                    | "wezterm"
                    | "foot"
                    | "alacritty"
                    | "konsole"
                    | "gnome-terminal"
                    | "vscode"
                    | "windows-terminal"
                    | "iterm2"
            ));

    let fallback_protocol = if cfg.is_tty && !no_color && utf8_supported && !is_dumb {
        GraphicsProtocol::AnsiUnicode
    } else {
        GraphicsProtocol::Ascii
    };

    let inside_multiplexer = tmux_session || zellij_session || inside_screen;

    // Protocol selection rules:
    // 1. JSON / --no-graphics / non-TTY / disabled -> no graphics (unless legacy test CUPRUM_FORCE_KITTY_GRAPHICS=1 without --no-graphics).
    // 2. Inside tmux / Zellij / screen -> require verified live probe AND never trust leaked outer env vars.
    // 3. Over SSH -> require verified live probe (unless forced in legacy tests).
    // 4. Native Kitty/Ghostty/WezTerm -> Kitty when live probe confirmed (or TTY env matches without contradictory probe fail).
    // 5. iTerm2 / WezTerm explicit override (`CUPRUM_PREFERRED_GRAPHICS=iterm2`) or iTerm2 terminal -> Iterm2.
    // 6. Sixel when live DA1 includes attr 4 (or `foot`/vt340 explicit Sixel confirmed) and `img2sixel` is installed.
    let preferred = env
        .non_empty("CUPRUM_PREFERRED_GRAPHICS")
        .map(str::to_ascii_lowercase);

    let mut kitty_graphics = false;
    let mut iterm2_graphics = false;
    let mut sixel_graphics = false;

    if !cfg.no_graphics && !cfg.json_output && !is_dumb {
        if force_kitty && !disable_kitty {
            kitty_graphics = true;
        } else if cfg.is_tty && !disable_kitty {
            let kitty_probe_ok = live_probe.kitty_query_supported;
            let da1_has_sixel = live_probe.da1_attrs.contains(&4);
            let env_kitty_cap = matches!(program.as_str(), "kitty" | "ghostty" | "wezterm");
            let env_iterm2_cap = matches!(program.as_str(), "wezterm" | "iterm2");

            if inside_multiplexer {
                // Inside tmux/zellij/screen, never emit raw graphics from leaked env vars or
                // unconditional multiplexer DA1(;4) flags unless round-trip Kitty OK or explicit Sixel preference.
                if kitty_probe_ok == Some(true) {
                    kitty_graphics = true;
                } else if preferred.as_deref() == Some("sixel")
                    && da1_has_sixel
                    && sixel_binary_available()
                {
                    sixel_graphics = true;
                }
            } else if ssh_session {
                if kitty_probe_ok == Some(true) {
                    kitty_graphics = true;
                } else if da1_has_sixel && sixel_binary_available() {
                    sixel_graphics = true;
                }
            } else {
                kitty_graphics = match kitty_probe_ok {
                    Some(true) => true,
                    Some(false) => false,
                    None => env_kitty_cap && !live_probe.attempted,
                };
                if env_iterm2_cap && kitty_probe_ok != Some(false) {
                    iterm2_graphics = true;
                }
                if da1_has_sixel && sixel_binary_available() {
                    sixel_graphics = true;
                }
            }
        }
    }

    let (selected_protocol, selection_reason) = if cfg.no_graphics {
        (
            fallback_protocol,
            "Disabled via --no-graphics flag".to_string(),
        )
    } else if !cfg.is_tty && !force_kitty {
        (
            fallback_protocol,
            "Non-TTY / piped output: graphics suppressed".to_string(),
        )
    } else if force_kitty && !disable_kitty {
        (
            GraphicsProtocol::Kitty,
            "Forced via CUPRUM_FORCE_KITTY_GRAPHICS=1".to_string(),
        )
    } else if inside_multiplexer && !kitty_graphics && !sixel_graphics {
        (
            fallback_protocol,
            format!(
                "Terminal multiplexer `{}` without verified graphics passthrough: using safe fallback",
                multiplexer.as_deref().unwrap_or("mux")
            ),
        )
    } else if ssh_session && !kitty_graphics && !sixel_graphics {
        (
            fallback_protocol,
            "SSH session without confirmed graphics capability probe: using safe fallback"
                .to_string(),
        )
    } else if preferred.as_deref() == Some("sixel") && sixel_graphics {
        (
            GraphicsProtocol::Sixel,
            "Sixel selected per preference after DA1(;4) and img2sixel verification".to_string(),
        )
    } else if preferred.as_deref() == Some("iterm2") && iterm2_graphics {
        (
            GraphicsProtocol::Iterm2,
            format!("iTerm2 OSC 1337 selected per preference on `{program}`"),
        )
    } else if kitty_graphics {
        let how = if live_probe.kitty_query_supported == Some(true) {
            "verified by live Kitty APC query"
        } else {
            "matched terminal environment signature"
        };
        (
            GraphicsProtocol::Kitty,
            format!("Kitty Graphics Protocol enabled for `{program}` ({how})"),
        )
    } else if iterm2_graphics {
        (
            GraphicsProtocol::Iterm2,
            format!("iTerm2 OSC 1337 enabled for `{program}`"),
        )
    } else if sixel_graphics {
        (
            GraphicsProtocol::Sixel,
            format!("Sixel protocol enabled via DA1(;4) and img2sixel on `{program}`"),
        )
    } else {
        let reason = match fallback_protocol {
            GraphicsProtocol::Ascii => {
                "ASCII-only fallback (NO_COLOR, TERM=dumb, or non-UTF-8 locale)".to_string()
            }
            GraphicsProtocol::AnsiUnicode => {
                format!("ANSI/Unicode fallback for `{program}` (no graphics protocol verified)")
            }
            _ => "Fallback selected".to_string(),
        };
        (fallback_protocol, reason)
    };

    let identity = TerminalIdentity {
        program,
        version,
        term,
        term_program,
        os: detect_os_label(),
        arch: canonical_arch().to_string(),
        is_tty: cfg.is_tty,
        stdin_is_tty: cfg.stdin_is_tty,
        dimensions,
        true_color,
        utf8_supported,
        no_color,
        is_dumb,
        ssh_session,
        tmux_session,
        zellij_session,
        inside_screen,
        multiplexer,
        wsl_distro: env.non_empty("WSL_DISTRO_NAME").map(ToString::to_string),
    };

    let capabilities = TerminalCapabilities {
        kitty_graphics,
        iterm2_graphics,
        sixel_graphics,
        true_color,
        unicode: utf8_supported,
        selected_protocol,
        fallback_protocol,
        selection_reason,
        live_probe,
    };

    TerminalDetection {
        identity,
        capabilities,
    }
}

pub fn detect_terminal(no_graphics: bool, json_output: bool) -> TerminalDetection {
    let env = EnvSnapshot::from_process();
    let cfg = ProbeConfig::for_process(no_graphics, json_output);
    detect_terminal_with(&env, cfg, None)
}
