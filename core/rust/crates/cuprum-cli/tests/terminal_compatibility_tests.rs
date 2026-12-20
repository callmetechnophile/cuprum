use cuprum_cli::activation::{ActivationExternalServiceState, ActivationOptions, ActivationReport};
use cuprum_cli::terminal::capabilities::{GraphicsProtocol, LiveProbeResult};
use cuprum_cli::terminal::detection::{
    detect_terminal_with, parse_probe_responses, EnvSnapshot, ProbeConfig,
};
use cuprum_cli::terminal::fallback::format_fallback_banner_for_width;
use cuprum_cli::terminal::identity::TerminalSize;
use cuprum_cli::terminal::protocols::iterm2::render_iterm2_logo_for_size;
use cuprum_cli::terminal::protocols::kitty::render_kitty_logo_for_size;
use cuprum_cli::terminal::protocols::{base64_encode, fit_icon_cells, png_dimensions};
use cuprum_cli::terminal::renderer::{render_activation_with_detection, render_branding_with};
use cuprum_cli::terminal::{TerminalActivationSummary, CUPRUM_ICON_PNG};
use serde_json::Value;

fn sample_report() -> ActivationReport {
    ActivationReport {
        activated: true,
        application: "cuprum".to_string(),
        version: "0.1.0".to_string(),
        daemon_state: "running (started)".to_string(),
        daemon_already_running: false,
        stale_socket_recovered: false,
        startup_method: "detached_process".to_string(),
        endpoint: "/run/cuprum/cuprum.sock".to_string(),
        session_id: "sess-term-qual".to_string(),
        workspace_root: "/home/devgenius/Cuprum".to_string(),
        workspace_source: "CUPRUM_HOME".to_string(),
        execution_environment: "debian 13".to_string(),
        host_architecture: "amd64".to_string(),
        tools_loaded: 138,
        schema_version: 11,
        podman_available: true,
        buildah_available: true,
        rootless_runtime_status: "PASS".to_string(),
        rootless_runtime_detail: "podman=true, buildah=true, skopeo=true".to_string(),
        google_drive: ActivationExternalServiceState {
            status: "NOT CONFIGURED".to_string(),
            detail: "local-first mode active".to_string(),
        },
        google_colab: ActivationExternalServiceState {
            status: "NOT CONFIGURED".to_string(),
            detail: "not authenticated".to_string(),
        },
        updates_available: 0,
        terminal: None,
    }
}

fn tty_probe_cfg(cols: u16, rows: u16, no_graphics: bool, json_output: bool) -> ProbeConfig {
    ProbeConfig {
        is_tty: true,
        stdin_is_tty: true,
        allow_interactive_probe: false,
        no_graphics,
        json_output,
        probe_timeout_ms: 0,
        live_size: Some(TerminalSize::from_cols_rows(cols, rows)),
    }
}

