"""Google Drive API v3 REST backend and stateful mock backend for permission testing."""

from __future__ import annotations

import hashlib
import json
import urllib.error
import urllib.parse
import urllib.request
import uuid
from dataclasses import dataclass, field
from typing import Any

from cuprum_api.authentication import OAuthTokenBundle, TokenExpiredError, redact_sensitive_text
from cuprum_api.drive_adapter import (
    DRIVE_FOLDER_MIME,
    DriveAccessDeniedError,
    DriveInsufficientPermissionsError,
    FolderCapabilities,
    RemoteDriveFile,
    RemoteFolderMetadata,
    TransientDriveError,
)

DRIVE_API_V3 = "https://www.googleapis.com/drive/v3"
DRIVE_UPLOAD_V3 = "https://www.googleapis.com/upload/drive/v3"


class GoogleDriveV3Backend:
    """Official Google Drive API v3 REST client using OAuth2 bearer tokens."""

    def _request(
        self,
        method: str,
        url: str,
        token: OAuthTokenBundle,
        *,
        body: bytes | None = None,
        headers: dict[str, str] | None = None,
    ) -> bytes:
        if token.is_expired():
            raise TokenExpiredError("Google Drive OAuth2 token has expired.")
        req_headers = {"Authorization": f"Bearer {token.access_token}"}
        if headers:
            req_headers.update(headers)
        req = urllib.request.Request(url, data=body, headers=req_headers, method=method)
        try:
            with urllib.request.urlopen(req, timeout=30) as resp:
                return resp.read()
        except urllib.error.HTTPError as exc:
            if exc.code == 401:
                raise TokenExpiredError("Google Drive API returned 401 Unauthorized (token expired/invalid).") from exc
            if exc.code in {403, 404}:
                raise DriveAccessDeniedError(
                    redact_sensitive_text(f"Drive API {exc.code} accessing resource: {exc.reason}")
                ) from exc
            if exc.code in {429, 500, 502, 503}:
                raise TransientDriveError(f"Drive API transient HTTP {exc.code}") from exc
            raise RuntimeError(redact_sensitive_text(f"Drive API HTTP {exc.code}: {exc.reason}")) from exc
        except urllib.error.URLError as exc:
            raise TransientDriveError(f"Network error talking to Google Drive API: {exc.reason}") from exc

    def get_folder_metadata(self, token: OAuthTokenBundle, folder_id: str) -> RemoteFolderMetadata:
        fields = urllib.parse.quote(
            "id,name,mimeType,capabilities(canListChildren,canAddChildren,canEdit,canDelete)"
        )
        url = f"{DRIVE_API_V3}/files/{urllib.parse.quote(folder_id)}?fields={fields}&supportsAllDrives=true"
        data = json.loads(self._request("GET", url, token).decode("utf-8"))
        caps_raw = data.get("capabilities", {})
        caps = FolderCapabilities(
            can_read=bool(caps_raw.get("canListChildren", False)),
            can_create=bool(caps_raw.get("canAddChildren", False)),
            can_update=bool(caps_raw.get("canEdit", False)),
            can_delete=bool(caps_raw.get("canDelete", False)),
            is_folder=data.get("mimeType") == DRIVE_FOLDER_MIME,
        )
        return RemoteFolderMetadata(
            folder_id=data["id"],
            name=data.get("name", ""),
            mime_type=data.get("mimeType", ""),
            capabilities=caps,
        )

    def list_folder_children(self, token: OAuthTokenBundle, folder_id: str) -> list[dict[str, Any]]:
        q = urllib.parse.quote(f"'{folder_id}' in parents and trashed = false")
        fields = urllib.parse.quote("files(id,name,mimeType,appProperties)")
        url = (
            f"{DRIVE_API_V3}/files?q={q}&fields={fields}"
            "&supportsAllDrives=true&includeItemsFromAllDrives=true"
        )
        data = json.loads(self._request("GET", url, token).decode("utf-8"))
        return list(data.get("files", []))

    def ensure_subfolder(self, token: OAuthTokenBundle, parent_id: str, name: str) -> str:
        children = self.list_folder_children(token, parent_id)
        for child in children:
            if child.get("name") == name and child.get("mimeType") == DRIVE_FOLDER_MIME:
                return str(child["id"])
        meta = json.dumps(
            {"name": name, "mimeType": DRIVE_FOLDER_MIME, "parents": [parent_id]}
        ).encode("utf-8")
        url = f"{DRIVE_API_V3}/files?supportsAllDrives=true"
        created = json.loads(
            self._request(
                "POST",
                url,
                token,
                body=meta,
                headers={"Content-Type": "application/json"},
            ).decode("utf-8")
        )
        return str(created["id"])

    def create_or_update_probe(self, token: OAuthTokenBundle, parent_id: str, name: str, content: bytes) -> str:
        uploaded = self._multipart_create(token, name, content, parent_id, {"cuprum_probe": "true"})
        patch_url = f"{DRIVE_API_V3}/files/{urllib.parse.quote(uploaded['id'])}?supportsAllDrives=true"
        self._request(
            "PATCH",
            patch_url,
            token,
            body=json.dumps({"appProperties": {"cuprum_probe": "verified"}}).encode("utf-8"),
            headers={"Content-Type": "application/json"},
        )
        return str(uploaded["id"])

    def delete_probe_file(self, token: OAuthTokenBundle, file_id: str) -> None:
        url = f"{DRIVE_API_V3}/files/{urllib.parse.quote(file_id)}?supportsAllDrives=true"
        self._request("DELETE", url, token)

    def _multipart_create(
        self,
        token: OAuthTokenBundle,
        name: str,
        content: bytes,
        parent_id: str | None,
        app_properties: dict[str, str],
    ) -> dict[str, Any]:
        boundary = f"cuprum_{uuid.uuid4().hex}"
        meta: dict[str, Any] = {"name": name, "appProperties": app_properties}
        if parent_id:
            meta["parents"] = [parent_id]
        body = (
            f"--{boundary}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n"
            + json.dumps(meta)
            + f"\r\n--{boundary}\r\nContent-Type: application/octet-stream\r\n\r\n"
        ).encode("utf-8") + content + f"\r\n--{boundary}--\r\n".encode("utf-8")
        url = f"{DRIVE_UPLOAD_V3}/files?uploadType=multipart&supportsAllDrives=true&fields=id,name,appProperties"
        return json.loads(
            self._request(
                "POST",
                url,
                token,
                body=body,
                headers={"Content-Type": f"multipart/related; boundary={boundary}"},
            ).decode("utf-8")
        )

    def list_files(self, token: OAuthTokenBundle) -> list[RemoteDriveFile]:
        q = urllib.parse.quote("trashed = false and mimeType != 'application/vnd.google-apps.folder'")
        fields = urllib.parse.quote("files(id,name,mimeType,parents,appProperties)")
        url = f"{DRIVE_API_V3}/files?q={q}&fields={fields}&supportsAllDrives=true&includeItemsFromAllDrives=true"
        data = json.loads(self._request("GET", url, token).decode("utf-8"))
        out: list[RemoteDriveFile] = []
        for f in data.get("files", []):
            props = f.get("appProperties", {})
            out.append(
                RemoteDriveFile(
                    file_id=f["id"],
                    name=f["name"],
                    sha256=props.get("sha256", ""),
                    version=props.get("version", "0.0.0"),
                    content=b"",
                    parent_id=(f.get("parents") or [None])[0],
                )
            )
        return out

    def upload_temp_and_finalize(
        self,
        token: OAuthTokenBundle,
        name: str,
        content: bytes,
        sha256: str,
        version: str,
        *,
        parent_id: str | None = None,
    ) -> RemoteDriveFile:
        tmp_name = f".{name}.{uuid.uuid4().hex[:8]}.tmp"
        created = self._multipart_create(
            token,
            tmp_name,
            content,
            parent_id,
            {"sha256": sha256, "version": version},
        )
        # Finalize via rename to target name
        patch_url = f"{DRIVE_API_V3}/files/{urllib.parse.quote(created['id'])}?supportsAllDrives=true&fields=id,name,appProperties"
        finalized = json.loads(
            self._request(
                "PATCH",
                patch_url,
                token,
                body=json.dumps({"name": name}).encode("utf-8"),
                headers={"Content-Type": "application/json"},
            ).decode("utf-8")
        )
        return RemoteDriveFile(
            file_id=finalized["id"],
            name=finalized["name"],
            sha256=sha256,
            version=version,
            content=content,
            parent_id=parent_id,
        )

    def upload_file(
        self,
        token: OAuthTokenBundle,
        name: str,
        content: bytes,
        sha256: str,
        version: str,
    ) -> RemoteDriveFile:
        return self.upload_temp_and_finalize(token, name, content, sha256, version)

    def download_file(self, token: OAuthTokenBundle, file_id: str) -> RemoteDriveFile:
        meta_url = f"{DRIVE_API_V3}/files/{urllib.parse.quote(file_id)}?fields=id,name,appProperties&supportsAllDrives=true"
        meta = json.loads(self._request("GET", meta_url, token).decode("utf-8"))
        media_url = f"{DRIVE_API_V3}/files/{urllib.parse.quote(file_id)}?alt=media&supportsAllDrives=true"
        content = self._request("GET", media_url, token)
        props = meta.get("appProperties", {})
        return RemoteDriveFile(
            file_id=meta["id"],
            name=meta["name"],
            sha256=props.get("sha256", hashlib.sha256(content).hexdigest()),
            version=props.get("version", "0.0.0"),
            content=content,
        )


