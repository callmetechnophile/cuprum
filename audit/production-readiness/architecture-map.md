# Cuprum Architecture Map & Component Dependency Graph

## 1. Frozen Target Architecture & Authoritative Ownership

```text
+-------------------------------------------------------------------+
| Windows 11 Host (Bootstrap, Launcher & OS Credential Bridge Only) |
|  - installer/windows/Install-Cuprum.ps1  (CANONICAL entrypoint)   |
|  - installer/install.ps1, distribution/windows/install.ps1 (deleg)|
|  - launcher/cuprum.ps1 -> invokes Debian `cuprum` via wsl.exe     |
|  - Windows DPAPI / Credential Manager (native secret store)       |
+---------------------------------+---------------------------------+
                                  | wsl.exe / Named Pipe or UDS
                                  v
+-------------------------------------------------------------------+
| Debian 13 Minimal on WSL2 (Sole Authoritative Production Runtime) |
|                                                                   |
|  cuprum CLI (cuprum-cli) --UDS (SO_PEERCRED, 0600, 0750 dir)-->   |
|  cuprumd Daemon (ipc-server -> cuprum-core)                       |
|    |-- Auth & Account Scope (auth.rs / drive.rs: sub + os_uid)    |
|    |-- Security Policy (security-manager, execution-policy)       |
|    |-- Tool Registry & Library (registry-engine, tool-library,    |
|    |     version-discovery-engine -> SQLite cuprum.sqlite)        |
|    |-- Dependency Resolver (resolver-engine -> dependencies/*.yaml)|
|    |-- Scheduler & Workload Analyzer (scheduler-engine,           |
|    |     workload-analyzer -> 50GB storage-manager & backups)     |
|    |-- Container Runtime (container-manager -> Rootless Podman    |
|    |     & Buildah; non-root user, --cap-drop=ALL, --network=none)|
|    +-- External Service Bridge (external_adapter.rs -> JSON IPC)  |
|          |                                                        |
|          v (Strict External-Only Boundary)                        |
|  Python External Adapter (adapters/external_adapter.py)           |
|    |-- google_oauth (OIDC sub+email_verified, PKCE, SecretService |
|    |     / WSL2 DPAPI bridge; NO plaintext token fallback)        |
|    |-- google_drive (Drive v3 API, drive.file, Picker, bidir sync)|
|    +-- google_colab (Official google-colab-cli 0.8.1 wrapper)     |
+-------------------------------------------------------------------+
```

---

## 2. Rust Crate Dependency Graph (`core/rust/crates/`)

```text
cuprum-cli ---------> ipc-server ---------> cuprum-core
                                              |-- environment-engine
                                              |-- registry-engine
                                              |-- resolver-engine ---> registry-engine
                                              |-- tool-library ------> registry-engine, container-manager, version-discovery-engine
                                              |-- version-discovery-engine
                                              |-- container-manager -> registry-engine
                                              |-- workload-analyzer -> registry-engine
                                              |-- colab-manager
                                              |-- execution-policy --> registry-engine, workload-analyzer, environment-engine, colab-manager
                                              |-- scheduler-engine --> execution-policy
                                              |-- storage-manager
                                              |-- transfer-manager --> storage-manager
                                              |-- result-manager ----> execution-policy, registry-engine
                                              |-- telemetry-engine
                                              +-- security-manager
```

---

## 3. Multi-User Identity & Account-Scoped Resource Graph (Target Fix)

Current system (`main` / `fix/full-system-remediation`):
`[No OS UID] -> [Optional Email / "default"] -> [Unencrypted Linux File / DPAPI] -> [Shared SQLite / Global drive.yaml]`

Required Target Architecture:
`OS User (uid / SID) -> Provider (google_oauth | google_colab) -> Account (provider_sub + verified email) -> OS-Backed Credential (DPAPI / Secret Service w/ AAD binding) -> Account-Scoped Workspace/Sync Config & SQLite Rows`

---

## 4. End-to-End Execution & Cancellation Flow (Target Fix)

```text
User Request (cuprum route / start_job)
  |-> Auth/Identity Scope Check (os_user, account_sub)
  |-> ExecutionPolicy (Local vs Colab vs Validated Hybrid) -> Explicit User Confirmation Required
  |-> Scheduler Transition: QUEUED -> VALIDATING -> PREPARING
  |     |-- ContainerManager: verify digest + per-tool executable + --userns / --cap-drop=ALL / --network=none / --memory / --cpus / --pids-limit
  |     +-- StorageManager: verify 50 GB logical budget & persistent reservation
  |-> Running: spawn rootless `podman run --rm --name cuprum-<job_id>` in dedicated PGID
  |     |-- Live incremental stdout/stderr NDJSON events (per-line bounded buffer, real exit status only)
  |     +-- On Cancel / Timeout / Client Drop: kill -TERM/-KILL PGID AND `podman rm -f cuprum-<job_id>` -> Transition CANCELLED / FAILED
  |-> Finalizing: FINALIZING -> collect artifacts, write user-scoped Provenance + sha256 -> COMPLETED
```
