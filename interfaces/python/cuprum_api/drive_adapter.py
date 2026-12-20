"""Google Drive synchronization adapter for Cuprum manifests, schemas, and configs.

Google Drive is strictly limited to manifests, JSON schemas, category indexes,
YAML configurations, and optional project/result backups. Software binaries,
upstream repository mirrors, and live container images are explicitly rejected.
"""

from __future__ import annotations

import hashlib
import json
import re
import threading
import time
import uuid
from dataclasses import dataclass, field
from datetime import datetime, timezone
from pathlib import Path
from typing import Any, Protocol
from urllib.parse import parse_qs, urlparse

import yaml

from .authentication import (
    DRIVE_FILE_SCOPE,
    CredentialStore,
    LoopbackOAuthFlow,
    OAuthTokenBundle,
    PickerSelectionGrant,
    TokenExpiredError,
    authorize_folder_via_picker,
    redact_sensitive_text,
)
from .serialization import compute_sha256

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


class InMemorySyncMappingStore:
    """Ephemeral in-memory working map during Drive API adapter calls; Rust SQLite is authoritative."""

    def __init__(self, initial_entries: list[SyncMappingRecord] | None = None) -> None:
        self._entries: dict[str, SyncMappingRecord] = {
            e.logical_path: e for e in (initial_entries or [])
        }
        self._conflicts: list[dict[str, Any]] = []
        self._next_conflict_id = 1
        self._checkpoints: dict[tuple[str, str], dict[str, Any]] = {}

    def get_entry(self, logical_path: str) -> SyncMappingRecord | None:
        return self._entries.get(logical_path)

    def upsert_entry(self, rec: SyncMappingRecord) -> None:
        self._entries[rec.logical_path] = rec

    def list_entries(self) -> list[SyncMappingRecord]:
        return list(self._entries.values())

    def record_conflict(
        self,
        *,
        logical_path: str,
        drive_file_id: str | None,
        local_sha256: str | None,
        remote_sha256: str | None,
        preserved_remote_path: str,
    ) -> int:
        cid = self._next_conflict_id
        self._next_conflict_id += 1
        self._conflicts.append(
            {
                "conflict_id": cid,
                "logical_path": logical_path,
                "drive_file_id": drive_file_id,
                "local_sha256": local_sha256,
                "remote_sha256": remote_sha256,
                "preserved_remote_path": preserved_remote_path,
                "detected_at": datetime.now(timezone.utc).isoformat(),
                "resolution": None,
                "resolved": 0,
            }
        )
        return cid

    def list_unresolved_conflicts(self) -> list[dict[str, Any]]:
        return [dict(c) for c in self._conflicts if not c["resolved"]]

    def resolve_conflict(self, conflict_id: int, resolution: str) -> dict[str, Any] | None:
        for c in self._conflicts:
            if c["conflict_id"] == conflict_id:
                c["resolution"] = resolution
                c["resolved"] = 1
                return dict(c)
        return None

    def set_checkpoint(
        self,
        target_subfolder: str,
        logical_path: str,
        operation: str,
        status: str,
    ) -> None:
        self._checkpoints[(target_subfolder, logical_path)] = {
            "target_subfolder": target_subfolder,
            "logical_path": logical_path,
            "operation": operation,
            "status": status,
            "updated_at": datetime.now(timezone.utc).isoformat(),
        }

FORBIDDEN_BINARY_EXTENSIONS = {
    ".exe",
    ".msi",
    ".deb",
    ".rpm",
    ".appimage",
    ".dll",
    ".so",
    ".dylib",
    ".whl",
    ".iso",
    ".img",
    ".oci",
    ".sif",
    ".dmg",
    ".pkg",
    ".bin",
}

ALLOWED_CONFIG_MANIFEST_EXTENSIONS = {".json", ".yaml", ".yml"}
DRIVE_FOLDER_MIME = "application/vnd.google-apps.folder"
_FOLDER_ID_RE = re.compile(r"^[A-Za-z0-9_-]{8,128}$")
CUPRUM_SUBFOLDERS = (
    "registry",
    "schemas",
    "configs",
    "backups",
    "projects",
    "simulation_results",
)


class DrivePolicyError(ValueError):
    """Raised when an upload violates Google Drive storage policy."""


class DriveSyncConflictError(RuntimeError):
    """Raised when local and remote Drive versions diverge."""


class TransientDriveError(RuntimeError):
    """Raised on retryable network/API errors (e.g., 429, 503)."""


class DriveFolderUrlError(ValueError):
    """Raised when a supplied Google Drive folder URL is invalid."""


class DriveFolderNotFoundError(FileNotFoundError):
    """Raised when a target Drive folder or initialized subfolder does not exist."""


class DriveAccessDeniedError(PermissionError):
    """Raised when the authenticated OAuth user cannot access the folder."""


class DriveInsufficientPermissionsError(PermissionError):
    """Raised when folder permissions are insufficient (e.g., read-only)."""


def validate_folder_id(folder_id: str) -> str:
    if not folder_id or not _FOLDER_ID_RE.match(folder_id):
        raise DriveFolderUrlError(f"Invalid Google Drive folder ID: {folder_id!r}")
    return folder_id


def parse_drive_folder_url(folder_url: str) -> str:
    """Extracts and validates a Google Drive folder ID from a user-supplied URL."""
    raw = folder_url.strip()
    parsed = urlparse(raw)
    if parsed.scheme != "https" or parsed.netloc.lower() != "drive.google.com":
        raise DriveFolderUrlError(
            "Invalid Google Drive folder URL; expected https://drive.google.com/..."
        )

    parts = [p for p in parsed.path.split("/") if p]
    folder_id: str | None = None
    if "folders" in parts:
        idx = parts.index("folders")
        if idx + 1 < len(parts):
            folder_id = parts[idx + 1]
    elif parsed.path.rstrip("/") == "/open":
        ids = parse_qs(parsed.query).get("id", [])
        if ids:
            folder_id = ids[0]

    if not folder_id or not _FOLDER_ID_RE.match(folder_id):
        raise DriveFolderUrlError(
            f"Could not extract a valid Google Drive folder ID from URL: {folder_url!r}"
        )
    return folder_id


@dataclass(slots=True)
class RemoteDriveFile:
    file_id: str
    name: str
    sha256: str
    version: str
    content: bytes
    parent_id: str | None = None
    mime_type: str = "application/json"
    modified_time: str | None = None
    cuprum_managed: bool = True