#[test]
fn detects_major_terminal_emulators_and_versions_accurately() {
    let cases = [
        (
            vec![
                ("TERM", "xterm-kitty"),
                ("KITTY_WINDOW_ID", "1"),
                ("COLORTERM", "truecolor"),
            ],
            Some("\x1b_Gi=31;OK\x1b\\\x1bP>|kitty(0.41.1)\x1b\\\x1b[?62;c"),
            "kitty",
            Some("0.41.1"),
            GraphicsProtocol::Kitty,
        ),
        (
            vec![
                ("TERM", "xterm-ghostty"),
                ("GHOSTTY_RESOURCES_DIR", "/usr/share/ghostty"),
                ("TERM_PROGRAM", "ghostty"),
                ("TERM_PROGRAM_VERSION", "1.1.3"),
            ],
            Some("\x1b_Gi=31;OK\x1b\\\x1bP>|ghostty 1.1.3\x1b\\\x1b[?62;22c"),
            "ghostty",
            Some("1.1.3"),
            GraphicsProtocol::Kitty,
        ),
        (
            vec![
                ("TERM", "xterm-256color"),
                ("TERM_PROGRAM", "WezTerm"),
                ("TERM_PROGRAM_VERSION", "20240203-110809-5046fc22"),
                ("WEZTERM_PANE", "0"),
            ],
            Some("\x1b_Gi=31;OK\x1b\\\x1bP>|WezTerm 20240203-110809-5046fc22\x1b\\\x1b[?65;4c"),
            "wezterm",
            Some("20240203-110809-5046fc22"),
            GraphicsProtocol::Kitty,
        ),
        (
            vec![
                ("TERM", "xterm-256color"),
                ("GNOME_TERMINAL_SCREEN", "/org/gnome/Terminal/screen/1"),
                ("VTE_VERSION", "8002"),
                ("COLORTERM", "truecolor"),
            ],
            Some("\x1b[?65;1;9c"),
            "gnome-terminal",
            Some("VTE 8002"),
            GraphicsProtocol::AnsiUnicode,
        ),
        (
            vec![
                ("TERM", "xterm-256color"),
                ("KONSOLE_VERSION", "250402"),
                ("COLORTERM", "truecolor"),
            ],
            Some("\x1b[?62;1;2;c"),
            "konsole",
            Some("250402"),
            GraphicsProtocol::AnsiUnicode,
        ),
        (
            vec![("TERM", "xterm-256color"), ("XTERM_VERSION", "XTerm(398)")],
            Some("\x1bP>|XTerm(398)\x1b\\\x1b[?63;1;2c"),
            "xterm",
            Some("398"),
            GraphicsProtocol::AnsiUnicode,
        ),
        (
            vec![
                ("TERM", "alacritty"),
                ("ALACRITTY_WINDOW_ID", "42"),
                ("COLORTERM", "truecolor"),
            ],
            Some("\x1b[?6c"),
            "alacritty",
            None,
            GraphicsProtocol::AnsiUnicode,
        ),
        (
            vec![("TERM", "foot"), ("COLORTERM", "truecolor")],
            Some("\x1bP>|foot(1.21.0)\x1b\\\x1b[?62;c"),
            "foot",
            Some("1.21.0"),
            GraphicsProtocol::AnsiUnicode,
        ),
        (
            vec![
                ("TERM", "xterm-256color"),
                ("TERM_PROGRAM", "vscode"),
                ("TERM_PROGRAM_VERSION", "1.100.2"),
                ("COLORTERM", "truecolor"),
            ],
            Some("\x1b[?61;1;6;c"),
            "vscode",
            Some("1.100.2"),
            GraphicsProtocol::AnsiUnicode,
        ),
        (
            vec![("TERM", "vt100"), ("LANG", "C")],
            None,
            "unknown",
            None,
            GraphicsProtocol::Ascii,
        ),
    ];

    for (vars, raw_probe, expected_prog, expected_ver, expected_proto) in cases {
        let env = EnvSnapshot::from_pairs(vars);
        let probe = raw_probe.map(parse_probe_responses);
        let det = detect_terminal_with(&env, tty_probe_cfg(100, 30, false, false), probe);
        assert_eq!(det.identity.program, expected_prog);
        assert_eq!(det.identity.version.as_deref(), expected_ver);
        assert_eq!(det.capabilities.selected_protocol, expected_proto);
    }
}

#[test]
fn multiplexer_and_ssh_prevent_false_graphics_detection() {
    // Leaked KITTY_WINDOW_ID / TERM inside tmux must NOT blindly emit Kitty graphics
    let tmux_env = EnvSnapshot::from_pairs([
        ("TERM", "tmux-256color"),
        ("TMUX", "/tmp/tmux-1000/default,101,0"),
        ("KITTY_WINDOW_ID", "1"),
        ("TERM_PROGRAM", "WezTerm"),
        ("COLORTERM", "truecolor"),
    ]);
    let tmux_det = detect_terminal_with(
        &tmux_env,
        tty_probe_cfg(100, 30, false, false),
        Some(LiveProbeResult {
            attempted: true,
            da1_attrs: vec![62, 1, 2, 4],
            xtversion: Some("tmux 3.5a".to_string()),
            kitty_query_supported: None,
        }),
    );
    assert!(tmux_det.identity.tmux_session);
    assert_eq!(tmux_det.identity.program, "tmux");
    assert_eq!(tmux_det.identity.version.as_deref(), Some("3.5a"));
    assert_eq!(tmux_det.identity.multiplexer.as_deref(), Some("tmux"));
    assert_eq!(
        tmux_det.capabilities.selected_protocol,
        GraphicsProtocol::AnsiUnicode
    );

    // Leaked xterm-kitty inside Zellij without verified probe must fall back safely
    let zellij_env = EnvSnapshot::from_pairs([
        ("TERM", "xterm-kitty"),
        ("ZELLIJ", "0"),
        ("ZELLIJ_SESSION_NAME", "workstation"),
    ]);
    let zellij_det = detect_terminal_with(&zellij_env, tty_probe_cfg(100, 30, false, false), None);
    assert!(zellij_det.identity.zellij_session);
    assert_eq!(zellij_det.identity.multiplexer.as_deref(), Some("zellij"));
    assert_eq!(
        zellij_det.capabilities.selected_protocol,
        GraphicsProtocol::AnsiUnicode
    );

    // Over SSH without verified live probe, TERM=xterm-kitty does not assume graphics
    let ssh_unverified = EnvSnapshot::from_pairs([
        ("TERM", "xterm-kitty"),
        ("SSH_CONNECTION", "10.0.0.2 51122 10.0.0.5 22"),
        ("SSH_TTY", "/dev/pts/3"),
    ]);
    let ssh_det = detect_terminal_with(&ssh_unverified, tty_probe_cfg(100, 30, false, false), None);
    assert!(ssh_det.identity.ssh_session);
    assert_eq!(
        ssh_det.capabilities.selected_protocol,
        GraphicsProtocol::AnsiUnicode
    );

    // Over SSH WITH confirmed Kitty live query response, Kitty graphics IS permitted
    let ssh_verified = detect_terminal_with(
        &ssh_unverified,
        tty_probe_cfg(100, 30, false, false),
        Some(LiveProbeResult {
            attempted: true,
            da1_attrs: vec![62, 22],
            xtversion: Some("kitty(0.41.1)".to_string()),
            kitty_query_supported: Some(true),
        }),
    );
    assert_eq!(
        ssh_verified.capabilities.selected_protocol,
        GraphicsProtocol::Kitty
    );
}

