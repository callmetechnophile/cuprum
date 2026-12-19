# Cuprum — Debian 13 Terminal Compatibility, Installation, Uninstallation, and Clean-Reinstallation Qualification Report

- **Date:** 2026-12-19 / 2026-12-20
- **Repository:** `https://github.com/callmetechnophile/cuprum`
- **Qualification Branch:** `qualification/debian-terminal-compatibility`
- **Base `main` Commit:** `8343dbd29b0c440e9505a6d6c41e99d25ef26b6b3cb40669559a36a5723c8505`
- **Track:** `conductor/tracks/debian-terminal-compatibility_20261219/`

---

## 1. Qualification Scope & Evidence Classification Policy

This qualification separates every claim into distinct evidence tiers so simulated protocol checks are never conflated with real terminal emulator rendering or live installation lifecycles:

1. **Unit & Integration Tests:** Deterministic Rust (`cuprum-cli`, `environment-engine`) and Python (`pytest`) checks covering identity/version parsing, protocol fallback gating, payload construction, responsive sizing, JSON purity, and sandboxed install/uninstall cycles.
2. **Real Unix PTY Tests (`openpty`):** Live pseudo-terminal execution (`unix_pty_probe_detects_size_handles_timeout_and_parses_live_terminal_responses`) verifying `TIOCGWINSZ` sizing, bounded non-blocking termios raw probing, timeout recovery without hanging, and real `cuprumd` activation inside a PTY.
3. **Live Debian 13 + WSLg GUI Terminal Rendering:** Real desktop terminal emulators installed inside Debian 13 and launched against WSLg (`DISPLAY=:0`, `WAYLAND_DISPLAY=wayland-0`), visually verified via full-window captures (`PrintWindow` with `PW_RENDERFULLCONTENT=2`; local screenshot artifacts retained outside the Git repository).
4. **Live Lifecycle Qualification:** End-to-end signed release bundle packaging -> **First Install** (`install.sh`) -> **Full Uninstall** (`uninstall.sh`) -> **Genuine Clean Reinstall** (`install.sh`) -> post-reinstall live daemon & GUI rendering re-verification.
5. **Unavailable / Blocked Items:** Reported explicitly as `NOT TESTED` or `BLOCKED` with exact technical causes.

---

## 2. Recorded Execution Environment

| Property | Observed Value |
|---|---|
| Operating System | `Debian GNU/Linux 13 (trixie)`, `DEBIAN_VERSION_FULL=13.5` |
| C Library | `glibc 2.41` |
| Kernel | `6.18.64.2-microsoft-standard-WSL2` |
| CPU Architecture | `x86_64` / Canonical `amd64` (`compiler_target_triple`: `x86_64-linux-gnu`) |
| Session Environment | `WSL2` (`WSL_DISTRO_NAME=Debian`), `systemd` PID 1, `WSLg` (`DISPLAY=:0`, `WAYLAND_DISPLAY=wayland-0`) |
| GPU / Accelerator | `NVIDIA GeForce RTX 5050 Laptop GPU` (`cuda=13.4`) |
| Rust Toolchain | `rustc 1.100.1 (20ddd0171 2026-11-25)`, `cargo 1.100.1 (3acc79c0c 2026-11-05)` |
| Container Stack | `podman 5.4.2`, `buildah 1.39.3`, `skopeo 1.18.0` (rootless `overlay`, `subuid=true`, `subgid=true`) |
| SQLite Registry State | `138` tools loaded, `schema_version=11`, `support_tier=tier1_tested` |
| Installed Terminal Emulators | `kitty 0.41.1-2+deb13u2`, `wezterm 20240203-110809-5046fc22`, `foot 1.21.0` (+ `img2sixel 1.10.5`), `konsole 25.04.2`, `xterm XTerm(398)`, `gnome-terminal 3.56.2` (`VTE_VERSION=8001`), `alacritty 0.15.1` |
| Installed Multiplexers & Remote | `tmux 3.5a`, `zellij 0.46.1`, `openssh` (`sshd` loopback `127.0.0.1:22222`) |

---

