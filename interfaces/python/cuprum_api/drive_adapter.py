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
from pathlib import Path
from typing import Any, Protocol
from urllib.parse import parse_qs, urlparse

import yaml

from .authentication import (
    DRIVE_FILE_SCOPE,
    CredentialStore,
    OAuthTokenBundle,
    TokenExpiredError,
    redact_sensitive_text,
)
from .serialization import compute_sha256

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
_FOLDER_ID_RE = re.compile(r"^[A-Za-z0-9_-]{10,128}$")
CUPRUM_SUBFOLDERS = ("registry", "schemas", "configs", "backups")


class DrivePolicyError(ValueError):
    """Raised when an upload violates Google Drive storage policy."""


class DriveSyncConflictError(RuntimeError):
    """Raised when local and remote Drive versions diverge."""


class TransientDriveError(RuntimeError):
    """Raised on retryable network/API errors (e.g., 429, 503)."""


class DriveFolderUrlError(ValueError):
    """Raised when a supplied Google Drive folder URL is invalid."""


class DriveAccessDeniedError(PermissionError):
    """Raised when the authenticated OAuth user cannot access the folder."""


class DriveInsufficientPermissionsError(PermissionError):
    """Raised when folder permissions are insufficient (e.g., read-only)."""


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

    def to_safe_yaml_dict(self) -> dict[str, Any]:
        """Serializes sync configuration locally without any OAuth tokens or secrets."""
        return {
            "folder_id": self.folder_id,
            "folder_url": self.folder_url,
            "folder_name": self.folder_name,
            "cuprum_root_id": self.cuprum_root_id,
            "subfolders": dict(self.subfolders),
            "capabilities": self.capabilities.to_dict(),
            "sync_mode": self.sync_mode,
            "oauth_scope": self.oauth_scope,
        }


@dataclass(slots=True)
class FolderConnectionResult:
    connected: bool
    config: FolderConnectionConfig
    initialized_subfolders: list[str]
    message: str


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


@dataclass(slots=True)
class SyncState:
    synced_checksums: dict[str, str] = field(default_factory=dict)
    synced_versions: dict[str, str] = field(default_factory=dict)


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
    """Returns -1 if local < remote, 0 if equal, 1 if local > remote."""
    lv = parse_semver(local_version)
    rv = parse_semver(remote_version)
    if lv < rv:
        return -1
    if lv > rv:
        return 1
    return 0