@dataclass(slots=True)
class FolderCapabilities:
    can_read: bool
    can_create: bool
    can_update: bool
    can_delete: bool
    is_folder: bool = True
    read_verified: bool = False
    write_verified: bool = False
    delete_note: str = ""

    def to_dict(self) -> dict[str, Any]:
        return {
            "can_read": self.can_read,
            "can_create": self.can_create,
            "can_update": self.can_update,
            "can_delete": self.can_delete,
            "is_folder": self.is_folder,
            "read_verified": self.read_verified,
            "write_verified": self.write_verified,
            "delete_note": self.delete_note,
        }


@dataclass(slots=True)
class RemoteFolderMetadata:
    folder_id: str
    name: str
    mime_type: str
    capabilities: FolderCapabilities
    trashed: bool = False
    anyone_with_link_editor: bool = False
    public_link_role: str | None = None


@dataclass(slots=True)
class FolderConnectionConfig:
    folder_id: str
    folder_url: str
    folder_name: str
    cuprum_root_id: str
    subfolders: dict[str, str]
    capabilities: FolderCapabilities
    sync_mode: str = "manual"
    oauth_scope: str = DRIVE_FILE_SCOPE
    sync_projects: bool = False
    sync_results: bool = False
    account_email: str | None = None
    provider_sub: str | None = None
    os_user_id: str | None = None

    def to_safe_yaml_dict(self) -> dict[str, Any]:
        return {
            "folder_id": self.folder_id,
            "folder_url": self.folder_url,
            "folder_name": self.folder_name,
            "cuprum_root_id": self.cuprum_root_id,
            "subfolders": dict(self.subfolders),
            "capabilities": self.capabilities.to_dict(),
            "sync_mode": self.sync_mode,
            "oauth_scope": self.oauth_scope,
            "sync_projects": self.sync_projects,
            "sync_results": self.sync_results,
            "account_email": self.account_email,
            "provider_sub": self.provider_sub,
            "os_user_id": self.os_user_id,
        }


@dataclass(slots=True)
class FolderConnectionResult:
    connected: bool
    config: FolderConnectionConfig
    initialized_subfolders: list[str]
    message: str
    security_warnings: list[str] = field(default_factory=list)


class DriveBackend(Protocol):
    """Backend transport for Google Drive API (live OAuth HTTP or unit-test mock)."""

    def list_files(self, token: OAuthTokenBundle) -> list[RemoteDriveFile]: ...
    def upload_file(
        self,
        token: OAuthTokenBundle,
        name: str,
        content: bytes,
        sha256: str,
        version: str,
    ) -> RemoteDriveFile: ...
    def download_file(self, token: OAuthTokenBundle, file_id: str) -> RemoteDriveFile: ...


def parse_semver(ver: str) -> tuple[int, ...]:
    cleaned = ver.strip().lstrip("v").split("-", 1)[0]
    parts = []
    for seg in cleaned.split("."):
        if seg.isdigit():
            parts.append(int(seg))
        else:
            break
    return tuple(parts)


def compare_versions(local_version: str, remote_version: str) -> int:
    lv = parse_semver(local_version)
    rv = parse_semver(remote_version)
    if lv < rv:
        return -1
    if lv > rv:
        return 1
    return 0


_FORBIDDEN_ADMIN_KEYS = frozenset(
    {
        "access_token",
        "refresh_token",
        "client_secret",
        "master_key",
        "master_key_b64",
        "key_b64",
        "raw_api_key",
        "plaintext",
        "passphrase",
        "password",
    }
)


def validate_admin_config_no_secrets(payload: Any) -> dict[str, Any]:
    """Rejects tokens, master keys, client secrets, inline Base64 logos, or local filesystem paths."""
    if not isinstance(payload, dict):
        raise DrivePolicyError("admin.json payload must be a JSON object.")

    def _scan(node: Any, path: str) -> None:
        if isinstance(node, dict):
            for k, v in node.items():
                kl = str(k).strip().lower()
                child_path = f"{path}.{k}" if path else str(k)
                if kl in _FORBIDDEN_ADMIN_KEYS:
                    raise DrivePolicyError(f"Forbidden key `{child_path}` cannot be uploaded to Google Drive.")
                if kl == "local_config_path" and v is not None:
                    raise DrivePolicyError(f"Non-null `{child_path}` cannot be uploaded to Google Drive.")
                _scan(v, child_path)
        elif isinstance(node, list):
            for idx, item in enumerate(node):
                _scan(item, f"{path}[{idx}]")
        elif isinstance(node, str):
            stripped = node.strip()
            if stripped.startswith("data:image/"):
                raise DrivePolicyError(f"Inline Base64 image `{path}` cannot be uploaded in admin.json.")
            if stripped.startswith("AIza") or stripped.startswith("ya29.") or stripped.startswith("GOCSPX-"):
                raise DrivePolicyError(f"Raw secret value detected at `{path}`.")

    _scan(payload, "")
    profile = payload.get("profile")
    storage = payload.get("storage")
    if isinstance(profile, dict) and isinstance(storage, dict):
        sync_dob = bool(storage.get("synchronize_date_of_birth", storage.get("sync_personal_details", False)))
        sync_logo = bool(storage.get("synchronize_profile_logo", storage.get("sync_profile_image", False)))
        if not sync_dob and profile.get("date_of_birth") is not None:
            raise DrivePolicyError("`date_of_birth` must be stripped when `synchronize_date_of_birth` is false.")
        if not sync_logo and profile.get("profile_logo") is not None:
            raise DrivePolicyError("`profile_logo` must be stripped when `synchronize_profile_logo` is false.")
    return payload