## 3. Code Changes Implemented & Audited

1. **Modular Terminal Subsystem (`core/rust/crates/cuprum-cli/src/terminal/`):**
   - `identity.rs`: OS/arch normalization (`amd64`, `arm64`, etc.), environment snapshot, `TIOCGWINSZ` sizing (including cell pixel geometry `ws_xpixel` / `ws_ypixel`) with Windows `GetConsoleScreenBufferInfo` parity.
   - `capabilities.rs`: Strongly typed `GraphicsProtocol` (`Kitty`, `Iterm2`, `Sixel`, `AnsiUnicode`, `Ascii`), `LiveProbeResult`, and `TerminalCapabilities`.
   - `detection.rs`: Layered detection (non-TTY/piped suppression, `NO_COLOR`/`TERM=dumb` handling, `--no-graphics`, multiplexer gating for `tmux`/`zellij`/`screen`, SSH gating, bounded 2-phase raw-mode TTY probe with `poll` timeout <= 200ms and `Drop` `TCSAFLUSH` restore: Phase 1 `\x1b[>0q\x1b[c`, Phase 2 Kitty query `\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\\x1b[c` only when safe/non-multiplexed). Prevents leaked parent `KITTY_WINDOW_ID`/`DA1 ;4` inside multiplexers from triggering raw graphics escape corruption.
   - `protocols/{mod.rs,kitty.rs,iterm2.rs,sixel.rs}`: Unified `write_graphic_with_brand` pre-allocating display rows, `DECSC`/`DECRC` alignment for the `cuprum` title block on sufficiently wide terminals, 4096-byte Kitty APC chunking (`a=T,f=100`), iTerm2 `OSC 1337;File=inline=1`, and stdin-streamed `img2sixel` delegation scaled using `ws_xpixel`.
   - `fallback.rs`, `renderer.rs`, `mod.rs`: Responsive box-drawing ANSI/Unicode (`╭─...─╮`) and plain ASCII (`+-...-+`) banners across narrow/compact/normal/wide terminal widths; wired into `ActivationReport` (`cuprum --activate --json`), `cuprum doctor`, and `main.rs`.
2. **Workspace Discovery Across Clean / Non-Login Shells (`core/rust/crates/environment-engine/src/lib.rs`):**
   - `discover_workspace_info()` now falls back to `${XDG_CONFIG_HOME:-$HOME/.config}/cuprum/workspace_root` when `CUPRUM_HOME` is unset outside the Git tree (e.g., fresh non-login SSH shells).
3. **Linux Installer & Uninstaller Hardening (`distribution/linux/install.sh`, `distribution/linux/uninstall.sh`):**
   - Removed `|| true` from post-install `cuprum doctor` in `install.sh` so failed runtime checks fail installation cleanly.
   - Fixed `-w` directory creation logic in `install.sh` for `BIN_DIR` (`/usr/local/bin`) and `SYSTEMD_DIR` (`/etc/systemd/system`) under non-root or writable checks.
   - Hardened `uninstall.sh` to execute `cuprum shutdown --no-backup`, stop/disable `cuprum*` systemd units and `.wants` symlinks, terminate lingering `cuprumd`, remove `/usr/local/bin/{cuprum,cuprumd}`, workspace/opt symlinks, `/etc/profile.d/cuprum.sh`, `~/.config/cuprum/workspace_root`, runtime state socket/PID/lock files, and non-user runtime dirs (`bin`, `cache`, `config`, `adapters`, `interfaces`, `environments`, `dependencies`, `reports`) while strictly preserving `projects/`, `registry/`, `metadata/`, `backups/`, and `results/`.

---

## 4. Terminal & Environment Compatibility Matrix