class DriveAdapter:
    """Manages policy-enforced, checksum-verified Google Drive registry synchronization."""

    def __init__(
        self,
        backend: DriveBackend | None = None,
        credential_store: CredentialStore | None = None,
        profile: str = "default",
        state_path: Path | None = None,
        config_path: Path | None = None,
        max_retries: int = 3,
        backoff_base_seconds: float = 0.05,
    ) -> None:
        self._backend = backend
        self._credential_store = credential_store
        self._profile = profile
        self._state_path = state_path
        self._config_path = config_path
        self._max_retries = max_retries
        self._backoff_base_seconds = backoff_base_seconds
        self._sync_state = self._load_state()
        self._folder_config = self._load_folder_config()

    def _load_state(self) -> SyncState:
        if self._state_path is not None and self._state_path.exists():
            raw = json.loads(self._state_path.read_text(encoding="utf-8"))
            return SyncState(
                synced_checksums=dict(raw.get("synced_checksums", {})),
                synced_versions=dict(raw.get("synced_versions", {})),
            )
        return SyncState()

    def _save_state(self) -> None:
        if self._state_path is None:
            return
        self._state_path.parent.mkdir(parents=True, exist_ok=True)
        self._state_path.write_text(
            json.dumps(
                {
                    "synced_checksums": self._sync_state.synced_checksums,
                    "synced_versions": self._sync_state.synced_versions,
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
        )

    def save_folder_config(self, config: FolderConnectionConfig, path: Path | None = None) -> Path | None:
        target = path or self._config_path
        self._folder_config = config
        if target is None:
            return None
        target.parent.mkdir(parents=True, exist_ok=True)
        payload = config.to_safe_yaml_dict()
        # Defensive guard: never persist tokens into Drive sync config
        for forbidden_key in ("access_token", "refresh_token", "client_secret"):
            payload.pop(forbidden_key, None)
        target.write_text(yaml.safe_dump(payload, sort_keys=False), encoding="utf-8")
        return target

    @property
    def folder_config(self) -> FolderConnectionConfig | None:
        return self._folder_config

    def _require_auth(self) -> OAuthTokenBundle:
        if self._credential_store is None:
            raise PermissionError("No CredentialStore configured for Google Drive.")
        token = self._credential_store.load_token(self._profile)
        if token is None or not token.access_token:
            raise PermissionError("Google Drive OAuth2 credentials are not configured.")
        if token.is_expired():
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
            except (DriveAccessDeniedError, DriveInsufficientPermissionsError, TokenExpiredError, DrivePolicyError, DriveSyncConflictError):
                raise
            except Exception as exc:
                raise RuntimeError(redact_sensitive_text(str(exc))) from exc
        raise RuntimeError(f"Drive operation failed after {self._max_retries} retries: {last_exc}")

    def connect_folder(
        self,
        folder_url: str,
        *,
        config_path: Path | None = None,
        verify_write: bool = True,
        sync_mode: str = "manual",
        require_picker_grant: bool = True,
    ) -> FolderConnectionResult:
        """Validates a Drive folder URL, verifies OAuth access & capabilities, and initializes Cuprum dirs."""
        folder_id = parse_drive_folder_url(folder_url)
        token = self._require_auth()
        assert self._backend is not None

        if require_picker_grant and not token.grants_folder_via_picker(folder_id):
            raise DriveAccessDeniedError(
                f"Folder `{folder_id}` has not been authorized via Google Picker under `{DRIVE_FILE_SCOPE}`. "
                "Possession of a folder URL alone does not grant Drive API access; select the folder in Picker or authorize access."
            )

        if not hasattr(self._backend, "get_folder_metadata"):
            raise RuntimeError("Configured Drive backend does not support folder metadata verification.")

        meta: RemoteFolderMetadata = self._with_retry(
            lambda: self._backend.get_folder_metadata(token, folder_id)  # type: ignore[attr-defined]
        )
        if meta.mime_type != DRIVE_FOLDER_MIME:
            raise DriveFolderUrlError(f"Drive item `{folder_id}` is not a folder (mimeType={meta.mime_type}).")

        caps = meta.capabilities
        if not caps.can_read:
            raise DriveAccessDeniedError(
                f"Account lacks read permission on Drive folder `{folder_id}`. Supply an accessible folder."
            )

        # Step 5a: Verify actual read capability via supported Drive API list operation
        self._with_retry(
            lambda: self._backend.list_folder_children(token, folder_id)  # type: ignore[attr-defined]
        )
        caps.read_verified = True

        # Step 5b: Verify actual write capability without deleting user files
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

        # Step 6: Initialize Cuprum directory structure inside the folder
        cuprum_root_id = self._with_retry(
            lambda: self._backend.ensure_subfolder(token, folder_id, "cuprum")  # type: ignore[attr-defined]
        )
        subfolders: dict[str, str] = {}
        for sub in CUPRUM_SUBFOLDERS:
            subfolders[sub] = self._with_retry(
                lambda s=sub: self._backend.ensure_subfolder(token, cuprum_root_id, s)  # type: ignore[attr-defined]
            )

        conn_cfg = FolderConnectionConfig(
            folder_id=folder_id,
            folder_url=folder_url.strip(),
            folder_name=meta.name,
            cuprum_root_id=cuprum_root_id,
            subfolders=subfolders,
            capabilities=caps,
            sync_mode=sync_mode,
            oauth_scope=token.scopes[0] if token.scopes else DRIVE_FILE_SCOPE,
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
            ),
        )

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
        remote_files = self._with_retry(lambda: self._backend.list_files(token))
        existing = next((rf for rf in remote_files if rf.name == path.name), None)

        last_synced_sha = self._sync_state.synced_checksums.get(path.name)
        if (
            existing is not None
            and not force_overwrite
            and last_synced_sha is not None
            and existing.sha256 != last_synced_sha
            and existing.sha256 != local_sha
        ):
            raise DriveSyncConflictError(
                f"Remote `{path.name}` changed (remote={existing.sha256[:12]}, "
                f"last_synced={last_synced_sha[:12]}, local={local_sha[:12]})."
            )

        content = path.read_bytes()
        parent_id = (
            self._folder_config.subfolders.get(target_subfolder)
            if self._folder_config is not None
            else None
        )

        if hasattr(self._backend, "upload_temp_and_finalize"):
            uploaded = self._with_retry(
                lambda: self._backend.upload_temp_and_finalize(  # type: ignore[attr-defined]
                    token,
                    path.name,
                    content,
                    local_sha,
                    version,
                    parent_id=parent_id,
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

        self._sync_state.synced_checksums[path.name] = uploaded.sha256
        self._sync_state.synced_versions[path.name] = uploaded.version
        self._save_state()
        return {
            "file_id": uploaded.file_id,
            "name": uploaded.name,
            "sha256": uploaded.sha256,
            "version": uploaded.version,
            "atomic": hasattr(self._backend, "upload_temp_and_finalize"),
        }

    def download_registry(
        self,
        destination: str | Path,
        *,
        explicit_permission: bool = True,
        filename_filter: set[str] | None = None,
    ) -> list[dict[str, Any]]:
        if not explicit_permission:
            raise PermissionError("Explicit download permission is required before downloading from Google Drive.")
        dest_dir = Path(destination)
        dest_dir.mkdir(parents=True, exist_ok=True)
        token = self._require_auth()
        assert self._backend is not None

        remote_files = self._with_retry(lambda: self._backend.list_files(token))
        downloaded: list[dict[str, Any]] = []
        for rf in remote_files:
            if filename_filter is not None and rf.name not in filename_filter:
                continue
            target = dest_dir / Path(rf.name).name
            self.validate_upload_policy(target)
            file_obj = self._with_retry(lambda fid=rf.file_id: self._backend.download_file(token, fid))
            target.write_bytes(file_obj.content)
            actual_sha = compute_sha256(target)
            if actual_sha != file_obj.sha256:
                target.unlink(missing_ok=True)
                raise ValueError(
                    f"Checksum verification failed for `{rf.name}`: expected {file_obj.sha256}, got {actual_sha}"
                )
            self._sync_state.synced_checksums[rf.name] = actual_sha
            self._sync_state.synced_versions[rf.name] = file_obj.version
            downloaded.append({"name": rf.name, "path": str(target), "sha256": actual_sha, "version": file_obj.version})

        self._save_state()
        return downloaded

    def sync_status(self, local_file: str | Path, local_version: str = "1.0.0") -> dict[str, Any]:
        path = Path(local_file)
        token = self._require_auth()
        assert self._backend is not None
        remote_files = self._with_retry(lambda: self._backend.list_files(token))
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
        }

    def sync_now(
        self,
        local_files: list[Path],
        *,
        version: str = "1.0.0",
        explicit_permission: bool = True,
    ) -> dict[str, Any]:
        """Synchronizes local registry/config files to connected Drive folder without deleting user files."""
        uploaded = []
        for path in local_files:
            uploaded.append(
                self.upload_registry(
                    path,
                    version=version,
                    explicit_permission=explicit_permission,
                )
            )
        return {
            "mode": "manual",
            "uploaded_count": len(uploaded),
            "files": uploaded,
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
