"""SQLite synchronization identity and conflict metadata store for Google Drive."""

from __future__ import annotations

import sqlite3
from dataclasses import dataclass
from datetime import datetime, timezone
from pathlib import Path


@dataclass(slots=True)
class SyncMappingRecord:
    logical_path: str
    drive_file_id: str | None
    parent_folder_id: str | None
    local_sha256: str | None
    remote_sha256: str | None
    local_mtime: str | None
    remote_mtime: str | None
    last_sync_at: str | None
    sync_status: str
    file_version: str


class DriveSyncMetadataStore:
    """Stores persistent file_id <-> logical_path synchronization state in SQLite."""

    def __init__(self, db_path: Path | str) -> None:
        self._db_path = str(db_path)
        if self._db_path != ":memory:":
            Path(self._db_path).parent.mkdir(parents=True, exist_ok=True)
        self._conn = sqlite3.connect(self._db_path, check_same_thread=False)
        self._init_schema()

    def _init_schema(self) -> None:
        self._conn.executescript(
            """
            CREATE TABLE IF NOT EXISTS drive_sync_entries (
                logical_path TEXT PRIMARY KEY,
                drive_file_id TEXT,
                parent_folder_id TEXT,
                local_sha256 TEXT,
                remote_sha256 TEXT,
                local_mtime TEXT,
                remote_mtime TEXT,
                last_sync_at TEXT,
                sync_status TEXT NOT NULL,
                file_version TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS drive_conflicts (
                conflict_id INTEGER PRIMARY KEY AUTOINCREMENT,
                logical_path TEXT NOT NULL,
                drive_file_id TEXT,
                local_sha256 TEXT,
                remote_sha256 TEXT,
                preserved_remote_path TEXT NOT NULL,
                detected_at TEXT NOT NULL,
                resolution TEXT,
                resolved INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE IF NOT EXISTS drive_sync_checkpoints (
                checkpoint_id INTEGER PRIMARY KEY AUTOINCREMENT,
                target_subfolder TEXT NOT NULL,
                logical_path TEXT NOT NULL,
                operation TEXT NOT NULL,
                status TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                UNIQUE(target_subfolder, logical_path)
            );
            """
        )
        self._conn.commit()

    def upsert_entry(self, rec: SyncMappingRecord) -> None:
        with self._conn:
            self._conn.execute(
                """
                INSERT INTO drive_sync_entries (
                    logical_path, drive_file_id, parent_folder_id, local_sha256,
                    remote_sha256, local_mtime, remote_mtime, last_sync_at,
                    sync_status, file_version
                ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                ON CONFLICT(logical_path) DO UPDATE SET
                    drive_file_id = excluded.drive_file_id,
                    parent_folder_id = excluded.parent_folder_id,
                    local_sha256 = excluded.local_sha256,
                    remote_sha256 = excluded.remote_sha256,
                    local_mtime = excluded.local_mtime,
                    remote_mtime = excluded.remote_mtime,
                    last_sync_at = excluded.last_sync_at,
                    sync_status = excluded.sync_status,
                    file_version = excluded.file_version
                """,
                (
                    rec.logical_path,
                    rec.drive_file_id,
                    rec.parent_folder_id,
                    rec.local_sha256,
                    rec.remote_sha256,
                    rec.local_mtime,
                    rec.remote_mtime,
                    rec.last_sync_at,
                    rec.sync_status,
                    rec.file_version,
                ),
            )

    def get_entry(self, logical_path: str) -> SyncMappingRecord | None:
        row = self._conn.execute(
            """
            SELECT logical_path, drive_file_id, parent_folder_id, local_sha256,
                   remote_sha256, local_mtime, remote_mtime, last_sync_at,
                   sync_status, file_version
            FROM drive_sync_entries WHERE logical_path = ?
            """,
            (logical_path,),
        ).fetchone()
        if row is None:
            return None
        return SyncMappingRecord(*row)

    def list_entries(self) -> list[SyncMappingRecord]:
        rows = self._conn.execute(
            """
            SELECT logical_path, drive_file_id, parent_folder_id, local_sha256,
                   remote_sha256, local_mtime, remote_mtime, last_sync_at,
                   sync_status, file_version
            FROM drive_sync_entries ORDER BY logical_path
            """
        ).fetchall()
        return [SyncMappingRecord(*r) for r in rows]

    def record_conflict(
        self,
        *,
        logical_path: str,
        drive_file_id: str | None,
        local_sha256: str | None,
        remote_sha256: str | None,
        preserved_remote_path: str,
    ) -> None:
        now = datetime.now(timezone.utc).isoformat()
        with self._conn:
            self._conn.execute(
                """
                INSERT INTO drive_conflicts (
                    logical_path, drive_file_id, local_sha256, remote_sha256,
                    preserved_remote_path, detected_at, resolved
                ) VALUES (?, ?, ?, ?, ?, ?, 0)
                """,
                (logical_path, drive_file_id, local_sha256, remote_sha256, preserved_remote_path, now),
            )

    def list_unresolved_conflicts(self) -> list[dict[str, object]]:
        rows = self._conn.execute(
            """
            SELECT conflict_id, logical_path, drive_file_id, local_sha256,
                   remote_sha256, preserved_remote_path, detected_at
            FROM drive_conflicts WHERE resolved = 0 ORDER BY conflict_id
            """
        ).fetchall()
        return [
            {
                "conflict_id": r[0],
                "logical_path": r[1],
                "drive_file_id": r[2],
                "local_sha256": r[3],
                "remote_sha256": r[4],
                "preserved_remote_path": r[5],
                "detected_at": r[6],
            }
            for r in rows
        ]

    def resolve_conflict(self, conflict_id: int, resolution: str) -> dict[str, object] | None:
        if resolution not in {"keep_local", "keep_remote", "keep_both"}:
            raise ValueError(f"Unsupported conflict resolution `{resolution}`.")
        with self._conn:
            cur = self._conn.execute(
                "UPDATE drive_conflicts SET resolved = 1 WHERE conflict_id = ?",
                (conflict_id,),
            )
            if cur.rowcount == 0:
                return None
        row = self._conn.execute(
            "SELECT conflict_id, logical_path, drive_file_id, preserved_remote_path, resolved FROM drive_conflicts WHERE conflict_id = ?",
            (conflict_id,),
        ).fetchone()
        if row is None:
            return None
        return {
            "conflict_id": row[0],
            "logical_path": row[1],
            "drive_file_id": row[2],
            "preserved_remote_path": row[3],
            "resolved": bool(row[4]),
            "resolution": resolution,
        }

    def set_checkpoint(self, target_subfolder: str, logical_path: str, operation: str, status: str) -> None:
        now = datetime.now(timezone.utc).isoformat()
        with self._conn:
            self._conn.execute(
                """
                INSERT INTO drive_sync_checkpoints (target_subfolder, logical_path, operation, status, updated_at)
                VALUES (?, ?, ?, ?, ?)
                ON CONFLICT(target_subfolder, logical_path) DO UPDATE SET
                    operation = excluded.operation,
                    status = excluded.status,
                    updated_at = excluded.updated_at
                """,
                (target_subfolder, logical_path, operation, status, now),
            )

    def list_incomplete_checkpoints(self, target_subfolder: str | None = None) -> list[dict[str, str]]:
        if target_subfolder:
            rows = self._conn.execute(
                "SELECT target_subfolder, logical_path, operation, status, updated_at FROM drive_sync_checkpoints WHERE status != 'done' AND target_subfolder = ?",
                (target_subfolder,),
            ).fetchall()
        else:
            rows = self._conn.execute(
                "SELECT target_subfolder, logical_path, operation, status, updated_at FROM drive_sync_checkpoints WHERE status != 'done'"
            ).fetchall()
        return [
            {
                "target_subfolder": r[0],
                "logical_path": r[1],
                "operation": r[2],
                "status": r[3],
                "updated_at": r[4],
            }
            for r in rows
        ]

    def close(self) -> None:
        self._conn.close()
