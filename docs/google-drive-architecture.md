# Cuprum Google Drive Architecture

## Design Model: Decentralized Desktop Control

Cuprum operates strictly as a locally installed engineering workstation platform. There is **no** central Cuprum backend server, shared service account, or shared user token:

- **Cuprum Developer Owns App Identity:** Google Cloud project, Google Drive API activation, OAuth consent screen, and public Desktop OAuth Client ID (`CUPRUM_GOOGLE_CLIENT_ID`).
- **Individual Builder Owns Data & Auth:** Each builder signs into their personal Google account via browser OAuth 2.0 PKCE (`drive.file`), authorizes their own Drive folder (`Cuprum/`), and holds encrypted OAuth tokens locally via OS credential protection (Windows DPAPI / WSL2→Windows DPAPI bridge).

## Rust-Authoritative Control Flow

Python handles browser OAuth, HTTP loopback Picker interaction, and Drive v3 API transport, while **Rust (`cuprum-core` / `ipc-server`) remains authoritative** for persistence, policy, storage budgets, cross-account isolation, and audit history:

```text
Python CLI (`cuprum drive ...`)
   |
   v
Rust IPC Server (`ipc-server`)  -- rejects payloads containing raw token fields
   |
   +--> Rust Storage Manager (50 GB logical budget enforcement)
   +--> Rust `DriveControlStore` (`cuprum_drive.sqlite`: accounts, folders, history, conflicts)
   |
   v
Python `CuprumClient` + `DriveAdapter` + `GoogleDriveV3Backend`
   |
   v
Google Drive API v3 (`drive.file` scoped, parent-folder queries, media PATCH)
```

## IPC Operations

Twelve Drive control operations are exposed over the versioned `1.0` JSON IPC protocol (Unix Domain Socket `/run/cuprum/cuprum.sock` on WSL2 Debian and `\\.\pipe\cuprum-ipc` on Windows):

- `google_auth_start`, `google_auth_complete`, `google_account_status`
- `google_disconnect`, `google_revoke_access`
- `google_select_folder`, `google_validate_folder`, `google_initialize_folder`
- `google_sync_status`, `google_sync_now`, `google_sync_history`, `google_resolve_conflict`

## Directory Structure Initialized in User's Drive

```text
<Selected Folder>/
└── Cuprum/
    ├── registry/             # electronics-tools.json, verification-report.json
    ├── schemas/              # tool-registry.schema.json
    ├── configs/              # workstation YAML configs
    ├── backups/              # registry snapshots
    ├── projects/             # optional (sync_projects=true)
    └── simulation_results/   # optional (sync_results=true)
```

When no Google account is connected, Cuprum continues executing local registry, container, workload analysis, and Podman workflows without interruption.
