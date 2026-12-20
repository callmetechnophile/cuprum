# Cuprum Threat Model

## Scope & Trust Boundaries
1. **Localhost Control Plane (`cuprum` CLI <-> `cuprumd` Unix Domain Socket)**
   - **Threats:** Unauthorized local UIDs, non-socket path replacement, unbounded frame DoS, slowloris idle connections, unbounded concurrent sockets, long timeout inflation on quick control RPCs, secret leakage in error strings.
   - **Controls:** `0o600` socket creation under temporary `umask(0o177)`, `SO_PEERCRED` UID enforcement, `MAX_IPC_LINE_BYTES` (2 MiB), `MAX_ACTIVE_IPC_CONNECTIONS` (64) semaphore limit, `IPC_READ_TIMEOUT_MS` (15s idle read timeout), operation-scoped timeout bounds, and `security-manager::redact_secrets`.
2. **Release Distribution & Bootstrap (`install.sh`, `install.ps1`, `cuprum release verify`)**
   - **Threats:** MITM downgrade to HTTP, tampered `.tar.gz` archives, unsigned manifests, malicious mirrors, substituted signing identities/issuers, cross-architecture payload execution, secret keys left in repo.
   - **Controls:** HTTPS/TLS 1.2+ only (`--proto '=https' --tlsv1.2`), signature verification *before* parsing manifest JSON, X.509 certificate pinning + Cosign OIDC identity/issuer verification, byte-size + SHA-256 + target-arch enforcement, explicit opt-in `--allow-unsigned-dev` solely for non-production local builds.
3. **Container & Host Process Execution (`container-manager`)**
   - **Threats:** Shell injection, pipe deadlocks, orphaned background processes, host secret env leakage (`GITHUB_TOKEN`, Google/AWS/AI API tokens) into tool builds or workloads, dangerous host bind mounts (`/etc`, `/proc`, `/var/run`), `LD_PRELOAD`/`LD_AUDIT` injection, unauthorized `--privileged` or device passthrough.
   - **Controls:** Argument-array spawning (`Command::new`) without shell interpolation, process-group `SIGTERM` -> `SIGKILL` escalation, bounded pipe capture, `is_sensitive_host_env_key` sanitization on child processes, sensitive host mount root blocking with symlink canonicalization, loader-override blocking in container env, `--cap-drop=ALL`, `--security-opt=no-new-privileges`, and `--network=none` default.
4. **Upstream Version Discovery (`version-discovery-engine`)**
   - **Threats:** SSRF to loopback/RFC1918/cloud metadata (`169.254.169.254`), `http://` / `file://` / `ext::` protocol abuse in `git ls-remote`, open-redirect `Authorization` token forwarding, oversized response OOM.
   - **Controls:** `validate_safe_upstream_url` (`https://` only, blocking private/loopback/link-local IPs and embedded credentials), `.redirects(0)` on `ureq::AgentBuilder`, `GIT_ALLOW_PROTOCOL=https`, and `MAX_UPSTREAM_RESPONSE_BYTES` (4 MiB) reader limit.
5. **Backup, Restore, Credentials, SQLite & Registration UI**
   - **Threats:** Zip-slip / path traversal, tar symlinks/hardlinks/device nodes, decompression bombs, credential files included in backups, local database corruption, plaintext secrets on disk, CSRF/Origin bypass on local web registration (`127.0.0.1:5204`).
   - **Controls:** Safe tar validation + forbidden credential exclusion (`is_forbidden_credential_entry`), `O_NOFOLLOW` + atomic `0o600` file writes, `VACUUM INTO` + `PRAGMA integrity_check`, OS keystore master keys + AES-256-GCM (`ring::aead`), strict `127.0.0.1:5204` binding with CSRF/Host/Origin/TTL/rate-limit enforcement.
