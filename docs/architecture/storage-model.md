# Storage & Persistence Model

Cuprum uses SQLite as its single authoritative local state store across user-configured directories (`WorkspaceLayoutConfig`).

## Persistent Workspace Tree

```text
<workspace_root>/               # Default: /mnt/d/Electronics (WSL2) or $HOME/Cuprum (Native Debian)
├── bin/                        # Compiled binaries / helper links
├── registry/                   # Tool manifests, schemas & primary SQLite stores
│   ├── cuprum.sqlite           # Tool registry catalog
│   ├── cuprum_jobs.sqlite      # Persistent SchedulerEngine job states
│   ├── cuprum_drive.sqlite     # Google Drive account/folder bindings & sync history
│   └── cuprum_state.sqlite     # Schema v2: config, installs, images, sessions, events, provenance, backups, restores
├── containers/                 # Local Podman storage & image cache
├── projects/                   # User-owned engineering designs (independent PROJECTS_ROOT supported)
├── metadata/
│   ├── sessions/               # Session state exports
│   ├── events/                 # Exported activity event logs inside backups
│   ├── tools/                  # Tool resolution records
│   └── containers/             # Container digest metadata
├── backups/                    # Pre-migration .sqlite copies & compressed .tar.gz session archives
├── cache/                      # Build & simulation temporary scratch
├── logs/                       # Daemon & execution logs
└── results/                    # Final simulation outputs (independent RESULTS_ROOT supported)
```

## SQLite Tables (`cuprum_state.sqlite`, `CURRENT_SCHEMA_VERSION = 2`)

- `schema_migrations`: Tracks applied schema versions and timestamps.
- `system_config`: Persists serialized `WorkspaceLayoutConfig`.
- `tool_installations` & `container_images`: Tracks installed vs. approved versions, container image digests, Podman versions, and project associations.
- `sessions`: Captures hostname, Debian release, architecture, timezone, account email, start/end timestamps, and `clean_shutdown` flag.
- `activity_events`: Append-only, secret-redacted operational audit trail.
- `job_provenance`: Persists tool version, image digest, Podman version, dependencies, execution config, hardware snapshot, IO metadata, and exit code across restarts.
- `backups` & `restore_history`: Tracks compressed `.tar.gz` archives, SHA-256 hashes, manifests, and cross-device restorations.

## 50 GB Logical Cache Budget

`storage-manager` enforces a strict 50 GB temporary/cache cap across Podman (15 GB), APT (3 GB), Git/build (7 GB), language caches (8 GB), Colab staging (5 GB), simulation scratch (7 GB), installer staging (3 GB), and 2 GB headroom—warning at 40 GB, flagging critical at 45 GB, blocking new staging at 50 GB, and never automatically deleting user projects or simulation results.
