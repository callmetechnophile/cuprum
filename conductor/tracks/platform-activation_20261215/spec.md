# Specification: Cuprum Platform Activation & Terminal Identity

- **Track ID:** `platform-activation_20261215`
- **Branch:** `feat/platform-activation`
- **Target Branch:** `main` (do not merge until activation lifecycle & acceptance tests pass)

## 1. Objective

Make `cuprum --activate` operationally initialize and start the Cuprum workstation platform on Debian (and WSL2 Debian via the Windows launcher), verify live daemon IPC and subsystem health, and then render Cuprum's lightweight terminal identity (Kitty Graphics logo with ANSI/Unicode fallback) plus structured startup panel.

## 2. Requirements & Behavior

### 2.1 CLI Command Semantics
| Command | Required Behavior |
|---|---|
| `cuprum --activate [--no-graphics] [--json]` | Validate Debian host + workspace, acquire activation lock, reuse running `cuprumd` or start `cuprumd`, wait for IPC socket, verify live IPC health + subsystems + rootless Podman, and render branding + startup summary. Idempotent. |
| `cuprum status` | Query live daemon status (`app_status` / subsystem summary) over IPC. |
| `cuprum doctor` | Run live diagnostics over IPC (or structured offline diagnostics if daemon is stopped). |
| `cuprum --version` | Display installed Cuprum version cleanly (preserving `cuprum version`). |
| `cuprum shutdown [--no-backup]` | Flush SQLite session/backup via `system_shutdown`, signal `cuprumd` listener to exit `0`, unlink Unix socket cleanly, and confirm shutdown. |

### 2.2 Activation Sequence & Guards
1. **Debian & Workspace Validation:** Probe host OS/architecture (`environment-engine`) and verify Debian execution environment (`distro_id == "debian"`) plus valid workspace (`discover_workspace_info(None, None, true)`). Fail non-zero with structured error before launching daemon if missing/invalid.
2. **Non-Root Enforcement:** Do not run `cuprumd` as `uid == 0` unnecessarily; preserve unprivileged user execution and rootless Podman.
3. **Concurrency Serialization:** Acquire exclusive cross-process lock (`activation.lock`) before socket probing/spawning so concurrent `cuprum --activate` calls serialize cleanly without spawning duplicate `cuprumd` processes.
4. **Daemon Lifecycle & Stale Socket Recovery:**
   - Resolve IPC endpoint consistently across CLI & daemon (`--socket`/`CUPRUM_SOCKET_PATH`, `/run/cuprum/cuprum.sock` if present or writable, otherwise `${XDG_RUNTIME_DIR:-${XDG_STATE_HOME:-$HOME/.local/state}}/cuprum/cuprum.sock`).
   - Connect-test existing socket first (`health_check`); if healthy, reuse (`already_active = true`).
   - Refuse non-socket inodes cleanly; remove only confirmed stale socket inodes before spawning.
   - Start `cuprumd` via active `systemd` (`cuprumd.service` / `--user` when available) or detached user process (`CUPRUM_DAEMON_BIN` / sibling `cuprumd`), logging stderr/stdout to `${XDG_STATE_HOME:-$HOME/.local/state}/cuprum/cuprumd.log`.
5. **Live Readiness & Subsystem Gate:**
   - Wait bounded time (`CUPRUM_ACTIVATE_TIMEOUT_MS`, default 10s) for IPC readiness; fail closed non-zero on startup failure or timeout.
   - Execute live `health_check`, `app_status`, `doctor`, and external integration status queries over IPC.
   - Require Rust core responsive, SQLite registry >= 137 tools, SQLite schema >= 11, valid workspace, and healthy rootless Podman on Debian (`rootless_podman_buildah_skopeo == PASS`). Report Drive/Colab real state without failing local activation when unconfigured.
6. **Terminal Identity & Startup Panel:**
   - Render `icon.png` via Kitty Graphics Protocol when terminal supports it; otherwise render clean ANSI/Unicode copper badge fallback.
   - Display name, version, daemon status/PID/endpoint, workspace path, execution environment, runtime status, and external integration state strictly AFTER checks succeed.

### 2.3 Required Test Matrix (All 11 Cases + Live Debian 13 Acceptance)
1. Activation when daemon is stopped.
2. Activation when daemon is already running.
3. Repeated activation (idempotency, single daemon PID).
4. Missing or invalid workspace configuration (non-zero failure, no daemon started).
5. Daemon startup failure (failing daemon binary -> non-zero error + log excerpt).
6. IPC socket timeout (non-responsive socket/timeout -> non-zero error).
7. Stale socket recovery (dead socket inode replaced cleanly; non-socket refused).
8. Concurrent activation attempts (parallel `cuprum --activate` -> single daemon).
9. Rootless Podman unavailable (activation fails closed non-zero on Debian).
10. Kitty terminal logo rendering vs non-Kitty ANSI/Unicode fallback.
11. Controlled `cuprum shutdown` (daemon exits `0`, socket removed) followed by clean reactivation.
12. Live Debian 13 clean-install sequence: `cuprum --activate` -> `cuprum status` -> `cuprum doctor` -> `cuprum shutdown`.
