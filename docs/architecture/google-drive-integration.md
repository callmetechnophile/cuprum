# Google Drive Integration Architecture

Google Drive is strictly an external backup and bidirectional manifest/config synchronization destination owned individually by each independent builder.

## Per-User OAuth2 & Folder Ownership

- Developer distributes only the public Desktop OAuth client configuration (`CUPRUM_GOOGLE_CLIENT_ID`).
- Every builder authenticates with their own Google account via OAuth2 PKCE loopback flow (`Authentication` + OS DPAPI / private credential store).
- Folder selection supports **Google Picker (`drive.file` scope)** or **Manual Folder URL (`parse_drive_folder_url`)**.
- **Public-Link Security Guard**: If folder metadata reports `"Anyone with the link — Editor"` (`type=anyone`, `role in {writer,editor,fileOrganizer}`), `DriveAdapter.connect_folder()` blocks connection unless `allow_public_link=True` / `--allow-public-link` is explicitly confirmed, emitting a security warning that a public URL is not private authentication.
- **Zero Rust Bypass**: All CLI and API sync operations (`cuprum drive sync`, `CuprumClient.google_sync_now`) execute API transfers through the Python adapter under Rust IPC coordination (`google_auth_*`, `google_select_folder`, `google_validate_folder`, `google_initialize_folder`, `google_sync_now`, `google_resolve_conflict`), using Drive file IDs (`PATCH` media update) instead of duplicate filenames.

## 7. Google Drive Authentication & Synchronization Diagram

```mermaid
sequenceDiagram
    participant Builder as Independent Builder
    participant Py as Python Auth & DriveAdapter
    participant Rust as Rust cuprumd (drive_store)
    participant API as Google OAuth2 / Drive v3

    Builder->>Py: cuprum drive auth / picker / connect
    Py->>Rust: IPC google_auth_start
    Py->>API: Browser OAuth2 PKCE + drive.file Consent
    API-->>Py: Authorization Code -> Access/Refresh Tokens (DPAPI)
    Py->>Rust: IPC google_auth_complete (email & scopes only; no tokens)
    Py->>API: Verify folder metadata, capabilities & public-link risk
    Py->>Rust: IPC google_select_folder -> google_validate_folder -> google_initialize_folder
    Builder->>Py: cuprum drive sync
    Py->>Rust: IPC google_sync_status (verify bound folder & 50GB budget)
    Py->>API: Folder-scoped paginated diff & File-ID PATCH/upload/download
    Py->>Rust: IPC google_sync_now (record conflicts keep_both & SHA-256s)
```