class DriveAdapter:
    """Manages policy-enforced, SQLite-tracked, folder-scoped Google Drive synchronization."""

    def __init__(
        self,
        backend: DriveBackend | None = None,
        credential_store: CredentialStore | None = None,
        profile: str = "default",
        state_path: Path | None = None,
        config_path: Path | None = None,
        sync_db_path: Path | str | None = None,
        initial_entries: list[SyncMappingRecord] | None = None,
        oauth_flow: LoopbackOAuthFlow | None = None,
        max_retries: int = 3,
        backoff_base_seconds: float = 0.05,
    ) -> None:
        self._backend = backend
        self._credential_store = credential_store
        self._profile = profile
        self._state_path = state_path
        self._config_path = config_path
        self._oauth_flow = oauth_flow
        self._max_retries = max_retries
        self._backoff_base_seconds = backoff_base_seconds
        del sync_db_path  # Authoritative SQLite sync store lives in Rust (cuprum_drive.sqlite)

        self._sync_db = InMemorySyncMappingStore(initial_entries=initial_entries)
        self._folder_config = self._load_folder_config()
        self._migrate_legacy_state_if_needed()

    def _migrate_legacy_state_if_needed(self) -> None:
        if self._state_path is None or not self._state_path.exists():
            return
        raw = json.loads(self._state_path.read_text(encoding="utf-8"))
        checksums = dict(raw.get("synced_checksums", {}))
        versions = dict(raw.get("synced_versions", {}))
        for name, sha in checksums.items():
            if self._sync_db.get_entry(name) is None:
                self._sync_db.upsert_entry(
                    SyncMappingRecord(
                        logical_path=name,
                        drive_file_id=None,
                        parent_folder_id=None,
                        local_sha256=sha,
                        remote_sha256=sha,
                        local_mtime=None,
                        remote_mtime=None,
                        last_sync_at=None,
                        sync_status="in_sync",
                        file_version=versions.get(name, "1.0.0"),
                    )
                )

    def _save_legacy_state_snapshot(self) -> None:
        if self._state_path is None:
            return
        entries = self._sync_db.list_entries()
        self._state_path.parent.mkdir(parents=True, exist_ok=True)
        self._state_path.write_text(
            json.dumps(
                {
                    "synced_checksums": {e.logical_path: e.remote_sha256 for e in entries if e.remote_sha256},
                    "synced_versions": {e.logical_path: e.file_version for e in entries},
                },
                indent=2,
            )
            + "\n",
            encoding="utf-8",
        )

    def _load_folder_config(self) -> FolderConnectionConfig | None:
        if self._config_path is None or not self._config_path.exists():
            return None
        raw = yaml.safe_load(self._config_path.read_text(encoding="utf-8")) or {}
        caps_raw = raw.get("capabilities", {})
        caps = FolderCapabilities(
            can_read=bool(caps_raw.get("can_read", False)),
            can_create=bool(caps_raw.get("can_create", False)),
            can_update=bool(caps_raw.get("can_update", False)),
            can_delete=bool(caps_raw.get("can_delete", False)),
            is_folder=bool(caps_raw.get("is_folder", True)),
            read_verified=bool(caps_raw.get("read_verified", False)),
            write_verified=bool(caps_raw.get("write_verified", False)),
            delete_note=str(caps_raw.get("delete_note", "")),
        )
        return FolderConnectionConfig(
            folder_id=raw["folder_id"],
            folder_url=raw["folder_url"],
            folder_name=raw.get("folder_name", ""),
            cuprum_root_id=raw.get("cuprum_root_id", ""),
            subfolders=dict(raw.get("subfolders", {})),
            capabilities=caps,
            sync_mode=raw.get("sync_mode", "manual"),
            oauth_scope=raw.get("oauth_scope", DRIVE_FILE_SCOPE),
            sync_projects=bool(raw.get("sync_projects", False)),
            sync_results=bool(raw.get("sync_results", False)),
            account_email=raw.get("account_email"),
            provider_sub=raw.get("provider_sub"),
            os_user_id=raw.get("os_user_id"),
        )

    def save_folder_config(self, config: FolderConnectionConfig, path: Path | None = None) -> Path | None:
        target = path or self._config_path
        self._folder_config = config
        if target is None:
            return None
        target.parent.mkdir(parents=True, exist_ok=True)
        payload = config.to_safe_yaml_dict()
        for forbidden_key in ("access_token", "refresh_token", "client_secret"):
            payload.pop(forbidden_key, None)
        target.write_text(yaml.safe_dump(payload, sort_keys=False), encoding="utf-8")
        return target

    @property
    def folder_config(self) -> FolderConnectionConfig | None:
        return self._folder_config

    @property
    def sync_db(self) -> InMemorySyncMappingStore:
        return self._sync_db

    def export_sync_entries(self) -> list[dict[str, Any]]:
        return [
            {
                "logical_path": e.logical_path,
                "drive_file_id": e.drive_file_id,
                "parent_folder_id": e.parent_folder_id,
                "local_sha256": e.local_sha256,
                "remote_sha256": e.remote_sha256,
                "local_mtime": e.local_mtime,
                "remote_mtime": e.remote_mtime,
                "last_sync_at": e.last_sync_at,
                "sync_status": e.sync_status,
                "file_version": e.file_version,
            }
            for e in self._sync_db.list_entries()
        ]

    def _require_auth(self) -> OAuthTokenBundle:
        if self._credential_store is None:
            raise PermissionError("No CredentialStore configured for Google Drive.")
        token = self._credential_store.load_token(self._profile)
        if token is None or not token.access_token:
            raise PermissionError("Google Drive OAuth2 credentials are not configured.")
        if token.is_expired():
            if self._oauth_flow is not None and token.refresh_token:
                refreshed = self._oauth_flow.refresh_access_token(token)
                self._credential_store.save_token(self._profile, refreshed)
                token = refreshed
            else:
                raise TokenExpiredError(
                    "Google Drive OAuth2 credentials have expired; re-authenticate or refresh token."
                )
        if self._backend is None:
            raise RuntimeError("No Google Drive backend adapter configured.")
        return token

    @staticmethod
    def validate_upload_policy(path: Path, artifact_kind: str = "registry_manifest") -> None:
        suffix = path.suffix.lower()
        name_lower = path.name.lower()
        if suffix in FORBIDDEN_BINARY_EXTENSIONS or name_lower.endswith(".tar.gz") or name_lower.endswith(".tar.xz"):
            raise DrivePolicyError(
                f"Upload rejected for `{path.name}`: Google Drive must never store binaries or container images."
            )
        if artifact_kind in {"registry_manifest", "schema", "category_index", "user_config"}:
            if suffix not in ALLOWED_CONFIG_MANIFEST_EXTENSIONS:
                raise DrivePolicyError(
                    f"Unsupported extension `{suffix}` for `{artifact_kind}`; only JSON/YAML allowed."
                )

    def _with_retry(self, fn: Any) -> Any:
        last_exc: Exception | None = None
        for attempt in range(self._max_retries):
            try:
                return fn()
            except TransientDriveError as exc:
                last_exc = exc
                time.sleep(self._backoff_base_seconds * (2**attempt))
            except (
                DriveAccessDeniedError,
                DriveInsufficientPermissionsError,
                DriveFolderNotFoundError,
                TokenExpiredError,
                DrivePolicyError,
                DriveSyncConflictError,
            ):
                raise
            except Exception as exc:
                raise RuntimeError(redact_sensitive_text(str(exc))) from exc
        raise RuntimeError(f"Drive operation failed after {self._max_retries} retries: {last_exc}")

    def discover_account_identity(self) -> dict[str, Any]:
        """Queries authenticated Google account email and persists it inside CredentialStore."""
        token = self._require_auth()
        if self._backend is None or not hasattr(self._backend, "get_authenticated_user"):
            return {"email_address": token.account_email, "display_name": token.display_name}
        info = self._with_retry(lambda: self._backend.get_authenticated_user(token))  # type: ignore[attr-defined]
        email = info.get("email_address")
        display = info.get("display_name")
        if email and (email != token.account_email or display != token.display_name) and self._credential_store is not None:
            updated = OAuthTokenBundle(
                access_token=token.access_token,
                refresh_token=token.refresh_token,
                token_uri=token.token_uri,
                scopes=token.scopes,
                expires_at_epoch=token.expires_at_epoch,
                picker_granted_folder_ids=token.picker_granted_folder_ids,
                account_email=email,
                display_name=display,
                environment=token.environment,
                provider_sub=token.provider_sub,
                email_verified=token.email_verified,
                os_user_id=token.os_user_id,
            )
            self._credential_store.save_token(self._profile, updated)
        return info

    def connect_folder(
        self,
        folder_url: str,
        *,
        config_path: Path | None = None,
        verify_write: bool = True,
        sync_mode: str = "manual",
        require_picker_grant: bool = True,
        allow_public_link: bool = False,
        sync_projects: bool = False,
        sync_results: bool = False,
    ) -> FolderConnectionResult:
        folder_id = parse_drive_folder_url(folder_url)
        token = self._require_auth()
        assert self._backend is not None

        if require_picker_grant and not token.grants_folder_via_picker(folder_id):
            raise DriveAccessDeniedError(
                f"Folder `{folder_id}` has not been authorized via Google Picker under `{DRIVE_FILE_SCOPE}`. "
                "Possession of a folder URL alone does not grant Drive API access; select the folder with `cuprum drive picker`."
            )

        if not hasattr(self._backend, "get_folder_metadata"):
            raise RuntimeError("Configured Drive backend does not support folder metadata verification.")

        meta: RemoteFolderMetadata = self._with_retry(
            lambda: self._backend.get_folder_metadata(token, folder_id)  # type: ignore[attr-defined]
        )
        if getattr(meta, "trashed", False):
            raise DriveFolderNotFoundError(
                f"Drive folder `{meta.name}` ({folder_id}) is trashed. Restore it or select a non-trashed folder."
            )
        if meta.mime_type != DRIVE_FOLDER_MIME:
            raise DriveFolderUrlError(f"Drive item `{folder_id}` is not a folder (mimeType={meta.mime_type}).")

        security_warnings: list[str] = []
        if getattr(meta, "anyone_with_link_editor", False):
            warning = (
                f"SECURITY WARNING: Drive folder '{meta.name}' ({folder_id}) is shared as "
                "'Anyone with the link — Editor'. A public folder link is not private authentication; "
                "external editors could modify remote manifests. Pass explicit allow_public_link=True / "
                "--allow-public-link only if you accept this risk, and prefer private Google Picker access."
            )
            if not allow_public_link:
                raise DriveAccessDeniedError(warning)
            security_warnings.append(warning)

        caps = meta.capabilities
        if not caps.can_read:
            raise DriveAccessDeniedError(
                f"Account lacks read permission on Drive folder `{folder_id}`. Supply an accessible folder."
            )

        self._with_retry(
            lambda: self._backend.list_folder_children(token, folder_id)  # type: ignore[attr-defined]
        )
        caps.read_verified = True

        if verify_write:
            if not (caps.can_create and caps.can_update):
                raise DriveInsufficientPermissionsError(
                    f"Folder `{meta.name}` ({folder_id}) is read-only or lacks write capabilities "
                    f"(can_read={caps.can_read}, can_create={caps.can_create}, "
                    f"can_update={caps.can_update}, can_delete={caps.can_delete})."
                )
            probe_name = f".cuprum_write_probe_{uuid.uuid4().hex[:8]}.json"
            probe_id = self._with_retry(
                lambda: self._backend.create_or_update_probe(token, folder_id, probe_name, b'{"probe":true}\n')  # type: ignore[attr-defined]
            )
            caps.write_verified = True
            if caps.can_delete and hasattr(self._backend, "delete_probe_file"):
                self._with_retry(
                    lambda: self._backend.delete_probe_file(token, probe_id)  # type: ignore[attr-defined]
                )
                caps.delete_note = "Delete capability available; temporary probe cleaned up."
            else:
                caps.delete_note = "Read/write verified without delete permission; user files remain protected."

        if meta.name.lower() == "cuprum":
            cuprum_root_id = folder_id
        else:
            try:
                cuprum_root_id = self._with_retry(
                    lambda: self._backend.ensure_subfolder(token, folder_id, "Cuprum", case_insensitive=True)  # type: ignore[attr-defined]
                )
            except TypeError:
                cuprum_root_id = self._with_retry(
                    lambda: self._backend.ensure_subfolder(token, folder_id, "Cuprum")  # type: ignore[attr-defined]
                )
        subfolders: dict[str, str] = {}
        for sub in CUPRUM_SUBFOLDERS:
            subfolders[sub] = self._with_retry(
                lambda s=sub: self._backend.ensure_subfolder(token, cuprum_root_id, s)  # type: ignore[attr-defined]
            )

        acct_email = token.account_email
        if acct_email is None and hasattr(self._backend, "get_authenticated_user"):
            acct_email = self.discover_account_identity().get("email_address")

        conn_cfg = FolderConnectionConfig(
            folder_id=folder_id,
            folder_url=folder_url.strip(),
            folder_name=meta.name,
            cuprum_root_id=cuprum_root_id,
            subfolders=subfolders,
            capabilities=caps,
            sync_mode=sync_mode,
            oauth_scope=token.scopes[0] if token.scopes else DRIVE_FILE_SCOPE,
            sync_projects=sync_projects,
            sync_results=sync_results,
            account_email=acct_email,
            provider_sub=token.provider_sub,
            os_user_id=token.os_user_id,
        )
        self.save_folder_config(conn_cfg, path=config_path)

        return FolderConnectionResult(
            connected=True,
            config=conn_cfg,
            initialized_subfolders=list(CUPRUM_SUBFOLDERS),
            message=(
                f"Connected to Drive folder '{meta.name}' ({folder_id}); "
                f"capabilities read={caps.can_read}, create={caps.can_create}, "
                f"update={caps.can_update}, delete={caps.can_delete}."
                + (f" WARNINGS: {'; '.join(security_warnings)}" if security_warnings else "")
            ),
            security_warnings=security_warnings,
        )

    def ensure_cuprum_workspace(
        self,
        *,
        folder_name: str = "CUPRUM",
        config_path: Path | None = None,
        verify_write: bool = True,
        sync_mode: str = "manual",
        sync_projects: bool = False,
        sync_results: bool = False,
    ) -> FolderConnectionResult:
        """Creates or reuses the app-owned top-level `CUPRUM` folder in Drive and initializes subfolders."""
        token = self._require_auth()
        if not hasattr(self._backend, "ensure_root_cuprum_folder"):
            raise RuntimeError("Configured Drive backend does not support automatic `CUPRUM` folder creation.")
        folder_id = self._with_retry(
            lambda: self._backend.ensure_root_cuprum_folder(token, name=folder_name)  # type: ignore[attr-defined]
        )
        updated_tok = authorize_folder_via_picker(
            token,
            PickerSelectionGrant(folder_id=folder_id, granted_by_picker=True),
        )
        if self._credential_store is not None:
            self._credential_store.save_token(self._profile, updated_tok)
            if updated_tok.account_email and updated_tok.account_email != self._profile:
                self._credential_store.save_token(updated_tok.account_email, updated_tok)
        return self.connect_folder(
            f"https://drive.google.com/drive/folders/{folder_id}",
            config_path=config_path,
            verify_write=verify_write,
            sync_mode=sync_mode,
            require_picker_grant=False,
            allow_public_link=False,
            sync_projects=sync_projects,
            sync_results=sync_results,
        )

    def _resolve_subfolder_id(self, subfolder: str) -> str:
        if self._folder_config is None:
            raise DriveFolderNotFoundError("No Google Drive folder connected; call connect_folder() first.")
        fid = self._folder_config.subfolders.get(subfolder)
        if not fid:
            raise DriveFolderNotFoundError(f"Cuprum subfolder `{subfolder}` is missing from folder configuration.")
        return validate_folder_id(fid)

    def list_files(self, folder_id: str) -> list[RemoteDriveFile]:
        """Lists files strictly inside `folder_id` (no global listing)."""
        validate_folder_id(folder_id)
        token = self._require_auth()
        assert self._backend is not None
        if hasattr(self._backend, "list_files_in_folder"):
            return self._with_retry(lambda: self._backend.list_files_in_folder(token, folder_id))  # type: ignore[attr-defined]
        return self._with_retry(lambda: self._backend.list_files(token))

    def list_registry_files(self) -> list[RemoteDriveFile]:
        return self.list_files(self._resolve_subfolder_id("registry"))

    def list_schema_files(self) -> list[RemoteDriveFile]:
        return self.list_files(self._resolve_subfolder_id("schemas"))

    def list_config_files(self) -> list[RemoteDriveFile]:
        return self.list_files(self._resolve_subfolder_id("configs"))

    def list_backup_files(self) -> list[RemoteDriveFile]:
        return self.list_files(self._resolve_subfolder_id("backups"))

    def list_project_files(self) -> list[RemoteDriveFile]:
        return self.list_files(self._resolve_subfolder_id("projects"))

    def list_simulation_result_files(self) -> list[RemoteDriveFile]:
        return self.list_files(self._resolve_subfolder_id("simulation_results"))

    def resolve_conflict(
        self,
        conflict_id: int,
        resolution: str,
        *,
        local_dir: Path | None = None,
        target_subfolder: str = "registry",
    ) -> dict[str, Any]:
        """Resolves a recorded sync conflict using keep_local, keep_remote, or keep_both."""
        conflicts = self._sync_db.list_unresolved_conflicts()
        target = next((c for c in conflicts if c["conflict_id"] == conflict_id), None)
        if target is None:
            raise DriveFolderNotFoundError(f"Unresolved conflict `{conflict_id}` not found.")

        logical_path = str(target["logical_path"])
        filename = Path(logical_path).name
        preserved = Path(str(target["preserved_remote_path"]))
        dest_dir = local_dir or preserved.parent

        if resolution == "keep_local":
            local_file = dest_dir / filename
            if local_file.exists():
                self.upload_registry(local_file, force_overwrite=True, target_subfolder=target_subfolder)
        elif resolution == "keep_remote":
            local_file = dest_dir / filename
            if preserved.exists():
                local_file.write_bytes(preserved.read_bytes())
                self.download_registry(dest_dir, filename_filter={filename}, target_subfolder=target_subfolder)
        elif resolution != "keep_both":
            raise ValueError(f"Unsupported conflict resolution `{resolution}`.")

        resolved = self._sync_db.resolve_conflict(conflict_id, resolution)
        assert resolved is not None
        return resolved

    def _list_scoped_files(self, token: OAuthTokenBundle, target_subfolder: str) -> tuple[str | None, list[RemoteDriveFile]]:
        if hasattr(self._backend, "list_files_in_folder"):
            if self._folder_config is not None and target_subfolder in self._folder_config.subfolders:
                folder_id = validate_folder_id(self._folder_config.subfolders[target_subfolder])
                return folder_id, self._with_retry(lambda: self._backend.list_files_in_folder(token, folder_id))  # type: ignore[attr-defined]
            if self._folder_config is not None:
                folder_id = validate_folder_id(self._folder_config.folder_id)
                return folder_id, self._with_retry(lambda: self._backend.list_files_in_folder(token, folder_id))  # type: ignore[attr-defined]
            raise DriveFolderNotFoundError("Folder-scoped backend requires connect_folder() before syncing.")
        return None, self._with_retry(lambda: self._backend.list_files(token))

    def upload_registry(
        self,
        file: str | Path,
        *,
        version: str = "1.0.0",
        artifact_kind: str = "registry_manifest",
        explicit_permission: bool = True,
        force_overwrite: bool = False,
        target_subfolder: str = "registry",
    ) -> dict[str, Any]:
        if not explicit_permission:
            raise PermissionError("Explicit upload permission is required before uploading to Google Drive.")
        path = Path(file)
        if not path.exists():
            raise FileNotFoundError(f"File to upload not found: {path}")
        self.validate_upload_policy(path, artifact_kind=artifact_kind)

        token = self._require_auth()
        assert self._backend is not None
        local_sha = compute_sha256(path)
        local_mtime = datetime.fromtimestamp(path.stat().st_mtime, tz=timezone.utc).isoformat()
        logical_key = f"{target_subfolder}/{path.name}" if self._folder_config else path.name

        parent_id, remote_files = self._list_scoped_files(token, target_subfolder)
        existing_entry = self._sync_db.get_entry(logical_key) or self._sync_db.get_entry(path.name)

        existing_remote: RemoteDriveFile | None = None
        if existing_entry and existing_entry.drive_file_id:
            existing_remote = next(
                (rf for rf in remote_files if rf.file_id == existing_entry.drive_file_id),
                None,
            )
        if existing_remote is None:
            matches = sorted([rf for rf in remote_files if rf.name == path.name], key=lambda r: r.file_id)
            if matches:
                existing_remote = matches[0]

        last_synced_sha = existing_entry.remote_sha256 if existing_entry else None
        if (
            existing_remote is not None
            and not force_overwrite
            and last_synced_sha is not None
            and existing_remote.sha256 != last_synced_sha
            and existing_remote.sha256 != local_sha
        ):
            raise DriveSyncConflictError(
                f"Remote `{path.name}` changed (remote={existing_remote.sha256[:12]}, "
                f"last_synced={last_synced_sha[:12]}, local={local_sha[:12]})."
            )

        content = path.read_bytes()
        target_file_id = existing_remote.file_id if existing_remote else (existing_entry.drive_file_id if existing_entry else None)

        if hasattr(self._backend, "upsert_file_in_folder") and parent_id is not None:
            uploaded = self._with_retry(
                lambda: self._backend.upsert_file_in_folder(  # type: ignore[attr-defined]
                    token,
                    path.name,
                    content,
                    local_sha,
                    version,
                    folder_id=parent_id,
                    existing_file_id=target_file_id,
                )
            )
        else:
            uploaded = self._with_retry(
                lambda: self._backend.upload_file(token, path.name, content, local_sha, version)
            )

        if uploaded.sha256 != local_sha:
            raise ValueError(
                f"Remote upload integrity mismatch for `{path.name}`: expected {local_sha}, got {uploaded.sha256}"
            )

        now_iso = datetime.now(timezone.utc).isoformat()
        self._sync_db.upsert_entry(
            SyncMappingRecord(
                logical_path=logical_key,
                drive_file_id=uploaded.file_id,
                parent_folder_id=parent_id or uploaded.parent_id,
                local_sha256=local_sha,
                remote_sha256=uploaded.sha256,
                local_mtime=local_mtime,
                remote_mtime=uploaded.modified_time,
                last_sync_at=now_iso,
                sync_status="in_sync",
                file_version=uploaded.version,
            )
        )
        self._save_legacy_state_snapshot()
        return {
            "file_id": uploaded.file_id,
            "name": uploaded.name,
            "parent_id": parent_id or uploaded.parent_id,
            "sha256": uploaded.sha256,
            "version": uploaded.version,
            "preserved_existing_id": target_file_id is not None and uploaded.file_id == target_file_id,
        }

    def upload_admin_config(
        self,
        admin_config: dict[str, Any] | str | bytes,
        *,
        folder_id: str | None = None,
        existing_file_id: str | None = None,
    ) -> dict[str, Any]:
        """Uploads privacy-filtered, encrypted `admin.json` directly to `<folder_id>/admin.json`."""
        target_folder_raw = folder_id or (self._folder_config.folder_id if self._folder_config else "")
        target_folder = validate_folder_id(target_folder_raw)
        if isinstance(admin_config, (bytes, bytearray)):
            parsed = json.loads(admin_config.decode("utf-8"))
        elif isinstance(admin_config, str):
            parsed = json.loads(admin_config)
        else:
            parsed = dict(admin_config)
        validate_admin_config_no_secrets(parsed)

        token = self._require_auth()
        assert self._backend is not None
        if hasattr(self._backend, "get_folder_metadata"):
            meta = self._with_retry(lambda: self._backend.get_folder_metadata(token, target_folder))  # type: ignore[attr-defined]
            if getattr(meta, "trashed", False):
                raise DriveFolderNotFoundError(f"Target folder `{target_folder}` is in Trash.")

        remote_files = self.list_files(target_folder)
        target_id = existing_file_id
        if target_id is None:
            matches = sorted([rf for rf in remote_files if rf.name == "admin.json"], key=lambda r: r.file_id)
            if matches:
                target_id = matches[0].file_id

        content = (json.dumps(parsed, indent=2) + "\n").encode("utf-8")
        local_sha = hashlib.sha256(content).hexdigest()
        version = str(parsed.get("schema_version") or "1.0.0")
        if hasattr(self._backend, "upsert_file_in_folder"):
            uploaded = self._with_retry(
                lambda: self._backend.upsert_file_in_folder(  # type: ignore[attr-defined]
                    token,
                    "admin.json",
                    content,
                    local_sha,
                    version,
                    folder_id=target_folder,
                    existing_file_id=target_id,
                )
            )
        else:
            uploaded = self._with_retry(
                lambda: self._backend.upload_file(token, "admin.json", content, local_sha, version)
            )
        if uploaded.sha256 != local_sha:
            raise ValueError(
                f"Remote upload integrity mismatch for `admin.json`: expected {local_sha}, got {uploaded.sha256}"
            )
        return {
            "file_id": uploaded.file_id,
            "name": uploaded.name,
            "folder_id": target_folder,
            "parent_id": uploaded.parent_id or target_folder,
            "sha256": uploaded.sha256,
            "version": uploaded.version,
            "modified_time": uploaded.modified_time,
            "preserved_existing_id": target_id is not None and uploaded.file_id == target_id,
        }

    def download_admin_config(
        self,
        *,
        folder_id: str | None = None,
        file_id: str | None = None,
    ) -> dict[str, Any]:
        """Downloads `<folder_id>/admin.json` for conflict check or recovery."""
        target_folder_raw = folder_id or (self._folder_config.folder_id if self._folder_config else "")
        target_folder = validate_folder_id(target_folder_raw)
        token = self._require_auth()
        assert self._backend is not None
        if hasattr(self._backend, "get_folder_metadata"):
            meta = self._with_retry(lambda: self._backend.get_folder_metadata(token, target_folder))  # type: ignore[attr-defined]
            if getattr(meta, "trashed", False):
                raise DriveFolderNotFoundError(f"Target folder `{target_folder}` is in Trash.")

        target_id = file_id
        if target_id is None:
            remote_files = self.list_files(target_folder)
            matches = sorted([rf for rf in remote_files if rf.name == "admin.json"], key=lambda r: r.file_id)
            if not matches:
                return {"found": False, "folder_id": target_folder, "admin_config": None}
            target_id = matches[0].file_id

        downloaded = self._with_retry(lambda: self._backend.download_file(token, target_id))
        actual_sha = hashlib.sha256(downloaded.content).hexdigest()
        if downloaded.sha256 and downloaded.sha256 != actual_sha:
            raise ValueError(
                f"Remote download integrity mismatch for `admin.json`: expected {downloaded.sha256}, got {actual_sha}"
            )
        parsed = json.loads(downloaded.content.decode("utf-8"))
        validate_admin_config_no_secrets(parsed)
        return {
            "found": True,
            "file_id": downloaded.file_id,
            "name": downloaded.name,
            "folder_id": target_folder,
            "sha256": actual_sha,
            "modified_time": downloaded.modified_time,
            "admin_config": parsed,
        }

    def download_registry(
        self,
        destination: str | Path,
        *,
        explicit_permission: bool = True,
        filename_filter: set[str] | None = None,
        target_subfolder: str = "registry",
    ) -> list[dict[str, Any]]:
        if not explicit_permission:
            raise PermissionError("Explicit download permission is required before downloading from Google Drive.")
        dest_dir = Path(destination)
        dest_dir.mkdir(parents=True, exist_ok=True)
        token = self._require_auth()
        assert self._backend is not None

        parent_id, remote_files = self._list_scoped_files(token, target_subfolder)
        downloaded: list[dict[str, Any]] = []
        for rf in remote_files:
            if filename_filter is not None and rf.name not in filename_filter:
                continue
            target = dest_dir / Path(rf.name).name
            self.validate_upload_policy(target)
            file_obj = self._with_retry(lambda fid=rf.file_id: self._backend.download_file(token, fid))

            # Write to local temp file first, verify checksum, then atomically replace target
            tmp_target = target.with_name(f".{target.name}.{uuid.uuid4().hex[:8]}.tmp")
            tmp_target.write_bytes(file_obj.content)
            actual_sha = compute_sha256(tmp_target)
            if actual_sha != file_obj.sha256:
                tmp_target.unlink(missing_ok=True)
                raise ValueError(
                    f"Checksum verification failed for `{rf.name}`: expected {file_obj.sha256}, got {actual_sha}"
                )
            tmp_target.replace(target)

            logical_key = f"{target_subfolder}/{rf.name}" if self._folder_config else rf.name
            now_iso = datetime.now(timezone.utc).isoformat()
            local_mtime = datetime.fromtimestamp(target.stat().st_mtime, tz=timezone.utc).isoformat()
            self._sync_db.upsert_entry(
                SyncMappingRecord(
                    logical_path=logical_key,
                    drive_file_id=file_obj.file_id,
                    parent_folder_id=parent_id or file_obj.parent_id,
                    local_sha256=actual_sha,
                    remote_sha256=actual_sha,
                    local_mtime=local_mtime,
                    remote_mtime=file_obj.modified_time,
                    last_sync_at=now_iso,
                    sync_status="in_sync",
                    file_version=file_obj.version,
                )
            )
            downloaded.append(
                {
                    "file_id": file_obj.file_id,
                    "name": rf.name,
                    "path": str(target),
                    "sha256": actual_sha,
                    "version": file_obj.version,
                }
            )

        self._save_legacy_state_snapshot()
        return downloaded

    def sync_status(
        self,
        local_file: str | Path,
        local_version: str = "1.0.0",
        *,
        target_subfolder: str = "registry",
    ) -> dict[str, Any]:
        path = Path(local_file)
        token = self._require_auth()
        assert self._backend is not None
        _, remote_files = self._list_scoped_files(token, target_subfolder)
        remote = next((rf for rf in remote_files if rf.name == path.name), None)
        local_sha = compute_sha256(path) if path.exists() else None
        if remote is None:
            return {"status": "local_only", "local_sha256": local_sha}
        cmp_res = compare_versions(local_version, remote.version)
        in_sync = local_sha == remote.sha256
        return {
            "status": "in_sync" if in_sync else "diverged",
            "version_comparison": cmp_res,
            "local_sha256": local_sha,
            "remote_sha256": remote.sha256,
            "remote_version": remote.version,
            "remote_file_id": remote.file_id,
        }

    def sync_bidirectional(
        self,
        local_dir: Path,
        *,
        target_subfolder: str = "registry",
        version: str = "1.0.0",
        explicit_permission: bool = True,
    ) -> dict[str, Any]:
        """Bidirectional reconciliation preserving local SQLite authority and both versions on conflict."""
        if not explicit_permission:
            raise PermissionError("Explicit sync permission is required.")
        local_dir.mkdir(parents=True, exist_ok=True)
        token = self._require_auth()
        assert self._backend is not None

        parent_id, remote_files = self._list_scoped_files(token, target_subfolder)
        remote_by_name: dict[str, RemoteDriveFile] = {}
        for rf in sorted(remote_files, key=lambda f: f.file_id):
            remote_by_name.setdefault(rf.name, rf)

        local_files = {
            p.name: p
            for p in local_dir.iterdir()
            if p.is_file()
            and p.suffix.lower() in ALLOWED_CONFIG_MANIFEST_EXTENSIONS
            and ".remote_conflict." not in p.name
        }

        all_names = sorted(set(remote_by_name.keys()) | set(local_files.keys()))
        uploaded: list[dict[str, Any]] = []
        downloaded: list[dict[str, Any]] = []
        conflicts: list[dict[str, Any]] = []
        unchanged: list[str] = []

        for name in all_names:
            logical_key = f"{target_subfolder}/{name}" if self._folder_config else name
            entry = self._sync_db.get_entry(logical_key) or self._sync_db.get_entry(name)
            local_path = local_files.get(name)
            remote_file = remote_by_name.get(name)

            local_sha = compute_sha256(local_path) if local_path else None
            remote_sha = remote_file.sha256 if remote_file else None
            base_sha = entry.remote_sha256 if entry else None

            if local_path is not None and remote_file is None:
                self._sync_db.set_checkpoint(target_subfolder, logical_key, "upload", "in_progress")
                # Local-only file -> upload
                uploaded.append(
                    self.upload_registry(
                        local_path,
                        version=version,
                        explicit_permission=True,
                        target_subfolder=target_subfolder,
                    )
                )
                self._sync_db.set_checkpoint(target_subfolder, logical_key, "upload", "done")
            elif local_path is None and remote_file is not None:
                self._sync_db.set_checkpoint(target_subfolder, logical_key, "download", "in_progress")
                # Remote-only file -> download
                downloaded.extend(
                    self.download_registry(
                        local_dir,
                        explicit_permission=True,
                        filename_filter={name},
                        target_subfolder=target_subfolder,
                    )
                )
                self._sync_db.set_checkpoint(target_subfolder, logical_key, "download", "done")
            elif local_sha == remote_sha:
                self._sync_db.set_checkpoint(target_subfolder, logical_key, "noop", "done")
                unchanged.append(name)
            else:
                local_changed = base_sha is None or local_sha != base_sha
                remote_changed = base_sha is None or remote_sha != base_sha

                if local_changed and not remote_changed:
                    assert local_path is not None
                    self._sync_db.set_checkpoint(target_subfolder, logical_key, "upload", "in_progress")
                    uploaded.append(
                        self.upload_registry(
                            local_path,
                            version=version,
                            explicit_permission=True,
                            target_subfolder=target_subfolder,
                        )
                    )
                    self._sync_db.set_checkpoint(target_subfolder, logical_key, "upload", "done")
                elif remote_changed and not local_changed:
                    self._sync_db.set_checkpoint(target_subfolder, logical_key, "download", "in_progress")
                    downloaded.extend(
                        self.download_registry(
                            local_dir,
                            explicit_permission=True,
                            filename_filter={name},
                            target_subfolder=target_subfolder,
                        )
                    )
                    self._sync_db.set_checkpoint(target_subfolder, logical_key, "download", "done")
                else:
                    # Simultaneous modification conflict -> preserve BOTH versions!
                    assert remote_file is not None and local_path is not None
                    remote_obj = self._with_retry(
                        lambda fid=remote_file.file_id: self._backend.download_file(token, fid)
                    )
                    ts_tag = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ")
                    conflict_copy = local_dir / f"{local_path.stem}.remote_conflict.{ts_tag}{local_path.suffix}"
                    conflict_copy.write_bytes(remote_obj.content)
                    self._sync_db.record_conflict(
                        logical_path=logical_key,
                        drive_file_id=remote_file.file_id,
                        local_sha256=local_sha,
                        remote_sha256=remote_sha,
                        preserved_remote_path=str(conflict_copy),
                    )
                    self._sync_db.upsert_entry(
                        SyncMappingRecord(
                            logical_path=logical_key,
                            drive_file_id=remote_file.file_id,
                            parent_folder_id=parent_id or remote_file.parent_id,
                            local_sha256=local_sha,
                            remote_sha256=remote_sha,
                            local_mtime=datetime.fromtimestamp(local_path.stat().st_mtime, tz=timezone.utc).isoformat(),
                            remote_mtime=remote_file.modified_time,
                            last_sync_at=entry.last_sync_at if entry else None,
                            sync_status="conflict",
                            file_version=remote_file.version,
                        )
                    )
                    conflicts.append(
                        {
                            "name": name,
                            "drive_file_id": remote_file.file_id,
                            "local_path": str(local_path),
                            "preserved_remote_copy": str(conflict_copy),
                        }
                    )

        return {
            "mode": "bidirectional",
            "uploaded": uploaded,
            "downloaded": downloaded,
            "conflicts": conflicts,
            "unchanged": unchanged,
        }

    def sync_now(
        self,
        local_files_or_dir: list[Path] | Path,
        *,
        version: str = "1.0.0",
        explicit_permission: bool = True,
        target_subfolder: str = "registry",
    ) -> dict[str, Any]:
        if isinstance(local_files_or_dir, Path) and local_files_or_dir.is_dir():
            return self.sync_bidirectional(
                local_files_or_dir,
                target_subfolder=target_subfolder,
                version=version,
                explicit_permission=explicit_permission,
            )
        local_files = [local_files_or_dir] if isinstance(local_files_or_dir, Path) else list(local_files_or_dir)
        uploaded: list[dict[str, Any]] = []
        downloaded: list[dict[str, Any]] = []
        conflicts: list[dict[str, Any]] = []
        for path in local_files:
            try:
                uploaded.append(
                    self.upload_registry(
                        path,
                        version=version,
                        explicit_permission=explicit_permission,
                        target_subfolder=target_subfolder,
                    )
                )
            except DriveSyncConflictError:
                res = self.sync_bidirectional(
                    path.parent,
                    target_subfolder=target_subfolder,
                    version=version,
                    explicit_permission=explicit_permission,
                )
                conflicts.extend(res.get("conflicts", []))
                downloaded.extend(res.get("downloaded", []))
        return {
            "mode": "bidirectional" if (conflicts or downloaded) else "manual",
            "uploaded_count": len(uploaded),
            "downloaded_count": len(downloaded),
            "conflict_count": len(conflicts),
            "files": uploaded,
            "conflicts": conflicts,
        }


