# Implementation Plan: Google Drive User-Defined Folder Connection

**Track ID:** drive-folder-connection_20261213
**Spec:** spec.md
**Created:** 2026-12-13
**Status:** [x] Complete

## Overview

Extend `adapters/google-drive/`, `interfaces/python/cuprum_api/drive_adapter.py`, `interfaces/python/cuprum_api/authentication.py`, and `interfaces/python/cli/main.py` to support user-supplied Google Drive folder URLs, Drive API v3 folder & capability verification, `drive.file` + Picker authorization flow, Cuprum folder hierarchy initialization, atomic temp-upload finalization, local YAML sync config persistence, and manual/background synchronization.

## Phase 1: Folder URL Parsing, OAuth Scope & Picker Flow

### Tasks

- [x] Task 1.1: Implement `parse_drive_folder_url()` supporting `/drive/folders/<id>`, `/drive/u/<n>/folders/<id>`, `open?id=<id>`, and `folders/<id>` query variants with strict folder ID character validation.
- [x] Task 1.2: Extend `authentication.py` with `drive.file` default scope enforcement, explicit user-authorization guard for broader Drive scopes, expired-token detection (`TokenExpiredError`), and Picker/explicit-selection token grant metadata (never writing refresh tokens to manifests/configs).

### Verification

- [x] Unit tests verify valid/invalid Drive folder URLs, expired token rejection, and scope escalation blocking without explicit authorization.

## Phase 2: Drive API v3 Folder Verification, Capabilities & Initialization

### Tasks

- [x] Task 2.1: Define `FolderCapabilities` (`can_read`, `can_create`, `can_update`, `can_delete`) and `FolderConnectionResult` distinguishing read/write from delete permissions and checking `mimeType == application/vnd.google-apps.folder`.
- [x] Task 2.2: Extend `DriveBackend` protocol and implement a live `GoogleDriveV3Backend` (using `urllib.request` / Google Drive v3 REST endpoints with `supportsAllDrives=true`) alongside a full-featured `StatefulMockDriveBackend` for deterministic permission/failure testing.
- [x] Task 2.3: Implement `connect_folder(folder_url, ...)` workflow: parse URL -> verify OAuth auth -> inspect folder & capabilities -> perform supported read/write capability verification -> initialize `cuprum/{registry,schemas,configs,backups}` subfolders -> save non-secret YAML sync config locally.

### Verification

- [x] Tests pass for private folder, inaccessible folder, read-only permissions, read/write without delete, and full read/write/delete permissions.

## Phase 3: Atomic Upload/Finalization, Background Sync & CLI Integration

### Tasks

- [x] Task 3.1: Implement atomic temporary upload + finalize pattern (`upload_temp_and_finalize`) in `DriveAdapter` so incomplete uploads never corrupt live manifests, preserving conflict checks and SHA-256 verification.
- [x] Task 3.2: Add manual (`sync_now`) and background (`BackgroundDriveSync` daemon thread with interval, status, stop, and redacted error reporting) synchronization methods while keeping SQLite/local registry primary and never deleting user files.
- [x] Task 3.3: Add `drive connect <folder-url>`, `drive capabilities`, and `drive sync` commands to `interfaces/python/cli/main.py` and update `docs/api/python-and-ipc.md`.

### Verification

- [x] Run full `pytest` suite covering all 7 Drive test scenarios (private folder, inaccessible folder, read-only, read/write, expired OAuth, conflicts, upload/download integrity) plus existing Rust/Python/schema tests.
