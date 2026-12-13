# Google Drive Permissions & Least-Privilege Scope Model

## Scope: `https://www.googleapis.com/auth/drive.file`

Cuprum starts strictly with `drive.file`:

- Grants per-file/per-folder access **only** to folders created by Cuprum or explicitly selected by the builder through Google Picker (`LocalGooglePickerFlow`).
- Prevents Cuprum from browsing arbitrary personal Drive files, emails, or unrelated documents.
- Account identity (`emailAddress`, `displayName`, `permissionId`) is retrieved from `GET /drive/v3/about?fields=user(...)` directly under `drive.file`—no Gmail or `userinfo` scopes are requested.

## Capability Inspection During Folder Connection

`DriveAdapter.connect_folder()` queries `GET /drive/v3/files/{folderId}?fields=id,name,mimeType,trashed,capabilities(...)` and separates:

| Capability | Drive Field | Behavior |
|---|---|---|
| **Read** | `canListChildren` | Required for all synchronization |
| **Create** | `canAddChildren` | Verified via ephemeral write probe |
| **Update** | `canEdit` | Required to update managed files in place |
| **Delete** | `canDelete` | **Optional.** Normal sync never deletes user files; only temporary write-probe cleanup uses delete if permitted |

Trashed folders (`trashed: true`) and read-only folders (when `verify_write=True`) are explicitly rejected. Under `drive.file`, pasting a raw folder URL that was neither created by Cuprum nor selected via Google Picker produces an explicit error directing the user to `cuprum drive picker`.
