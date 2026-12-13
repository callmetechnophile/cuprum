# Storage & Persistence Model

Cuprum uses SQLite as its single authoritative local state store across validated user-configured directories (`WorkspaceLayoutConfig`).

## Persistent Workspace Tree

```text
<workspace_root>/               # Default: /mnt/d/Electronics (WSL2) or $HOME/Cuprum (Native Debian)
├── bin/                        # Compiled binaries / helper links
├── registry/                   # Tool manifests, schemas & primary SQLite stores
│   ├── cuprum.sqlite           # Tool registry catalog
│   ├── cuprum_jobs.sqlite      # Persistent SchedulerEngine job states (with os_user_id isolation)
│   ├── cuprum_drive.sqlite     # Google Drive multi-account OIDC/sub bindings & sync history
│   └── cuprum_state.sqlite     # Schema v5: config, installs, images, sessions, events, provenance, reservations, backups, restores
├── containers/                 # Local Podman storage & image cache
├── projects/                   # User-owned engineering designs (independent PROJECTS_ROOT supported)
├── metadata/
│   ├── sessions/               # Session state exports
│   ├── events/                 # Exported activity event logs inside backups
│   ├── tools/                  # Tool resolution records
│   └── containers/             # Container digest metadata
├── backups/                    # Pre-migration .sqlite copies & 0o600 compressed .tar.gz session archives
├── cache/                      # Build & simulation temporary scratch
├── logs/                       # Daemon & execution logs
└── results/                    # Final simulation outputs (independent RESULTS_ROOT supported)
```

## SQLite Tables (`cuprum_state.sqlite`, `CURRENT_SCHEMA_VERSION = 5`)

- `schema_migrations`: Tracks applied schema versions and pre-migration backups.
- `system_config`: Persists validated `WorkspaceLayoutConfig`.
- `tool_installations` & `container_images`: Tracks installed vs. approved versions, required non-empty image digests, Podman versions, and project associations.
- `sessions`: Captures hostname, Debian release, architecture, timezone, OS user, account email/sub, start/end timestamps, and `clean_shutdown` flag.
- `activity_events`: Append-only, secret-redacted operational audit trail.
- `job_provenance`: Persists tool version, image digest, Podman version, dependencies, execution config, hardware snapshot, OS user ID, IO metadata, and exit code across restarts.
- `storage_reservations`: Persistent SQLite backing for staging budget reservations across daemon restarts.
- `backups` & `restore_history`: Tracks `0o600` compressed `.tar.gz` archives (secrets excluded), SHA-256 hashes, manifests, and atomic staging restorations.

## 50 GB Logical Cache Budget & Safe Cleanup

- `measure_workspace_storage_usage` scans real workspace directories (`podman/storage`, `cache`, `backups`, `logs`) and WSL2 `ext4.vhdx` disk usage when active.
- `storage-manager` enforces a strict 50 GB temporary/cache cap across Podman (15 GB), APT (3 GB), Git/build (7 GB), language caches (8 GB), Colab staging (5 GB), simulation scratch (7 GB), installer staging (3 GB), and 2 GB headroom.
- `cuprum storage cleanup` supports dry-run previews and `--confirm` deletion strictly for cache/staging buckets while refusing `projects`, `results`, `backups`, and `registry`.
