"""Adapter package wiring Google Drive OAuth2 backend contracts for Cuprum."""

from __future__ import annotations

from cuprum_api.drive_adapter import (
    DriveAdapter,
    DriveBackend,
    DrivePolicyError,
    DriveSyncConflictError,
    RemoteDriveFile,
    TransientDriveError,
)
from .google_drive_v3 import GoogleDriveV3Backend, StatefulMockDriveBackend

__all__ = [
    "DriveAdapter",
    "DriveBackend",
    "DrivePolicyError",
    "DriveSyncConflictError",
    "GoogleDriveV3Backend",
    "RemoteDriveFile",
    "StatefulMockDriveBackend",
    "TransientDriveError",
]
