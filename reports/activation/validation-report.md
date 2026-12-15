# Cuprum Platform Activation — Validation Report

Date: 2026-12-16
Branch: `feat/platform-activation`
Track: `conductor/tracks/platform-activation_20261215/`

## 1. Summary of Implemented Behavior

- **`ipc-server` (`core/rust/crates/ipc-server/src/lib.rs`, `src/main.rs`)**:
  - Added `resolve_default_socket_path()` supporting `CUPRUM_SOCKET_PATH`, `/run/cuprum/cuprum.sock` (when present or writable), and non-root user runtime fallback (`$XDG_RUNTIME_DIR/cuprum/cuprum.sock`, `$XDG_STATE_HOME/cuprum/cuprum.sock`, or `$HOME/.local/state/cuprum/cuprum.sock`).
  - Wired real daemon shutdown via `serve_unix_socket_with_shutdown` and `serve_windows_named_pipe_with_shutdown` so `system_shutdown` flushes the IPC response, stops the accept loop cleanly (`exit 0`), and unlinks the Unix socket and `.pid` file.
- **`cuprum-cli` (`core/rust/crates/cuprum-cli/src/activation.rs`, `src/lib.rs`, `src/main.rs`)**:
  - Replaced the placeholder `--activate` handler with `activate_cuprum()`:
    1. Non-root guard on Unix (`euid == 0` rejected unless `CUPRUM_ALLOW_ROOT_DAEMON=1`).
    2. Authoritative Debian host validation via `environment-engine` (`CUPRUM_ACTIVATE_TEST_ALLOW_NON_DEBIAN=1` strictly for cross-platform Windows harness testing).
    3. Workspace validation (`discover_workspace_info`).
    4. Cross-process exclusive file locking (`flock` on Unix / `LockFileEx` on Windows).
    5. Live `health_check` idempotency probe, non-socket rejection, stale Unix socket recovery, optional `systemd` integration, and detached `cuprumd` spawning with Windows handle-inheritance isolation (`SetHandleInformation`) and bounded IPC wait (`CUPRUM_ACTIVATE_TIMEOUT_MS`).
    6. Authoritative subsystem verification over IPC (`health_check`, `doctor`, `startup_notifications`), gating on SQLite schema (`>= 11`), registry count (`>= 137`), valid workspace, and Unix rootless Podman/Buildah/Skopeo health while reporting real Google Drive / Colab state honestly.
    7. Kitty Graphics (`icon.png`) or ANSI/ASCII fallback branding plus structured startup panel rendered only after verification passes (`--no-graphics`, `--json`).
  - Added `--version` / `-V` support and updated `status` to report accurate running vs stopped daemon state.
- **Launcher & CI Workflows (`launcher/cuprum.ps1`, `.github/workflows/ci.yml`, `.github/workflows/release.yml`)**:
  - Updated `launcher/cuprum.ps1` with case-sensitive `-cin` matching so lifecycle commands (`--activate`, `shutdown`, `status`, `doctor`, `--version`, `-V`, `version`, `--help`, `-h`, `register`, `uninstall`) are not bypassed by a blind `nohup cuprumd` pre-spawn.
  - Restored `git init --object-format=sha256 .` with `${GITHUB_SHA}` / `${GITHUB_REF}` fallback fetch across all checkout steps in `.github/workflows/ci.yml` and `.github/workflows/release.yml`.

## 2. Executed Verification Evidence

### A. WSL2 Debian 13 (Trixie) — Real Linux & Rootless Podman (`5.4.2`, `overlay`)

1. **Formatting, Clippy, & `cuprum-cli` Unit + 11 Activation Integration Tests**
   - Command:
     ```bash
     cargo fmt --all -- --check
     cargo clippy --workspace --all-targets --locked -- -D warnings
     cargo build -p ipc-server --bin cuprumd --locked
     cargo test -p cuprum-cli --locked -- --test-threads=2
     ```
   - Results:
     - `cuprum-cli` library unit tests: **8 passed, 0 failed** (`132.70s`)
     - `activation_tests`: **11 passed, 0 failed** (`592.63s`):
       - `t01_activation_starts_stopped_daemon_and_verifies_subsystems`
       - `t02_activation_when_daemon_already_running_is_idempotent`
       - `t03_repeated_activation_maintains_single_daemon_instance`
       - `t04_activation_rejects_missing_or_invalid_workspace_configuration`
       - `t05_activation_reports_daemon_startup_failure`
       - `t06_activation_times_out_when_ipc_socket_never_becomes_ready`
       - `t07_activation_recovers_stale_socket_and_refuses_non_socket`
       - `t08_concurrent_activation_attempts_serialize_cleanly`
       - `t09_activation_fails_when_rootless_podman_unavailable`
       - `t10_branding_kitty_protocol_and_ansi_fallback`
       - `t11_shutdown_stops_daemon_and_reactivation_starts_fresh_session`