| Target / Environment | Observed Env / Version | Selected Protocol | Verification Method | Status | Visual / Log Evidence & Notes |
|---|---|---|---|---|---|
| **Kitty** | `kitty 0.41.1`, `TERM=xterm-kitty`, `KITTY_WINDOW_ID=1`, `COLORTERM=truecolor` | `kitty` (Kitty APC `a=T,f=100`) | Live WSLg GUI + unit/PTY | **PASS** | Crisp icon + aligned `cuprum` label across normal (`105x34`), wide (`135x34`), and narrow (`36x20`) resizes; `--no-graphics` renders clean ASCII box (`kitty-v2.png`, `kitty-wide-real.png`, `kitty-narrow-real.png`, `kitty-post-reinstall.png`). |
| **WezTerm** | `WezTerm 20240203-110809-5046fc22`, `TERM=xterm-256color`, `WEZTERM_PANE=0`, `COLORTERM=truecolor` | `iterm2` (auto) / `sixel` (forced pref) | Live WSLg GUI + unit | **PASS** | Default auto-selects `OSC 1337` inline PNG (`wezterm-iterm2.png`); `CUPRUM_PREFERRED_GRAPHICS=sixel` renders Sixel cleanly (`wezterm-sixel.png`). |
| **foot** | `foot 1.21.0`, `TERM=foot`, `COLORTERM=truecolor`, `img2sixel 1.10.5` | `sixel` (`DA1 ;4`) | Live WSLg GUI + unit | **PASS** | `DA1` reports Sixel `;4`; `img2sixel` renders icon with `TIOCGWINSZ` pixel alignment (`foot-sixel-v2.png`, `foot-post-reinstall.png`). |
| **Konsole** | `Konsole 25.04.2` (`KONSOLE_VERSION=250402`), `TERM=xterm-256color`, `COLORTERM=truecolor` | `kitty` (verified APC query) | Live WSLg GUI | **PASS** | Live bounded APC query returns `OK`; renders crisp inline `icon.png` (`konsole.png`). |
| **XTerm** (default) | `XTerm(398)`, `TERM=xterm` | `ansi_unicode` | Live WSLg GUI | **PASS** | Clean Unicode rounded banner with no raw escape artifacts (`xterm-default-v2.png`). |
| **XTerm** (`-ti vt340`) | `XTerm(398)` with `-ti vt340` | `sixel` (`DA1 ;4`) | Live WSLg GUI | **PASS** | VT340 `DA1 ;4` enables clean inline Sixel rendering (`xterm-vt340-sixel.png`). |
| **GNOME Terminal** | `gnome-terminal 3.56.2` (`VTE_VERSION=8001`), `TERM=xterm-256color`, `COLORTERM=truecolor` | `ansi_unicode` | Live WSLg GUI + unit | **PASS** | Clean ANSI/Unicode box banner with zero garbled escapes (`gnome-terminal.png`). |
| **Alacritty** | `alacritty 0.15.1`, `TERM=alacritty`, `COLORTERM=truecolor` | `ansi_unicode` | Live WSLg GUI + unit | **PASS** | Clean ANSI/Unicode box banner (`alacritty-v2.png`). |
| **tmux** (inside Kitty) | `tmux 3.5a`, `TERM=tmux-256color`, leaked `KITTY_WINDOW_ID` | `ansi_unicode` (`mux=tmux`) | Live WSLg GUI + PTY | **PASS** | Identifies `tmux 3.5a`, suppresses Kitty APC & `DA1 ;4` Sixel leak, renders `Terminal : tmux 3.5a (105x33, mux=tmux, protocol=ansi_unicode)` cleanly (`tmux-in-kitty-v2.png`). |
| **Zellij** (inside Kitty) | `zellij 0.46.1`, leaked `TERM=xterm-kitty`, `ZELLIJ=0` | `ansi_unicode` (`mux=zellij`) | Live WSLg GUI + PTY capture | **PASS** | Identifies `zellij`, suppresses raw Kitty APC inside Zellij (`zellij-in-kitty.png`, `zellij-act.json`: `program="zellij"`, `multiplexer="zellij"`). |
| **OpenSSH** (`127.0.0.1:22222`) | `sshd` session with forwarded `TERM=xterm-kitty`, `SSH_TTY`/`SSH_CONNECTION` | `ansi_unicode` (`ssh=true`) | Live `ssh -tt` PTY session | **PASS** | Output logged `Terminal : kitty (80x24, ssh=true, protocol=ansi_unicode)` (`ssh-live.txt`), zero leaked APC payloads, and auto-discovered `/mnt/d/Electronics` via `~/.config/cuprum/workspace_root`. |
| **Piped / Non-TTY / `--json`** | Headless / redirected stdout (`is_tty=false`) | `ascii` (`Graphics suppressed`) | Live CLI + unit | **PASS** | Zero ANSI escapes in `--json` (`repeat1.json`, `repeat2.json`), idempotent repeat reuse preserving `session_id=4636e49f-c86e-4a11-bc19-30c9fcb4dd01`. |
| **`NO_COLOR=1` / `TERM=dumb` / `--no-graphics`** | Accessibility / degraded color flags | `ascii` | Live CLI + unit | **PASS** | Plain `+--...--+` ASCII banner emitted cleanly (`nocolor.txt`, `dumb.txt`, `nographics-forced.txt`). |
| **Ghostty** | Upstream Linux archive / `.deb` absent | — | Unit parser only (no live binary) | **NOT TESTED** | No official Debian 13 `.deb` or Linux prebuilt archive published on upstream GitHub releases; cannot claim live GUI compatibility. |
| **VS Code Integrated Terminal** | `code` CLI/GUI not installed | — | Unit parser only (no live binary) | **NOT TESTED** | Neither Windows host nor Debian guest has VS Code installed; cannot claim live integrated-terminal compatibility. |

