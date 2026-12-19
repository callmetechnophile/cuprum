# Implementation Plan: Debian Terminal Compatibility, Installation, Uninstallation & Clean-Reinstallation Qualification

## Phase 1 — Modular Terminal Identity, Capability Detection & Protocol Architecture (`cuprum-cli`)
- [x] **1.1** Refactor terminal detection/rendering out of [activation.rs](file:///d:/cuprum/core/rust/crates/cuprum-cli/src/activation.rs) into `core/rust/crates/cuprum-cli/src/terminal/`:
  - `mod.rs`, `identity.rs`, `capabilities.rs`, `detection.rs`, `fallback.rs`, `renderer.rs`, and `protocols/{mod.rs,kitty.rs,iterm2.rs,sixel.rs}`.
  - Keep existing public helpers/re-exports intact so `activation_tests.rs` and external callers remain compatible.
- [x] **1.2** Implement bounded non-blocking TTY capability probing (raw termios with unconditional `Drop` restore, 50ms `poll` timeout, `XTVERSION` + `DA1` + Kitty `a=q` query only when stdin & stdout are live TTYs and not disabled), explicit `tmux`/`Zellij`/`SSH` capability gating, terminal dimensions via `TIOCGWINSZ` -> `COLUMNS`/`LINES` -> `80x24`, and `NO_COLOR`/`TERM=dumb`/ASCII handling.
- [x] **1.3** Implement responsive Kitty (`a=T,f=100` + aligned `cuprum` label, clamped cleanly for narrow terminals), WezTerm/iTerm2 `OSC 1337` inline image, Sixel (gated on `DA1 ;4` + `img2sixel` delegation), and responsive ANSI/Unicode + ASCII fallback banners.
- [x] **1.4** Surface `terminal` metadata cleanly in `ActivationReport` (`cuprum --activate --json`) and `cuprum doctor` diagnostics.

## Phase 2 — Automated Unit, Integration & PTY Tests
- [x] **2.1** Add comprehensive tests under `core/rust/crates/cuprum-cli/` (unit tests + `tests/terminal_compatibility_tests.rs` + real Unix `openpty` PTY harness) covering:
  - Terminal identity & version parsing (`kitty`, `ghostty`, `wezterm`, `gnome-terminal`, `konsole`, `xterm`, `alacritty`, `foot`, `vscode`, unknown).
  - Protocol selection, `tmux`, `zellij`, `SSH`, non-TTY piped stdout, `--no-graphics`, `--json` purity, narrow/normal/wide/small/large resizing, `NO_COLOR`/`TERM=dumb` ASCII fallback, Kitty APC chunking/PNG header, iTerm2 `OSC 1337`, Sixel backend selection/fallback, and repeated activation idempotency.

## Phase 3 — Installer & Uninstaller Hardening (`distribution/linux/`)
- [x] **3.1** Remove `|| true` from post-install `cuprum doctor` check in [install.sh](file:///d:/cuprum/distribution/linux/install.sh) so failing diagnostics fail installation cleanly.
- [x] **3.2** Update [uninstall.sh](file:///d:/cuprum/distribution/linux/uninstall.sh) to cleanly shut down active/detached `cuprumd` processes, remove stale runtime socket/PID/lock files, remove `/etc/profile.d/cuprum.sh` shell integration, and remove non-user runtime artifacts (`bin/`, `cache/`, `config/`, `adapters/`, `interfaces/`, `environments/`, `dependencies/`) while strictly preserving `projects/`, `registry/`, `metadata/`, `backups/`, `results/`.
- [x] **3.3** Extend [test_distribution_installer.py](file:///d:/cuprum/tests/integration/test_distribution_installer.py) to assert clean removal of shell integration, runtime files, and clean reinstallation behavior without deleting preserved user data.

## Phase 4 — Live Debian 13 + WSLg Terminal Installation & Qualification Execution
- [x] **4.1** Install available terminals (`kitty`, `gnome-terminal`, `konsole`, `xterm`, `alacritty`, `foot`, `wezterm` official `.deb`), multiplexers/tools (`tmux`, `zellij` official release, `openssh-client`/`openssh-server`, `libsixel-bin`, `grim`, `imagemagick`, `xdotool`), caching downloads under `/mnt/d/Packages`; document exact reason for any unavailable terminal (`ghostty`, `code`, etc.).
- [x] **4.2** Snapshot/protect existing `/home/devgenius/.config/cuprum/secrets.env` and `/mnt/d/Electronics` data, build release candidate + signed bundle via `package-release.sh`, perform **First Installation** via `install.sh`, verify `cuprum --version`, `cuprum --activate`, `cuprum status`, `cuprum doctor`, run live terminal identity + protocol + WSLg GUI rendering + screenshot capture + tmux/Zellij/SSH tests.
- [x] **4.3** Perform **Full Uninstallation** via `uninstall.sh`, verify binary/daemon/systemd/socket/shell-integration/runtime cleanup and user-data preservation; then execute **Genuine Clean Reinstallation** (`install.sh` + checksum/signature verification) and repeat critical activation, diagnostics, identity, and rendering checks.

## Phase 5 — Evidence Report, Verification & Pull Request
- [x] **5.1** Author [debian-qualification-report.md](file:///d:/cuprum/reports/terminal-compatibility/debian-qualification-report.md) separating unit, integration, PTY, real WSLg GUI rendering (with screenshot references stored cleanly without secrets), and blocked/unavailable environments, plus complete First Install / Uninstall / Clean Reinstall evidence.
- [x] **5.2** Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, Rust unit/integration/PTY tests (Windows + Debian), `pytest tests/integration/test_distribution_installer.py`, review full diff, commit to `qualification/debian-terminal-compatibility`, push, and open PR against `main` (do not merge).