2. **Daemon Socket Shutdown Test (`ipc-server`) & Live CLI Acceptance Sequence**
   - Command:
     ```bash
     cargo test -p ipc-server --locked -- system_shutdown_stops_socket_loop_and_unlinks_socket
     ```
   - Result: **1 passed, 0 failed** (`19.73s`).
   - Live sequence on Debian 13 (`amd64`, `uid=1000(devgenius)`):
     - `cuprum --activate`: started `cuprumd`, verified `137` tools, `SQLite schema v11`, `debian 13 (amd64)`, rootless `PASS (podman=true, buildah=true, skopeo=true, unshare=true, subuid=true, subgid=true, driver=Some("overlay"))`, and displayed `[Cuprum]` panel.
     - `cuprum --activate --json` (repeat): returned `"daemon_already_running": true`, `"daemon_state": "running (already active)"`, same `session_id` (`f7cf3429-efb1-44b4-b163-327a4efd7645`).
     - `cuprum status`: returned `"daemon_connected": true`, `"daemon_state": "running"`, `"tools_loaded": 137`.
     - `cuprum doctor`: returned full diagnostics with `architecture_consistent: true` and `amd64`.
     - `cuprum --version`: returned `"version": "0.1.0"`, `"debian_release": "debian-13-trixie"`, `"daemon_connected": true`.
     - `cuprum shutdown --no-backup`: returned `"clean_shutdown": true` and removed the socket.
     - `cuprum status` (post-shutdown): returned `"daemon_connected": false`, `"daemon_state": "stopped"`, `SOCKET_EXISTS=false`.

### B. Windows 11 Host Verification

1. **Rust Activation Integration Tests (Windows Named Pipe Harness)**
   - Command: `cargo test --manifest-path d:\cuprum\core\rust\Cargo.toml -p cuprum-cli --test activation_tests --locked -- --test-threads=4`
   - Result: **11 passed, 0 failed** (`176.68s`), covering Named Pipe startup, idempotency, lock serialization, missing workspace rejection, daemon crash & timeout handling, non-Debian host refusal without override, Kitty/ANSI fallback, and shutdown + reactivation.
2. **Rust Unit & Lint Checks (Windows)**
   - `cargo fmt --all -- --check`: passed (`exit 0`).
   - `cargo clippy --workspace --all-targets --locked -- -D warnings`: passed (`exit 0`).
   - `cargo test -p ipc-server --locked -- system_shutdown_stops_named_pipe_loop`: **1 passed, 0 failed** (`0.22s`). (Note: on this host session, the unrelated pre-existing test `windows_named_pipe_enforces_owner_only_dacl_and_rejects_second_first_instance` failed due to Windows AppContainer SDDL `RC` / missing `S:(ML;;NW;;;LW)` formatting.)
3. **PowerShell Launcher AST & Dry-Run Check**
   - Parsed `launcher/cuprum.ps1` via `System.Management.Automation.Language.Parser` (`0` syntax errors) and verified `CUPRUM_LAUNCHER_DRY_RUN=1` behavior for both `--activate` (skips daemon pre-spawn) and `-d -v "hello world"` (preserves daemon pre-spawn check).

## 3. Classification Summary

- **Implemented & Live-Verified (Debian 13 + Rootless Podman)**: `--activate`, idempotent reuse, concurrent lock serialization, `--version`/`-V`, `status` (running & stopped), `doctor`, `shutdown` process exit & socket unlinking, ANSI/ASCII fallback branding + startup panel.
- **Unit/Integration-Verified (Non-Live External Protocols)**: Kitty Graphics APC protocol escape emission (`\x1b_Ga=T,f=100` verified via `CUPRUM_FORCE_KITTY_GRAPHICS=1` and unit writer tests; live Kitty terminal emulator window not present on headless shell), `systemd` unit activation path (inspected; live `cuprumd.service` unit not active inside non-systemd WSL2 session).
- **External Integrations (Unconfigured State Verified)**: Google Drive & Google Colab reported honestly as `NOT CONFIGURED` during local-first activation.
