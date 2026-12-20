# Specification: Debian Terminal Compatibility, Installation, Uninstallation & Clean-Reinstallation Qualification

- **Track ID:** `debian-terminal-compatibility_20261219`
- **Branch:** `qualification/debian-terminal-compatibility`
- **Target:** `main` (`8343dbd` baseline; PR opened without auto-merge)

## 1. Repository & Host Baseline Findings

- **Git Baseline:** `main` at `8343dbd`, `core/rust` workspace (`19` crates, `cuprum-cli` owns `activation.rs`, `main.rs`, `lib.rs`, `tests/activation_tests.rs`).
- **Existing Terminal Implementation Gaps (`core/rust/crates/cuprum-cli/src/activation.rs`):**
  1. `kitty_graphics_supported_for(is_tty)` checks only env vars (`CUPRUM_FORCE_KITTY_GRAPHICS`, `CUPRUM_DISABLE_KITTY_GRAPHICS`, `KITTY_WINDOW_ID`, `TERM`, `TERM_PROGRAM`) with zero awareness of `tmux`, `Zellij`, `SSH`, `NO_COLOR`, or `TERM=dumb`.
  2. No bounded interactive terminal capability probing (`XTVERSION`, `DA1`, Kitty query) when attached to a live TTY.
  3. No `iTerm2` inline image (`OSC 1337`) or `Sixel` (`img2sixel` / `DA1 ;4`) protocol backends.
  4. `render_kitty_logo_to_writer` clamps `terminal_cols` to `>= 24`, causing narrow terminals (`COLUMNS < 24`) to emit wider placement than available width and lacking a side-by-side `cuprum` label; `format_ansi_fallback_banner` hardcodes 58 columns that wrap poorly in narrow viewports and always emits Unicode+24-bit color when `is_tty == true` regardless of `TERM=dumb` / `NO_COLOR`.
  5. Terminal identity/protocol capabilities are absent from `cuprum --activate --json` / `cuprum doctor` diagnostics and coupled directly inside `activation.rs`.
- **Installer/Uninstaller Gaps (`distribution/linux/install.sh`, `distribution/linux/uninstall.sh`):**
  1. `install.sh` suppresses post-install `cuprum doctor` failures (`|| true` on line 514).
  2. `uninstall.sh` does not execute `cuprum shutdown` / stop non-systemd `cuprumd` processes, remove stale runtime socket/PID/lock files, remove `/etc/profile.d/cuprum.sh` shell integration, or clean runtime directories (`adapters/`, `interfaces/`, `environments/`, `dependencies/`, `logs/`, `bin/`) while preserving user data (`projects/`, `registry/`, `metadata/`, `backups/`, `results/`, `~/.config/cuprum` secrets or documented exclusions).
- **Host Execution Environment Probed (`Debian` WSL2):**
  - OS: Debian GNU/Linux 13 (trixie) `13.5`, kernel `6.18.64.2-microsoft-standard-WSL2`, `x86_64` (`amd64`), `systemd` PID 1.
  - Display: WSLg active (`WAYLAND_DISPLAY=wayland-0`, `DISPLAY=:0`, `/mnt/wslg/.X11-unix/X0`, `/mnt/wslg/runtime-dir/wayland-0`).
  - Pre-existing Dec 13 installation present at `/usr/local/bin/cuprum`, `/etc/systemd/system/cuprumd.service`, `/etc/profile.d/cuprum.sh`, `/mnt/d/Electronics`, `/home/devgenius/.config/cuprum/secrets.env` (must be handled safely without deleting user data or Secrets).
  - Package availability: `kitty`, `gnome-terminal`, `konsole`, `xterm`, `alacritty`, `foot`, `tmux`, `openssh-client`, `openssh-server`, `libsixel-bin`, `grim`, `imagemagick`, `xdotool` in Debian Trixie `apt`; `zellij` `v0.46.1` and `wezterm` `20240203-110809-5046fc22` on GitHub Releases; `ghostty` has no official prebuilt Debian `.deb` on upstream GitHub releases.

## 2. Requirements

1. **Dedicated `terminal/` Subsystem (`core/rust/crates/cuprum-cli/src/terminal/`):**
   - `identity.rs`: Detect emulator name, version, OS, arch, TTY, dimensions (`TIOCGWINSZ` / Console API -> `COLUMNS`/`LINES` -> `80x24`), true-color (`COLORTERM`), UTF-8 locale, `NO_COLOR`, `TERM=dumb`, `SSH`, `tmux`, `Zellij`.
   - `capabilities.rs`: Enumerate protocol capabilities (`Kitty`, `Iterm2`, `Sixel`, `AnsiUnicode`, `Ascii`) cleanly.
   - `detection.rs`: Layered env + multiplexer/remote guard + bounded non-blocking raw-mode TTY probe (`poll <= 50ms`, `Drop` termios restore guard) enabled only on interactive TTYs when not suppressed; safe fallback on timeout or inside `tmux`/`Zellij` without established passthrough.
   - `protocols/kitty.rs`, `protocols/iterm2.rs`, `protocols/sixel.rs`: Real protocol encoders using existing `CUPRUM_ICON_PNG` (`1024x935`); Kitty (`a=T,f=100` chunked 4096 bytes, `q=2`, responsive cols `<= cols - 2` plus aligned `cuprum` label), iTerm2 (`OSC 1337;File=inline=1...` when WezTerm/iTerm2 established), Sixel (only when `DA1 ;4` confirmed, delegating PNG->Sixel conversion to maintained `img2sixel` with graceful fallback to ANSI/Unicode if unavailable).
   - `fallback.rs` & `renderer.rs`: Responsive ANSI/Unicode box (adapts cleanly to narrow `<56`, normal, and wide viewports) and pure ASCII fallback when `NO_COLOR`, `TERM=dumb`, or non-UTF-8; strict `--json` purity, `--no-graphics`, and piped non-TTY suppression.
   - Expose structured `terminal` diagnostics in `ActivationReport` and `cuprum doctor` while preserving backward-compatible CLI flags and fields.
2. **Installer, Uninstaller & Clean Reinstall Hardening:**
   - Remove silent `|| true` from `install.sh` post-install `doctor` verification (fail closed unless `--skip-doctor`).
   - Enhance `uninstall.sh` to shut down live `cuprumd` cleanly (systemd + socket/PID cleanup), remove `/etc/profile.d/cuprum.sh`, binaries (`cuprum`, `cuprumd`), systemd units, and non-user runtime folders (`bin/`, `cache/`, `config/`, `adapters/`, `interfaces/`, `environments/`, `dependencies/`) while strictly preserving `projects/`, `registry/`, `metadata/`, `backups/`, `results/` unless `--purge-data --yes`.
3. **Real Terminal & Lifecycle Qualification inside Debian 13 (WSLg):**
   - Install available primary terminals (`kitty`, `wezterm`, `gnome-terminal`, `konsole`, `xterm`, `alacritty`, `foot`), check/document `ghostty` & `code`, install multiplexers/tools (`tmux`, `zellij`, `openssh-client`/`openssh-server`, `libsixel-bin`, `grim`, `imagemagick`, `xdotool`).
   - Package & verify release candidate with `package-release.sh`, execute Initial Install (`install.sh`) -> Terminal Identity / Protocol / Live GUI Rendering (with real WSLg screenshots!) / Activation / Multiplexer / SSH -> Full Uninstallation -> Genuine Clean Reinstallation.
   - Document verified results honestly (distinguishing unit, integration, PTY, live GUI rendered, and blocked/unavailable) in `reports/terminal-compatibility/debian-qualification-report.md`.