class BackgroundDriveSync:
    """Periodic background synchronization worker preserving primary local SQLite state."""

    def __init__(
        self,
        adapter: DriveAdapter,
        files_provider: Any,
        interval_seconds: float = 300.0,
        version: str = "1.0.0",
    ) -> None:
        self._adapter = adapter
        self._files_provider = files_provider
        self._interval_seconds = interval_seconds
        self._version = version
        self._stop_event = threading.Event()
        self._thread: threading.Thread | None = None
        self.sync_runs: int = 0
        self.last_result: dict[str, Any] | None = None
        self.last_error: str | None = None

    def start(self) -> None:
        if self._thread is not None and self._thread.is_alive():
            return
        self._stop_event.clear()
        self._thread = threading.Thread(target=self._run_loop, daemon=True)
        self._thread.start()

    def _run_loop(self) -> None:
        while not self._stop_event.is_set():
            try:
                files = list(self._files_provider())
                self.last_result = self._adapter.sync_now(
                    files,
                    version=self._version,
                    explicit_permission=True,
                )
                self.last_error = None
            except Exception as exc:
                self.last_error = redact_sensitive_text(str(exc))
            finally:
                self.sync_runs += 1
            if self._stop_event.wait(self._interval_seconds):
                break

    def stop(self, timeout: float = 2.0) -> None:
        self._stop_event.set()
        if self._thread is not None:
            self._thread.join(timeout=timeout)
