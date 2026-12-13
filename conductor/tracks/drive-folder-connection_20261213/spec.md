# Specification: Google Drive User-Defined Folder Connection

**Track ID:** drive-folder-connection_20261213
**Type:** Feature
**Created:** 2026-12-13
**Status:** Draft

## Summary

Implement a user-configurable Google Drive folder connection workflow allowing users to supply a Google Drive folder URL, validate and authorize access via Google OAuth2 (`drive.file` preferred + explicit Picker/folder-selection workflow), inspect granular folder capabilities (`read`, `create`, `update`, `delete`), initialize the Cuprum remote directory layout, persist non-secret sync configuration locally, and perform atomic checksum-verified synchronization with conflict protection.

## Context

`interfaces/python/cuprum_api/drive_adapter.py`, `interfaces/python/cuprum_api/authentication.py`, and `adapters/google-drive/__init__.py` currently provide base manifest upload/download, SHA-256 verification, version comparison, conflict detection, retry handling, and binary-exclusion guards. They do not yet support user-supplied Drive folder URL parsing, Drive API v3 capability inspection (`canListChildren`, `canAddChildren`, `canEdit`, `canDelete`), `drive.file` + Picker authorization handshakes, remote Cuprum directory initialization, atomic temp-then-finalize uploads, or local YAML folder sync configuration persistence.

## User Story

As an electronics engineer, I want to connect Cuprum to a specific Google Drive folder URL using least-privilege OAuth2 (`drive.file`) so that my registry manifests, schemas, configurations, and backups synchronize safely and atomically without exposing secrets, deleting user files, or silently overwriting newer remote data.

## Acceptance Criteria

- [ ] **URL Parsing & Validation**: Accept standard Google Drive folder URLs (e.g., `https://drive.google.com/drive/folders/<ID>`, `https://drive.google.com/drive/u/0/folders/<ID>?...`, `https://drive.google.com/open?id=<ID>`) and reject malformed/non-Drive URLs or empty/invalid folder IDs.
- [ ] **OAuth2 & Least-Privilege Scope**: Default to `https://www.googleapis.com/auth/drive.file`, support Google Picker / explicit selection authorization handshakes, require explicit user authorization before requesting broader scopes, never assume a folder URL implies API access, never request public editing permissions, and never store OAuth refresh tokens in JSON manifests or source control.
- [ ] **Capability & Read/Write Verification**: Query Drive API v3 metadata (`mimeType == application/vnd.google-apps.folder`, `capabilities.{canListChildren, canAddChildren, canEdit, canDelete}`), explicitly verify actual read/list and write/create/update operations (plus clean temporary probe cleanup if needed without deleting user files), distinguish read/write from delete permissions, and clearly report inaccessible folders or insufficient permissions.
- [ ] **Cuprum Folder Structure Initialization**: Initialize the remote Cuprum folder hierarchy (`cuprum/registry`, `cuprum/schemas`, `cuprum/configs`, `cuprum/backups`) inside the target folder idempotently.
- [ ] **Local Sync Config Persistence**: Save non-secret folder ID, Drive folder URL, verified capability summary, and sync mode (`manual` / `background`) in local YAML config (never storing OAuth tokens inside config/manifests).
- [ ] **Atomic & Conflict-Safe Sync**: Keep local SQLite as primary working registry; perform atomic temporary uploads followed by finalization (upload temp `.tmp` object, verify checksum, finalize/rename target); detect conflicts before overwriting newer remote data; support manual and background synchronization; never delete user files during ordinary sync.
- [ ] **Comprehensive Tests**: Automated tests covering private folder, inaccessible folder, read-only permissions, read/write permissions (without delete vs with delete), expired OAuth credentials, synchronization conflicts, and upload/download integrity.

## Dependencies

- Existing `cuprum_api.drive_adapter`, `cuprum_api.authentication`, `cuprum_api.serialization`, and `cli.main`.
- Google Drive API v3 semantics verified via documentation (`files.get`, `files.list`, `files.create`, `files.update`, `capabilities`, `drive.file`, Google Picker).

## Out of Scope

- Hosting software binaries, upstream mirrors, or container images in Google Drive.
- Automatic deletion of user files during synchronization.
- Silent escalation to full `https://www.googleapis.com/auth/drive` scope without explicit user authorization.