@dataclass
class _MockFolderNode:
    folder_id: str
    name: str
    parent_id: str | None
    capabilities: FolderCapabilities
    accessible: bool = True
    mime_type: str = DRIVE_FOLDER_MIME


class StatefulMockDriveBackend:
    """In-memory Drive API v3 simulator enforcing folder ACLs, probes, and atomic staging."""

    def __init__(self) -> None:
        self.folders: dict[str, _MockFolderNode] = {}
        self.files: dict[str, RemoteDriveFile] = {}
        self.probes_created: list[str] = []
        self.probes_deleted: list[str] = []
        self.temp_uploads_seen: list[str] = []

    def add_folder(
        self,
        folder_id: str,
        name: str,
        *,
        parent_id: str | None = None,
        can_read: bool = True,
        can_create: bool = True,
        can_update: bool = True,
        can_delete: bool = True,
        accessible: bool = True,
    ) -> None:
        self.folders[folder_id] = _MockFolderNode(
            folder_id=folder_id,
            name=name,
            parent_id=parent_id,
            capabilities=FolderCapabilities(
                can_read=can_read,
                can_create=can_create,
                can_update=can_update,
                can_delete=can_delete,
            ),
            accessible=accessible,
        )

    def _require_valid_token(self, token: OAuthTokenBundle) -> None:
        if not token.access_token or token.is_expired():
            raise TokenExpiredError("OAuth2 access token is expired or invalid.")

    def get_folder_metadata(self, token: OAuthTokenBundle, folder_id: str) -> RemoteFolderMetadata:
        self._require_valid_token(token)
        node = self.folders.get(folder_id)
        if node is None or not node.accessible:
            raise DriveAccessDeniedError(f"Drive folder `{folder_id}` does not exist or is inaccessible (403/404).")
        return RemoteFolderMetadata(
            folder_id=node.folder_id,
            name=node.name,
            mime_type=node.mime_type,
            capabilities=FolderCapabilities(
                can_read=node.capabilities.can_read,
                can_create=node.capabilities.can_create,
                can_update=node.capabilities.can_update,
                can_delete=node.capabilities.can_delete,
                is_folder=node.mime_type == DRIVE_FOLDER_MIME,
            ),
        )

    def list_folder_children(self, token: OAuthTokenBundle, folder_id: str) -> list[dict[str, Any]]:
        self._require_valid_token(token)
        node = self.folders.get(folder_id)
        if node is None or not node.accessible or not node.capabilities.can_read:
            raise DriveAccessDeniedError(f"Cannot list children of folder `{folder_id}`.")
        items: list[dict[str, Any]] = []
        for f in self.folders.values():
            if f.parent_id == folder_id:
                items.append({"id": f.folder_id, "name": f.name, "mimeType": DRIVE_FOLDER_MIME})
        for rf in self.files.values():
            if rf.parent_id == folder_id:
                items.append({"id": rf.file_id, "name": rf.name, "mimeType": rf.mime_type})
        return items

    def ensure_subfolder(self, token: OAuthTokenBundle, parent_id: str, name: str) -> str:
        self._require_valid_token(token)
        parent = self.folders.get(parent_id)
        if parent is None or not parent.accessible:
            raise DriveAccessDeniedError(f"Parent folder `{parent_id}` is inaccessible.")
        for f in self.folders.values():
            if f.parent_id == parent_id and f.name == name:
                return f.folder_id
        if not parent.capabilities.can_create:
            raise DriveInsufficientPermissionsError(f"Cannot create subfolder `{name}` under `{parent_id}`.")
        new_id = f"fld_{uuid.uuid4().hex[:12]}"
        self.add_folder(
            new_id,
            name,
            parent_id=parent_id,
            can_read=parent.capabilities.can_read,
            can_create=parent.capabilities.can_create,
            can_update=parent.capabilities.can_update,
            can_delete=parent.capabilities.can_delete,
        )
        return new_id

    def create_or_update_probe(self, token: OAuthTokenBundle, parent_id: str, name: str, content: bytes) -> str:
        self._require_valid_token(token)
        parent = self.folders.get(parent_id)
        if parent is None or not parent.capabilities.can_create or not parent.capabilities.can_update:
            raise DriveInsufficientPermissionsError(f"Folder `{parent_id}` lacks create/update permissions.")
        fid = f"probe_{uuid.uuid4().hex[:10]}"
        self.probes_created.append(fid)
        return fid

    def delete_probe_file(self, token: OAuthTokenBundle, file_id: str) -> None:
        self._require_valid_token(token)
        self.probes_deleted.append(file_id)

    def list_files(self, token: OAuthTokenBundle) -> list[RemoteDriveFile]:
        self._require_valid_token(token)
        return list(self.files.values())

    def upload_temp_and_finalize(
        self,
        token: OAuthTokenBundle,
        name: str,
        content: bytes,
        sha256: str,
        version: str,
        *,
        parent_id: str | None = None,
    ) -> RemoteDriveFile:
        self._require_valid_token(token)
        if parent_id is not None:
            parent = self.folders.get(parent_id)
            if parent is None or not parent.accessible:
                raise DriveAccessDeniedError(f"Target folder `{parent_id}` inaccessible.")
            if not (parent.capabilities.can_create and parent.capabilities.can_update):
                raise DriveInsufficientPermissionsError(f"Target folder `{parent_id}` is read-only.")
        tmp_name = f".{name}.{uuid.uuid4().hex[:8]}.tmp"
        self.temp_uploads_seen.append(tmp_name)
        rf = RemoteDriveFile(
            file_id=f"file_{name}",
            name=name,
            sha256=sha256,
            version=version,
            content=content,
            parent_id=parent_id,
        )
        self.files[name] = rf
        return rf

    def upload_file(
        self,
        token: OAuthTokenBundle,
        name: str,
        content: bytes,
        sha256: str,
        version: str,
    ) -> RemoteDriveFile:
        return self.upload_temp_and_finalize(token, name, content, sha256, version)

    def download_file(self, token: OAuthTokenBundle, file_id: str) -> RemoteDriveFile:
        self._require_valid_token(token)
        for rf in self.files.values():
            if rf.file_id == file_id:
                return rf
        raise FileNotFoundError(file_id)
