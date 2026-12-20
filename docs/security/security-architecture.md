# Cuprum Security Architecture

## 1. Authoritative Control Plane Separation
- **Rust Core (`cuprumd`, `cuprum`, workspace crates):** Owns host/architecture discovery, runtime capability evaluation, rootless Podman/Buildah orchestration, SQLite registry/state (`WAL`, `foreign_keys=ON`, schema versioning), release integrity verification, secret encryption/redaction, and IPC authorization.
- **Python Adapters (`adapters/`):** Strictly limited to external Google OAuth, Google Drive, and Google Colab API communication via Rust-mediated `SubprocessPythonAdapter` invocations.
- **Windows Host Bootstrapper (`distribution/windows/*.ps1`, `launcher/*.ps1`):** Handles WSL2/Debian discovery, cryptographic verification of signed Linux releases, Debian execution launch, and thin CLI delegation without installing compilers or running the Cuprum daemon natively on Windows.

## 2. Cryptographic & Secret Controls
- **Master Key & Envelope Encryption:** User API keys (`admin.json`) are encrypted via AES-256-GCM with unique 96-bit nonces and domain-bound AAD (`os_user_id`, field name, `key_reference`), backed by OS keystores (`WindowsDpapi`, `Wsl2WindowsDpapiBridge`, `LinuxSecretService`).
- **Log & IPC Scrubbing:** `security_manager::redact_secrets` strips bearer headers, OAuth tokens, Google API key prefixes (`AIza`, `ya29.`, `GOCSPX-`), query tokens, and `client_secret` assignments prior to returning IPC errors or writing logs/diagnostic bundles.
- **Child Process Environment Hygiene:** `container_manager::execute_command_with_timeout_streaming_and_cancel` removes sensitive host environment variables (`GITHUB_TOKEN`, `GH_TOKEN`, `CUPRUM_SIGNING_*`, `CUPRUM_GOOGLE_*`, `GOOGLE_OAUTH_*`, cloud/LLM tokens, `LD_PRELOAD`, `LD_AUDIT`) before spawning subprocesses.

## 3. Daemon, IPC & Network Boundaries
- **Unix Domain Socket Hardening:** `ipc-server` binds sockets under a temporary `0o177` umask (`0o600` inode mode), refuses non-socket overwrite, validates live peer credentials (`SO_PEERCRED`), bounds active concurrent connections (`MAX_ACTIVE_IPC_CONNECTIONS = 64`), enforces a `15s` idle request read timeout (`IPC_READ_TIMEOUT_MS`), caps frames at `2 MiB` (`MAX_IPC_LINE_BYTES`), and clamps quick control operations (`<= 60s`).
- **Container & Host Mount Isolation:** `ContainerManager` defaults to rootless execution, drops all Linux capabilities (`--cap-drop=ALL`), applies `--security-opt=no-new-privileges`, defaults to `--network=none`, blocks host mounts targeting sensitive OS directories (`/etc`, `/proc`, `/sys`, `/dev`, `/boot`, `/root`, `/var/run`, etc., including canonicalized symlink targets), and rejects dangerous container loader overrides (`LD_PRELOAD`, `LD_AUDIT`, `BASH_ENV`, `ENV`).
- **Upstream Transport Safety:** `LiveUpstreamTransport` enforces `https://`-only endpoints, blocks loopback/private/link-local metadata IPs, disables HTTP redirects (`.redirects(0)`) to avoid cross-origin token leakage, pins `GIT_ALLOW_PROTOCOL=https` for `git ls-remote`, and caps HTTP responses at `4 MiB`.
