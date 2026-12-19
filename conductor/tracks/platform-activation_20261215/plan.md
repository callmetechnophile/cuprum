# Implementation Plan: Cuprum Platform Activation & Terminal Identity

## Phase 1 — IPC Daemon Shutdown & Socket Discovery Hardening (`ipc-server`)
- [x] **1.1** Inspect and update `ipc-server` Unix socket path resolution helper (`resolve_default_socket_path`) supporting explicit `CUPRUM_SOCKET_PATH`, `/run/cuprum/cuprum.sock` (when existing or writable by user), and fallback `${XDG_RUNTIME_DIR:-${XDG_STATE_HOME:-$HOME/.local/state}}/cuprum/cuprum.sock` with `0750` dir + `0600` socket permissions.
- [x] **1.2** Wire `shutdown_tx: tokio::sync::watch::Sender<bool>` into `serve_unix_socket_with_shutdown` and `serve_windows_named_pipe_with_shutdown` dispatch so `system_shutdown` sends the JSON response, signals clean loop exit (`0`), and removes the Unix socket inode on exit.
- [x] **1.3** Write unit/integration tests in `ipc-server` verifying `system_shutdown` actually terminates the server loop and cleans up the Unix socket inode.

## Phase 2 — Authoritative Activation Lifecycle & CLI Command Alignment (`cuprum-cli`)
- [x] **2.1** Add `cuprum-cli/src/activation.rs` (no heavy TUI dependencies) implementing:
  - Cross-process lock acquisition (`activation.lock` with `flock` on Unix / `LockFileEx` on Windows).
  - Non-root guard (`uid == 0` refused unless `CUPRUM_ALLOW_ROOT_DAEMON=1`) + Debian host OS verification (`environment_engine::discover_linux_platform`) + workspace validation (`discover_workspace_info`).
  - Endpoint discovery aligned with `ipc-server`, live `health_check` idempotency probe, non-socket refusal, stale-socket handling, `systemd` / detached `cuprumd` launcher, and bounded socket wait + early-exit failure capture.
  - Live IPC verification (`health_check`, `doctor`, `startup_notifications`), failing closed with non-zero exit if core, registry, SQLite, workspace, or rootless Podman is unhealthy.
  - Daemon log capture (`${XDG_STATE_HOME:-$HOME/.local/state}/cuprum/cuprumd.log`), structured failure diagnostics, and lightweight Kitty Graphics + ANSI/Unicode fallback startup panel (`daemon`, `workspace`, `execution_environment`, `runtime`, `external_services`).
- [x] **2.2** Update `cuprum-cli/src/main.rs` and `cuprum-cli/src/lib.rs`:
  - Support `[--socket <path> | --pipe <name>] --activate [--no-graphics] [--json]` returning proper exit codes (`0` on success, non-zero on failure).
  - Support `cuprum --version` / `-V` cleanly without breaking `cuprum version`.
  - Update `usage_text()` documenting `--activate`, `--version`, `status`, `doctor`, and `shutdown`.
  - Verify `launcher/cuprum.ps1` preserves `--activate` cleanly into WSL2 Debian.

## Phase 3 — Comprehensive Automated & Live Debian Tests
- [x] **3.1** Add Rust integration tests in `core/rust/crates/cuprum-cli/tests/activation_tests.rs` covering all 11 scenarios:
  1. Stopped daemon activation.
  2. Already-running idempotent activation.
  3. Repeated activation (`>= 3` calls, single daemon session/instance).
  4. Missing/invalid workspace failure.
  5. Daemon startup failure (failing daemon binary).
  6. IPC socket timeout.
  7. Stale socket recovery + non-socket rejection.
  8. Concurrent activation serialization (parallel threads/subprocesses, single starter).
  9. Rootless Podman unavailable failure gate.
  10. Kitty Graphics sequence vs non-Kitty ANSI/Unicode fallback + structured panel.
  11. `cuprum shutdown` -> socket removed & process stopped -> reactivation succeeds.
- [x] **3.2** Execute live acceptance tests inside WSL2 Debian 13 with real rootless Podman (`cuprum --activate`, `cuprum status`, `cuprum doctor`, `cuprum --version`, `cuprum shutdown`).
- [x] **3.3** Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test -p cuprum-cli --locked`, and `launcher/cuprum.ps1` PowerShell AST + dry-run checks.

## Phase 4 — Documentation & Validation Report
- [x] **4.1** Update [README.md](file:///d:/cuprum/README.md) CLI activation & command reference sections.
- [x] **4.2** Write [reports/activation/validation-report.md](file:///d:/cuprum/reports/activation/validation-report.md) with executed commands and observed outputs across Windows and WSL2 Debian 13.
- [ ] **4.3** Commit to `feat/platform-activation`, push PR, and wait for user approval before merging.