#[test]
fn validates_kitty_iterm2_sixel_selection_and_payloads() {
    // 1. Kitty payload chunking, APC terminators, and aspect-bounded sizing
    let mut kitty_out = Vec::new();
    render_kitty_logo_for_size(
        &mut kitty_out,
        TerminalSize::from_cols_rows(28, 16),
        "0.1.0",
    )
    .unwrap();
    let kitty_str = String::from_utf8(kitty_out).unwrap();
    assert!(kitty_str.contains("\x1b_Ga=T,f=100,c=16,r="));
    assert!(kitty_str.contains("q=2,m=1;"));
    assert!(kitty_str.contains("\x1b_Gm=0;"));
    assert!(kitty_str.contains("cuprum"));
    let expected_b64 = base64_encode(CUPRUM_ICON_PNG);
    let mut reconstructed = String::new();
    for frame in kitty_str.split("\x1b\\") {
        let g_start = frame.find("\x1b_G").map(|i| &frame[i..]);
        if let Some(g) = g_start {
            if let Some((_, payload)) = g.split_once(';') {
                reconstructed.push_str(payload);
            }
        }
    }
    assert_eq!(reconstructed, expected_b64);

    // 2. iTerm2 OSC 1337 backend selection & payload on WezTerm preference
    let wez_env = EnvSnapshot::from_pairs([
        ("TERM", "xterm-256color"),
        ("TERM_PROGRAM", "WezTerm"),
        ("CUPRUM_PREFERRED_GRAPHICS", "iterm2"),
    ]);
    let wez_det = detect_terminal_with(&wez_env, tty_probe_cfg(100, 30, false, false), None);
    assert_eq!(
        wez_det.capabilities.selected_protocol,
        GraphicsProtocol::Iterm2
    );
    let mut iterm_out = Vec::new();
    render_iterm2_logo_for_size(
        &mut iterm_out,
        TerminalSize::from_cols_rows(100, 30),
        "0.1.0",
    )
    .unwrap();
    let iterm_str = String::from_utf8(iterm_out).unwrap();
    assert!(iterm_str.contains("\x1b]1337;File="));
    assert!(iterm_str.contains(&format!("size={};inline=1;", CUPRUM_ICON_PNG.len())));
    assert!(iterm_str.contains("\x07"));
    assert!(iterm_str.contains(&expected_b64));
    assert!(iterm_str.contains("cuprum"));

    // 3. Sixel requires DA1 attribute 4 AND falls back safely if img2sixel absent
    let foot_env = EnvSnapshot::from_pairs([("TERM", "foot"), ("COLORTERM", "truecolor")]);
    let foot_no_sixel = detect_terminal_with(
        &foot_env,
        tty_probe_cfg(100, 30, false, false),
        Some(LiveProbeResult {
            attempted: true,
            da1_attrs: vec![62, 22],
            xtversion: Some("foot(1.21.0)".to_string()),
            kitty_query_supported: Some(false),
        }),
    );
    assert!(!foot_no_sixel.capabilities.sixel_graphics);
    assert_eq!(
        foot_no_sixel.capabilities.selected_protocol,
        GraphicsProtocol::AnsiUnicode
    );

    // Force unreachable img2sixel via rendering dispatch to verify automatic fallback from Sixel
    let mut caps = foot_no_sixel.capabilities.clone();
    caps.sixel_graphics = true;
    caps.selected_protocol = GraphicsProtocol::Sixel;
    let prev = std::env::var_os("CUPRUM_DISABLE_SIXEL_BIN");
    std::env::set_var("CUPRUM_DISABLE_SIXEL_BIN", "1");
    let mut sx_fallback = Vec::new();
    let emitted = render_branding_with(
        &mut sx_fallback,
        "0.1.0",
        TerminalSize::from_cols_rows(80, 24),
        &caps,
    )
    .unwrap();
    match prev {
        Some(v) => std::env::set_var("CUPRUM_DISABLE_SIXEL_BIN", v),
        None => std::env::remove_var("CUPRUM_DISABLE_SIXEL_BIN"),
    }
    assert_eq!(emitted, GraphicsProtocol::AnsiUnicode);
    let sx_str = String::from_utf8(sx_fallback).unwrap();
    assert!(!sx_str.contains("\x1bP"));
    assert!(sx_str.contains("CUPRUM"));
}