---

## 5. First Installation, Uninstallation, and Clean Reinstallation Qualification

| Stage | Actions & Commands Verified | Observed Result |
|---|---|---|
| **1. Signed Release Bundle & Checksums** | Built `rel1` / `rel2` via `package-release.sh` with pinned signing key/cert. `sha256sum -c checksums.txt` and `openssl` verification executed. | **PASS** — `rel2/cuprum-linux-amd64.tar.gz` SHA-256 `c5c3526054890383ad606d45a1407fbeacb14a54ab84082ed914082fde80c03b`; `rel1` verify output: `cuprum-linux-amd64.tar.gz: OK`, `sbom.cdx.json: OK`, `Verified OK`. |
| **2. First Installation (`install.sh`)** | Installed bundle cleanly into `/mnt/d/Electronics`, `/usr/local/bin/{cuprum,cuprumd}`, and `/etc/systemd/system/cuprumd.service`. Verified `cuprum --version`, `--activate`, `status`, `doctor`. | **PASS** — `install.sh` completed all 9 stages including strict `cuprum doctor` gate (`PASS`); `/usr/local/bin/cuprum` (`10711640` bytes) and `cuprumd` (`13040528` bytes) operational; `cuprumd.service` `active (running)`; `138` tools, `SQLite schema v11`. |
| **3. Full Uninstallation (`uninstall.sh`)** | Snapshot-protected pre-existing credentials (`/home/devgenius/.config/cuprum/secrets.env` & user data) before uninstalling with `uninstall.sh`. Audited binaries, daemon PIDs, sockets, systemd units, `/etc/profile.d/cuprum.sh`, and workspace subdirectories. | **PASS** — Uninstalled cleanly (`Cuprum binaries and cache uninstalled cleanly`); removed `/usr/local/bin/{cuprum,cuprumd}`, `/etc/profile.d/cuprum.sh`, `/etc/systemd/system/cuprum*`, `/run/cuprum/cuprum.sock`, `~/.config/cuprum/workspace_root`, and stopped `cuprumd`. Preserved `/mnt/d/Electronics/{projects,registry,metadata,backups,results}`. |
| **4. Genuine Clean Reinstallation (`rel2/install.sh`)** | Ran `rel2/install.sh` after full uninstallation; verified checksums, signature, workspace re-initialization (`[2/9] Preparing fresh installation at '/mnt/d/Electronics'.`), systemd daemon startup, `cuprum doctor`, `status`, `--version`, `--activate`, and live GUI renders (`kitty`, `foot`). | **PASS** — `/usr/local/bin/cuprum` (`10725240` bytes) and `cuprumd` (`13042936` bytes) reinstalled cleanly; `cuprumd.service` `active (running)` (PID `950`); `cuprum doctor` `overall_status: "PASS"` (`138` tools, `schema_version: 11`); post-reinstall GUI qualification passed in `kitty` (`kitty-post-reinstall.png`) and `foot` (`foot-post-reinstall.png`). |