#[test]
fn verifies_responsive_resizing_ascii_nontty_no_graphics_and_json_purity() {
    let (w, h) = png_dimensions(CUPRUM_ICON_PNG).unwrap();
    assert_eq!((w, h), (1024, 935));

    // Narrow, compact, normal, wide dimensions keep graphic cells & fallback lines inside bounds
    for (cols, rows) in [(24u16, 12u16), (44, 18), (80, 24), (160, 50)] {
        let (c, r) = fit_icon_cells(cols, rows, CUPRUM_ICON_PNG).unwrap();
        assert!(
            c < usize::from(cols),
            "icon cols {c} must fit within {cols}"
        );
        assert!((1..=10).contains(&r));

        let ansi_box = format_fallback_banner_for_width("0.1.0", true, true, cols);
        let ascii_box = format_fallback_banner_for_width("0.1.0", false, false, cols);
        assert!(!ascii_box.contains('\x1b'));
        for line in ascii_box.lines() {
            assert!(
                line.chars().count() <= usize::from(cols),
                "ASCII line width {} exceeded cols {cols}: {line}",
                line.chars().count()
            );
        }
        assert!(!ansi_box.is_empty());
    }

    // NO_COLOR and TERM=dumb use pure ASCII
    let no_color_env = EnvSnapshot::from_pairs([("TERM", "xterm-256color"), ("NO_COLOR", "1")]);
    let nc_det = detect_terminal_with(&no_color_env, tty_probe_cfg(80, 24, false, false), None);
    assert_eq!(
        nc_det.capabilities.selected_protocol,
        GraphicsProtocol::Ascii
    );

    let dumb_env = EnvSnapshot::from_pairs([("TERM", "dumb")]);
    let dumb_det = detect_terminal_with(&dumb_env, tty_probe_cfg(80, 24, false, false), None);
    assert_eq!(
        dumb_det.capabilities.selected_protocol,
        GraphicsProtocol::Ascii
    );

    // Non-TTY / piped output contains ZERO graphics sequences even inside Kitty env
    let kitty_env = EnvSnapshot::from_pairs([
        ("TERM", "xterm-kitty"),
        ("KITTY_WINDOW_ID", "1"),
        ("COLORTERM", "truecolor"),
    ]);
    let piped_det = detect_terminal_with(
        &kitty_env,
        ProbeConfig {
            is_tty: false,
            stdin_is_tty: false,
            allow_interactive_probe: false,
            no_graphics: false,
            json_output: false,
            probe_timeout_ms: 0,
            live_size: None,
        },
        None,
    );
    assert_eq!(
        piped_det.capabilities.selected_protocol,
        GraphicsProtocol::Ascii
    );
    let mut rep = sample_report();
    rep.terminal = Some(TerminalActivationSummary::from_detection(&piped_det));
    let mut piped_buf = Vec::new();
    render_activation_with_detection(
        &mut piped_buf,
        &rep,
        &ActivationOptions::default(),
        &piped_det,
    )
    .unwrap();
    let piped_str = String::from_utf8(piped_buf).unwrap();
    assert!(
        !piped_str.contains('\x1b'),
        "piped output must have no ESC: {piped_str}"
    );

    // --no-graphics suppresses graphics even on Kitty TTY
    let ng_det = detect_terminal_with(&kitty_env, tty_probe_cfg(80, 24, true, false), None);
    assert_eq!(
        ng_det.capabilities.selected_protocol,
        GraphicsProtocol::AnsiUnicode
    );

    // --json produces valid single JSON document with zero escape codes
    let mut json_buf = Vec::new();
    render_activation_with_detection(
        &mut json_buf,
        &rep,
        &ActivationOptions {
            json_output: true,
            ..Default::default()
        },
        &ng_det,
    )
    .unwrap();
    let json_str = String::from_utf8(json_buf).unwrap();
    assert!(!json_str.contains('\x1b'));
    let parsed: Value = serde_json::from_str(&json_str).expect("valid pure JSON");
    assert_eq!(parsed["activated"], true);
    assert!(parsed["terminal"]["program"].is_string());
}