---

## 6. Post-Final-Edit Automated Test Suite Results

### A. Debian 13 (WSL2) Verification (`exit code 0`)

Executed after final source edits (`task-11609`, `18m22s`):

- `cargo fmt --manifest-path core/rust/Cargo.toml --all -- --check`: **PASS**
- `cargo clippy --manifest-path core/rust/Cargo.toml --workspace --all-targets --locked -- -D warnings`: **PASS** (`0` warnings)
- `cargo test --manifest-path core/rust/Cargo.toml -p environment-engine --locked`: **10 passed; 0 failed; 0 ignored** (`18.81s`)
- `cargo test --manifest-path core/rust/Cargo.toml -p cuprum-cli --locked -- --test-threads=2`:
  - `cuprum_cli` unit tests (`src/lib.rs`): **8 passed; 0 failed; 0 ignored** (`134.06s`)
  - `activation_tests`: **11 passed; 0 failed; 0 ignored** (`600.36s`)
  - `terminal_compatibility_tests`: **5 passed; 0 failed; 0 ignored** (`142.25s`, including `unix_pty_probe_detects_size_handles_timeout_and_parses_live_terminal_responses`)
- `bash -n distribution/linux/install.sh` & `bash -n distribution/linux/uninstall.sh`: **PASS**
- `/opt/cuprum/venv/bin/python -m pytest -ra tests/integration/test_distribution_installer.py`: **5 passed; 2 skipped** (`112.89s`)
  - Skipped (platform-expected on Linux): line `98` (Windows `.NET` cryptographic verify test), line `726` (Windows PowerShell launcher quoting test).

### B. Windows 11 Host Verification

Executed after final source edits (`task-11610`, Rust `exit code 0`):

- `cargo fmt --all -- --check`: **PASS**
- `cargo clippy -p environment-engine -p cuprum-cli --all-targets --locked -- -D warnings`: **PASS**
- `cargo test -p environment-engine --locked`: **10 passed; 0 failed; 0 ignored**
- `cargo test -p cuprum-cli --locked -- --test-threads=2`:
  - `cuprum_cli` unit tests: **8 passed; 0 failed; 0 ignored** (`36.18s`)
  - `activation_tests`: **11 passed; 0 failed; 0 ignored** (`309.93s`)
  - `terminal_compatibility_tests`: **4 passed; 0 failed; 0 ignored** (`0.11s`; the `#[cfg(unix)]` `openpty` test is compiled out on Windows targets).
- **Windows Test Gaps Observed Honestly:**
  - `python -m pytest -ra tests/integration/test_distribution_installer.py` could not run on this Windows host because `C:\Python314\python.exe` failed to launch (`0x80070003`); Linux `pytest` covered the 5 cross-platform/Linux installer cases above.
  - The pre-existing `ipc-server` test `windows_named_pipe_enforces_owner_only_dacl_and_rejects_second_first_instance` (outside the crates modified here) was previously observed failing on this Windows host session (`S:(ML;;NW;;;LW)` missing from `DACL_SECURITY_INFORMATION`).

---

## 7. Known Limitations & Unchanged Boundaries

1. **WSLg Wayland Screencopy:** `grim` cannot capture WSLg surfaces directly (`compositor doesn't support wlr-screencopy-unstable-v1`); live GUI screenshots were captured from the Windows host via `PrintWindow(..., PW_RENDERFULLCONTENT=2)`.
2. **External Cloud Services:** Live `Google Drive` sync and `Google Colab` remote offload were intentionally left `NOT CONFIGURED` during standalone terminal qualification and verified to report cleanly without blocking local-first activation.
3. **Uninstalled Emulators:** `Ghostty` (no official Debian 13 `.deb`/prebuilt Linux archive) and `VS Code` (`code` absent) remain `NOT TESTED` for live rendering until available on a supported test target.