#[cfg(unix)]
#[test]
fn unix_pty_probe_detects_size_handles_timeout_and_parses_live_terminal_responses() {
    use std::io::{Read, Write};
    use std::os::unix::io::{AsRawFd, FromRawFd};
    use std::os::unix::process::CommandExt;
    use std::path::PathBuf;
    use std::process::Command;
    use uuid::Uuid;

    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("..")
        .join("..")
        .canonicalize()
        .unwrap();
    let cli_bin = PathBuf::from(env!("CARGO_BIN_EXE_cuprum"));
    let daemon_bin = cli_bin.parent().unwrap().join("cuprumd");
    if !daemon_bin.exists() {
        let manifest = repo_root.join("core").join("rust").join("Cargo.toml");
        let st = Command::new("cargo")
            .args([
                "build",
                "--manifest-path",
                &manifest.display().to_string(),
                "-p",
                "ipc-server",
                "--bin",
                "cuprumd",
                "--locked",
            ])
            .status()
            .unwrap();
        assert!(st.success());
    }

    let tmp = std::env::temp_dir().join(format!("cuprum-pty-{}", Uuid::new_v4()));
    let state_dir = tmp.join("state");
    std::fs::create_dir_all(&state_dir).unwrap();
    let sock_path = tmp.join("cuprum.sock");
    let sqlite_path = tmp.join("registry.sqlite");

    let run_in_pty = |cols: u16,
                      rows: u16,
                      term_env: &[(&str, &str)],
                      args: &[&str],
                      responder_payload: Option<&'static [u8]>|
     -> (i32, String) {
        let mut master_fd: libc::c_int = -1;
        let mut slave_fd: libc::c_int = -1;
        let ws = libc::winsize {
            ws_row: rows,
            ws_col: cols,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        let rc = unsafe {
            libc::openpty(
                &mut master_fd,
                &mut slave_fd,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &ws,
            )
        };
        assert_eq!(rc, 0, "openpty must succeed");
        unsafe {
            libc::fcntl(master_fd, libc::F_SETFD, libc::FD_CLOEXEC);
            libc::fcntl(slave_fd, libc::F_SETFD, libc::FD_CLOEXEC);
        }

        let mut master = unsafe { std::fs::File::from_raw_fd(master_fd) };
        let slave = unsafe { std::fs::File::from_raw_fd(slave_fd) };
        let slave_in = slave.try_clone().unwrap();
        let slave_out = slave.try_clone().unwrap();
        let slave_err = slave.try_clone().unwrap();

        let mut cmd = Command::new(&cli_bin);
        cmd.current_dir(&repo_root)
            .args(["--socket", &sock_path.display().to_string()])
            .args(args)
            .env("CUPRUM_HOME", &repo_root)
            .env("CUPRUM_STATE_HOME", &state_dir)
            .env("CUPRUM_SQLITE_PATH", &sqlite_path)
            .env("CUPRUM_DAEMON_BIN", &daemon_bin)
            .env("CUPRUM_DISABLE_SYSTEMD", "1")
            .env("CUPRUM_ACTIVATE_TEST_ALLOW_NON_DEBIAN", "1")
            .env("CUPRUM_ACTIVATE_TEST_ALLOW_DEGRADED_PODMAN", "1")
            .env("CUPRUM_SKIP_FIRST_RUN_WEB", "1")
            .env_remove("CUPRUM_FORCE_KITTY_GRAPHICS")
            .env_remove("CUPRUM_DISABLE_KITTY_GRAPHICS")
            .env_remove("TMUX")
            .env_remove("ZELLIJ")
            .env_remove("SSH_CONNECTION")
            .env_remove("SSH_CLIENT")
            .env_remove("SSH_TTY")
            .stdin(slave_in)
            .stdout(slave_out)
            .stderr(slave_err);
        // CI containers (`debian:trixie-slim`) run as uid=0; opt into the explicit root test flag.
        if unsafe { libc::geteuid() } == 0 {
            cmd.env("CUPRUM_ALLOW_ROOT_DAEMON", "1");
        }
        for (k, v) in term_env {
            cmd.env(k, v);
        }
        unsafe {
            let sfd = slave.as_raw_fd();
            cmd.pre_exec(move || {
                libc::setsid();
                libc::ioctl(sfd, libc::TIOCSCTTY, 0);
                Ok(())
            });
        }
        let mut child = cmd.spawn().unwrap();
        drop(cmd);
        drop(slave);

        let reader_handle = std::thread::spawn(move || {
            let mut buf = Vec::new();
            let mut tmp_buf = [0u8; 512];
            let mut responded = false;
            loop {
                let mut pfd = libc::pollfd {
                    fd: master.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                };
                let pr = unsafe { libc::poll(&mut pfd, 1, 200) };
                if pr > 0 && (pfd.revents & libc::POLLIN) != 0 {
                    match master.read(&mut tmp_buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            buf.extend_from_slice(&tmp_buf[..n]);
                            if !responded {
                                if let Some(resp) = responder_payload {
                                    let s = String::from_utf8_lossy(&buf);
                                    if s.contains("\x1b[c") {
                                        let _ = master.write_all(resp);
                                        let _ = master.flush();
                                        responded = true;
                                    }
                                }
                            }
                        }
                        Err(_) => break,
                    }
                } else if pr > 0 {
                    if (pfd.revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL)) != 0 {
                        break;
                    }
                } else if pr < 0 {
                    break;
                }
            }
            String::from_utf8_lossy(&buf).into_owned()
        });

        let status = child.wait().unwrap();
        let output = reader_handle.join().unwrap();
        (status.code().unwrap_or(-1), output)
    };

    // 1. Live Kitty responder over PTY verifies real non-forced Kitty APC rendering + dimensions
    let (code_k, out_k) = run_in_pty(
        72,
        22,
        &[("TERM", "xterm-kitty"), ("KITTY_WINDOW_ID", "7")],
        &["--activate"],
        Some(b"\x1b_Gi=31;OK\x1b\\\x1bP>|kitty(0.41.1)\x1b\\\x1b[?62;22c"),
    );
    assert_eq!(code_k, 0, "PTY Kitty activation failed: {out_k}");
    assert!(out_k.contains("\x1b_Ga=T,f=100,c=16"));
    assert!(out_k.contains("Terminal     : kitty 0.41.1 (72x22, protocol=kitty)"));

    // 2. Non-responding slow/unknown PTY times out cleanly without hanging and uses ANSI fallback
    let (code_u, out_u) = run_in_pty(
        50,
        20,
        &[("TERM", "xterm-256color"), ("COLORTERM", "truecolor")],
        &["--activate"],
        None,
    );
    assert_eq!(code_u, 0, "PTY fallback activation failed: {out_u}");
    assert!(!out_u.contains("\x1b_Ga=T"));
    assert!(out_u.contains("50x20, protocol=ansi_unicode"));

    // 3. Repeated activation inside tmux on real PTY stays idempotent & suppresses Kitty graphics
    let (code_t, out_t) = run_in_pty(
        110,
        32,
        &[
            ("TERM", "tmux-256color"),
            ("TMUX", "/tmp/tmux-test,1,0"),
            ("KITTY_WINDOW_ID", "7"),
        ],
        &["--activate"],
        Some(b"\x1b[?1;2c"),
    );
    assert_eq!(code_t, 0, "PTY tmux activation failed: {out_t}");
    assert!(!out_t.contains("\x1b_Ga=T"));
    assert!(out_t.contains("mux=tmux, protocol=ansi_unicode"));

    // Shutdown cleanly
    let (code_sd, _) = run_in_pty(
        80,
        24,
        &[("TERM", "xterm-256color")],
        &["shutdown", "--no-backup"],
        None,
    );
    assert_eq!(code_sd, 0);
    let _ = std::fs::remove_dir_all(&tmp);
}
