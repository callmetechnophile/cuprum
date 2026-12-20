"""Google Drive API v3 REST backend and stateful mock backend for permission & sync testing."""

from __future__ import annotations

import hmac
import hashlib
import http.server
import json
import secrets
import threading
import urllib.error
import urllib.parse
import urllib.request
import uuid
from dataclasses import dataclass
from datetime import datetime, timezone
from typing import Any

from cuprum_api.authentication import (
    OAuthTokenBundle,
    TokenExpiredError,
    open_url_in_system_browser,
    redact_sensitive_text,
)
from cuprum_api.drive_adapter import (
    DRIVE_FOLDER_MIME,
    DriveAccessDeniedError,
    DriveFolderNotFoundError,
    DriveInsufficientPermissionsError,
    FolderCapabilities,
    RemoteDriveFile,
    RemoteFolderMetadata,
    TransientDriveError,
    validate_folder_id,
)

DRIVE_API_V3 = "https://www.googleapis.com/drive/v3"
DRIVE_UPLOAD_V3 = "https://www.googleapis.com/upload/drive/v3"


class GoogleDriveV3Backend:
    """Official Google Drive API v3 REST client with folder-scoped pagination and ID-preserving updates."""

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
            if exc.code == 404:
                raise DriveFolderNotFoundError(
                    redact_sensitive_text(f"Drive API 404 resource not found: {exc.reason}")
                ) from exc
            if exc.code == 403:
                raise DriveAccessDeniedError(
                    redact_sensitive_text(f"Drive API 403 accessing resource: {exc.reason}")
                ) from exc
            if exc.code in {429, 500, 502, 503}:
                raise TransientDriveError(f"Drive API transient HTTP {exc.code}") from exc
            raise RuntimeError(redact_sensitive_text(f"Drive API HTTP {exc.code}: {exc.reason}")) from exc
        except urllib.error.URLError as exc:
            raise TransientDriveError(f"Network error talking to Google Drive API: {exc.reason}") from exc

    def get_authenticated_user(self, token: OAuthTokenBundle) -> dict[str, Any]:
        """Retrieves authenticated Google account email and displayName via Drive v3 about endpoint."""
        fields = urllib.parse.quote("user(displayName,emailAddress,permissionId)")
        url = f"{DRIVE_API_V3}/about?fields={fields}"
        data = json.loads(self._request("GET", url, token).decode("utf-8"))
        user = data.get("user", {})
        return {
            "email_address": user.get("emailAddress"),
            "display_name": user.get("displayName"),
            "permission_id": user.get("permissionId"),
        }

    def get_folder_metadata(self, token: OAuthTokenBundle, folder_id: str) -> RemoteFolderMetadata:
        validate_folder_id(folder_id)
        fields = urllib.parse.quote(
            "id,name,mimeType,trashed,permissions(type,role),capabilities(canListChildren,canAddChildren,canEdit,canDelete)"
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
        perms = data.get("permissions") or []
        public_editor_role: str | None = None
        for p in perms:
            if p.get("type") == "anyone" and p.get("role") in ("writer", "editor", "fileOrganizer"):
                public_editor_role = str(p.get("role"))
                break
        return RemoteFolderMetadata(
            folder_id=data["id"],
            name=data.get("name", ""),
            mime_type=data.get("mimeType", ""),
            capabilities=caps,
            trashed=bool(data.get("trashed", False)),
            anyone_with_link_editor=public_editor_role is not None,
            public_link_role=public_editor_role,
        )

    def list_folder_children(self, token: OAuthTokenBundle, folder_id: str) -> list[dict[str, Any]]:
        validate_folder_id(folder_id)
        q = urllib.parse.quote(f"'{folder_id}' in parents and trashed = false")
        fields = urllib.parse.quote("nextPageToken,files(id,name,mimeType,modifiedTime,appProperties)")
        items: list[dict[str, Any]] = []
        page_token: str | None = None
        while True:
            url = (
                f"{DRIVE_API_V3}/files?q={q}&fields={fields}&pageSize=100"
                "&supportsAllDrives=true&includeItemsFromAllDrives=true"
            )
            if page_token:
                url += f"&pageToken={urllib.parse.quote(page_token)}"
            data = json.loads(self._request("GET", url, token).decode("utf-8"))
            items.extend(data.get("files", []))
            page_token = data.get("nextPageToken")
            if not page_token:
                break
        return items

    def ensure_subfolder(
        self,
        token: OAuthTokenBundle,
        parent_id: str,
        name: str,
        *,
        case_insensitive: bool = False,
    ) -> str:
        validate_folder_id(parent_id)
        children = sorted(
            [
                c
                for c in self.list_folder_children(token, parent_id)
                if c.get("mimeType") == DRIVE_FOLDER_MIME
                and (
                    c.get("name", "").lower() == name.lower()
                    if case_insensitive
                    else c.get("name") == name
                )
            ],
            key=lambda c: str(c.get("id", "")),
        )
        if children:
            return str(children[0]["id"])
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

    def ensure_root_cuprum_folder(self, token: OAuthTokenBundle, *, name: str = "CUPRUM") -> str:
        """Finds or creates the app-owned top-level `CUPRUM` folder in My Drive root."""
        clean_name = name.strip() or "CUPRUM"
        q = urllib.parse.quote(
            f"'root' in parents and trashed = false and mimeType = '{DRIVE_FOLDER_MIME}'"
        )
        fields = urllib.parse.quote("nextPageToken,files(id,name,mimeType)")
        matches: list[dict[str, Any]] = []
        page_token: str | None = None
        while True:
            url = f"{DRIVE_API_V3}/files?q={q}&fields={fields}&pageSize=100"
            if page_token:
                url += f"&pageToken={urllib.parse.quote(page_token)}"
            data = json.loads(self._request("GET", url, token).decode("utf-8"))
            for item in data.get("files", []):
                item_name = str(item.get("name") or "")
                if item_name.lower() == clean_name.lower():
                    matches.append(item)
            page_token = data.get("nextPageToken")
            if not page_token:
                break
        if matches:
            matches.sort(key=lambda c: (0 if c.get("name") == clean_name else 1, str(c.get("id", ""))))
            return str(matches[0]["id"])
        meta = json.dumps(
            {
                "name": clean_name,
                "mimeType": DRIVE_FOLDER_MIME,
                "appProperties": {"cuprum_managed": "true"},
            }
        ).encode("utf-8")
        created = json.loads(
            self._request(
                "POST",
                f"{DRIVE_API_V3}/files",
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
        parent_id: str,
        app_properties: dict[str, str],
    ) -> dict[str, Any]:
        validate_folder_id(parent_id)
        boundary = f"cuprum_{uuid.uuid4().hex}"
        meta: dict[str, Any] = {
            "name": name,
            "parents": [parent_id],
            "appProperties": app_properties,
        }
        body = (
            f"--{boundary}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n"
            + json.dumps(meta)
            + f"\r\n--{boundary}\r\nContent-Type: application/octet-stream\r\n\r\n"
        ).encode("utf-8") + content + f"\r\n--{boundary}--\r\n".encode("utf-8")
        url = (
            f"{DRIVE_UPLOAD_V3}/files?uploadType=multipart&supportsAllDrives=true"
            "&fields=id,name,parents,modifiedTime,sha256Checksum,appProperties"
        )
        return json.loads(
            self._request(
                "POST",
                url,
                token,
                body=body,
                headers={"Content-Type": f"multipart/related; boundary={boundary}"},
            ).decode("utf-8")
        )

    def list_files_in_folder(self, token: OAuthTokenBundle, folder_id: str) -> list[RemoteDriveFile]:
        """Lists non-folder files strictly within `folder_id` using pagination."""
        validate_folder_id(folder_id)
        q = urllib.parse.quote(
            f"'{folder_id}' in parents and trashed = false and mimeType != '{DRIVE_FOLDER_MIME}'"
        )
        fields = urllib.parse.quote("nextPageToken,files(id,name,mimeType,parents,modifiedTime,appProperties)")
        out: list[RemoteDriveFile] = []
        page_token: str | None = None
        while True:
            url = (
                f"{DRIVE_API_V3}/files?q={q}&fields={fields}&pageSize=100"
                "&supportsAllDrives=true&includeItemsFromAllDrives=true"
            )
            if page_token:
                url += f"&pageToken={urllib.parse.quote(page_token)}"
            data = json.loads(self._request("GET", url, token).decode("utf-8"))
            for f in data.get("files", []):
                props = f.get("appProperties", {})
                out.append(
                    RemoteDriveFile(
                        file_id=f["id"],
                        name=f["name"],
                        sha256=props.get("sha256", ""),
                        version=props.get("version", "0.0.0"),
                        content=b"",
                        parent_id=(f.get("parents") or [folder_id])[0],
                        modified_time=f.get("modifiedTime"),
                        cuprum_managed=props.get("cuprum_managed") == "true",
                    )
                )
            page_token = data.get("nextPageToken")
            if not page_token:
                break
        return out

    def list_files(self, token: OAuthTokenBundle, folder_id: str | None = None) -> list[RemoteDriveFile]:
        if folder_id is None:
            raise DriveFolderNotFoundError(
                "Folder-scoped listing requires an explicit `folder_id`; global listing is disallowed."
            )
        return self.list_files_in_folder(token, folder_id)

    def update_existing_file(
        self,
        token: OAuthTokenBundle,
        file_id: str,
        content: bytes,
        sha256: str,
        version: str,
        *,
        parent_id: str | None = None,
    ) -> RemoteDriveFile:
        """Atomically updates media and metadata of an existing Drive file ID without duplicates."""
        boundary = f"cuprum_{uuid.uuid4().hex}"
        meta = {
            "appProperties": {
                "sha256": sha256,
                "version": version,
                "cuprum_managed": "true",
            }
        }
        body = (
            f"--{boundary}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n"
            + json.dumps(meta)
            + f"\r\n--{boundary}\r\nContent-Type: application/octet-stream\r\n\r\n"
        ).encode("utf-8") + content + f"\r\n--{boundary}--\r\n".encode("utf-8")
        patch_url = (
            f"{DRIVE_UPLOAD_V3}/files/{urllib.parse.quote(file_id)}"
            "?uploadType=multipart&supportsAllDrives=true"
            "&fields=id,name,parents,modifiedTime,sha256Checksum,appProperties"
        )
        updated = json.loads(
            self._request(
                "PATCH",
                patch_url,
                token,
                body=body,
                headers={"Content-Type": f"multipart/related; boundary={boundary}"},
            ).decode("utf-8")
        )
        server_sha = updated.get("sha256Checksum") or sha256
        return RemoteDriveFile(
            file_id=updated["id"],
            name=updated["name"],
            sha256=server_sha,
            version=version,
            content=content,
            parent_id=parent_id or (updated.get("parents") or [None])[0],
            modified_time=updated.get("modifiedTime"),
            cuprum_managed=True,
        )

    def upsert_file_in_folder(
        self,
        token: OAuthTokenBundle,
        name: str,
        content: bytes,
        sha256: str,
        version: str,
        *,
        folder_id: str,
        existing_file_id: str | None = None,
    ) -> RemoteDriveFile:
        """Updates existing file ID in place, or looks up managed match in `folder_id` before creating."""
        validate_folder_id(folder_id)
        target_id = existing_file_id
        if target_id is None:
            in_folder = self.list_files_in_folder(token, folder_id)
            managed_matches = sorted(
                [f for f in in_folder if f.name == name and f.cuprum_managed],
                key=lambda f: f.file_id,
            )
            if not managed_matches:
                managed_matches = sorted([f for f in in_folder if f.name == name], key=lambda f: f.file_id)
            if managed_matches:
                target_id = managed_matches[0].file_id

        if target_id is not None:
            return self.update_existing_file(
                token,
                target_id,
                content,
                sha256,
                version,
                parent_id=folder_id,
            )

        created = self._multipart_create(
            token,
            name,
            content,
            folder_id,
            {"sha256": sha256, "version": version, "cuprum_managed": "true"},
        )
        return RemoteDriveFile(
            file_id=created["id"],
            name=created["name"],
            sha256=created.get("sha256Checksum") or sha256,
            version=version,
            content=content,
            parent_id=folder_id,
            modified_time=created.get("modifiedTime"),
            cuprum_managed=True,
        )

    def upload_file(
        self,
        token: OAuthTokenBundle,
        name: str,
        content: bytes,
        sha256: str,
        version: str,
        *,
        folder_id: str | None = None,
        existing_file_id: str | None = None,
    ) -> RemoteDriveFile:
        if folder_id is None:
            raise DriveFolderNotFoundError("Target `folder_id` is required for Google Drive uploads.")
        return self.upsert_file_in_folder(
            token,
            name,
            content,
            sha256,
            version,
            folder_id=folder_id,
            existing_file_id=existing_file_id,
        )

    def download_file(self, token: OAuthTokenBundle, file_id: str) -> RemoteDriveFile:
        meta_url = f"{DRIVE_API_V3}/files/{urllib.parse.quote(file_id)}?fields=id,name,parents,modifiedTime,appProperties&supportsAllDrives=true"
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
            parent_id=(meta.get("parents") or [None])[0],
            modified_time=meta.get("modifiedTime"),
            cuprum_managed=props.get("cuprum_managed") == "true",
        )


class LocalGooglePickerFlow:
    """Hosts an ephemeral loopback Google Picker UI so the user grants drive.file access to a folder."""

    def __init__(self, *, app_id: str, developer_key: str | None = None) -> None:
        self.app_id = app_id
        self.developer_key = developer_key

    def build_picker_html(self, *, access_token: str, csrf_state: str) -> str:
        dev_key_line = f".setDeveloperKey({json.dumps(self.developer_key)})" if self.developer_key else ""
        return f"""<!DOCTYPE html>
<html><head><meta charset="utf-8"><title>Cuprum - Select Google Drive Folder</title>
<script src="https://apis.google.com/js/api.js"></script></head>
<body style="font-family:sans-serif;padding:24px;">
<h2>Cuprum Google Drive Folder Selection</h2>
<p id="status">Opening Google Picker...</p>
<script>
const ACCESS_TOKEN = {json.dumps(access_token)};
const CSRF_STATE = {json.dumps(csrf_state)};
function onPickerApiLoad() {{
  const view = new google.picker.DocsView(google.picker.ViewId.FOLDERS)
    .setIncludeFolders(true)
    .setSelectFolderEnabled(true);
  const picker = new google.picker.PickerBuilder()
    .addView(view)
    .setAppId({json.dumps(self.app_id)})
    {dev_key_line}
    .setOAuthToken(ACCESS_TOKEN)
    .setCallback(async (data) => {{
      if (data.action === google.picker.Action.PICKED) {{
        const doc = data.docs[0];
        await fetch('/selected', {{
          method: 'POST',
          headers: {{ 'Content-Type': 'application/json' }},
          body: JSON.stringify({{ state: CSRF_STATE, folder_id: doc.id, name: doc.name }})
        }});
        document.getElementById('status').textContent = 'Folder selected (' + doc.name + '). You may close this window.';
      }} else if (data.action === google.picker.Action.CANCEL) {{
        await fetch('/selected', {{
          method: 'POST',
          headers: {{ 'Content-Type': 'application/json' }},
          body: JSON.stringify({{ state: CSRF_STATE, cancelled: true }})
        }});
        document.getElementById('status').textContent = 'Folder selection cancelled.';
      }}
    }})
    .build();
  picker.setVisible(true);
}}
gapi.load('picker', {{ callback: onPickerApiLoad }});
</script></body></html>"""

    def run_picker(
        self,
        token: OAuthTokenBundle,
        *,
        timeout_seconds: float = 180.0,
        open_browser: bool = True,
        on_ready: Any | None = None,
    ) -> dict[str, Any]:
        if token.is_expired():
            raise TokenExpiredError("Cannot open Google Picker with an expired access token.")
        csrf_state = secrets.token_urlsafe(24)
        picker_nonce = secrets.token_urlsafe(24)
        nonce_lock = threading.Lock()
        nonce_consumed = {"used": False}
        html_payload = self.build_picker_html(access_token=token.access_token, csrf_state=csrf_state).encode("utf-8")
        result_box: dict[str, Any] = {}
        done = threading.Event()

        class _PickerHandler(http.server.BaseHTTPRequestHandler):
            def do_GET(self) -> None:  # noqa: N802
                parsed = urllib.parse.urlparse(self.path)
                if parsed.path != "/picker":
                    self.send_response(404)
                    self.end_headers()
                    return
                qs = urllib.parse.parse_qs(parsed.query)
                supplied_nonce = (qs.get("token") or [""])[0]
                with nonce_lock:
                    valid_nonce = (
                        not nonce_consumed["used"]
                        and bool(supplied_nonce)
                        and hmac.compare_digest(supplied_nonce, picker_nonce)
                    )
                    if valid_nonce:
                        nonce_consumed["used"] = True
                if not valid_nonce:
                    self.send_response(403)
                    self.send_header("Content-Type", "application/json")
                    self.send_header("Cache-Control", "no-store")
                    self.end_headers()
                    self.wfile.write(b'{"error":"invalid_or_replayed_picker_token"}')
                    return
                self.send_response(200)
                self.send_header("Content-Type", "text/html; charset=utf-8")
                self.send_header("Cache-Control", "no-store, no-cache, must-revalidate")
                self.send_header("Pragma", "no-cache")
                self.end_headers()
                self.wfile.write(html_payload)

            def do_POST(self) -> None:  # noqa: N802
                if urllib.parse.urlparse(self.path).path != "/selected":
                    self.send_response(404)
                    self.end_headers()
                    return
                length = int(self.headers.get("Content-Length", "0"))
                if length <= 0 or length > 65536:
                    self.send_response(413)
                    self.end_headers()
                    return
                raw = self.rfile.read(length)
                data = json.loads(raw.decode("utf-8"))
                if not hmac.compare_digest(str(data.get("state", "")), csrf_state):
                    self.send_response(403)
                    self.end_headers()
                    result_box.update({"state": data.get("state"), "error": "csrf_mismatch"})
                    done.set()
                    return
                result_box.update(data)
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Cache-Control", "no-store")
                self.end_headers()
                self.wfile.write(b'{"ok":true}')
                done.set()

            def log_message(self, format: str, *args: object) -> None:
                return

        server = http.server.HTTPServer(("127.0.0.1", 0), _PickerHandler)
        port = server.server_address[1]
        picker_url = f"http://127.0.0.1:{port}/picker?token={urllib.parse.quote(picker_nonce)}"
        srv_thread = threading.Thread(target=server.serve_forever, daemon=True)
        srv_thread.start()
        try:
            if on_ready is not None:
                on_ready(picker_url)
            if open_browser:
                open_url_in_system_browser(picker_url)
            if not done.wait(timeout_seconds):
                raise RuntimeError("Timed out waiting for Google Picker folder selection.")
        finally:
            server.shutdown()
            server.server_close()

        if result_box.get("state") != csrf_state:
            raise DriveAccessDeniedError("Google Picker callback CSRF state mismatch.")
        if result_box.get("cancelled"):
            raise DriveAccessDeniedError("Google Picker folder selection was cancelled by the builder.")
        folder_id = str(result_box.get("folder_id", ""))
        validate_folder_id(folder_id)
        return {
            "folder_id": folder_id,
            "folder_name": str(result_box.get("name", "Cuprum")),
            "folder_url": f"https://drive.google.com/drive/folders/{folder_id}",
        }


@dataclass
class _MockFolderNode:
    folder_id: str
    name: str
    parent_id: str | None
    capabilities: FolderCapabilities
    accessible: bool = True
    trashed: bool = False
    owner_email: str | None = None
    mime_type: str = DRIVE_FOLDER_MIME
    anyone_with_link_editor: bool = False


class StatefulMockDriveBackend:
    """In-memory Drive API v3 simulator enforcing folder-scoped queries, stable file IDs, and ACLs."""

    def __init__(self, page_size: int = 2, default_user_email: str = "builder@example.com") -> None:
        self.folders: dict[str, _MockFolderNode] = {}
        self.files_by_id: dict[str, RemoteDriveFile] = {}
        self.probes_created: list[str] = []
        self.probes_deleted: list[str] = []
        self.page_size = page_size
        self.default_user_email = default_user_email
        self.global_list_called = False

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
        trashed: bool = False,
        owner_email: str | None = None,
        anyone_with_link_editor: bool = False,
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
            trashed=trashed,
            owner_email=owner_email,
            anyone_with_link_editor=anyone_with_link_editor,
        )

    def _require_valid_token(self, token: OAuthTokenBundle) -> None:
        if not token.access_token or token.is_expired():
            raise TokenExpiredError("OAuth2 access token is expired or invalid.")

    def _check_owner(self, token: OAuthTokenBundle, node: _MockFolderNode) -> None:
        if node.owner_email and token.account_email and node.owner_email.lower() != token.account_email.lower():
            raise DriveAccessDeniedError(
                f"Cross-account access denied on folder `{node.folder_id}`."
            )

    def get_authenticated_user(self, token: OAuthTokenBundle) -> dict[str, Any]:
        self._require_valid_token(token)
        email = token.account_email or self.default_user_email
        return {
            "email_address": email,
            "display_name": token.display_name or email.split("@", 1)[0],
            "permission_id": f"perm_{hashlib.sha256(email.encode()).hexdigest()[:10]}",
        }

    def get_folder_metadata(self, token: OAuthTokenBundle, folder_id: str) -> RemoteFolderMetadata:
        self._require_valid_token(token)
        validate_folder_id(folder_id)
        node = self.folders.get(folder_id)
        if node is None or not node.accessible:
            raise DriveAccessDeniedError(f"Drive folder `{folder_id}` does not exist or is inaccessible (403/404).")
        self._check_owner(token, node)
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
            trashed=node.trashed,
            anyone_with_link_editor=node.anyone_with_link_editor,
            public_link_role="writer" if node.anyone_with_link_editor else None,
        )

    def list_folder_children(self, token: OAuthTokenBundle, folder_id: str) -> list[dict[str, Any]]:
        self._require_valid_token(token)
        validate_folder_id(folder_id)
        node = self.folders.get(folder_id)
        if node is None or not node.accessible or not node.capabilities.can_read:
            raise DriveAccessDeniedError(f"Cannot list children of folder `{folder_id}`.")
        self._check_owner(token, node)
        items: list[dict[str, Any]] = []
        for f in self.folders.values():
            if f.parent_id == folder_id and not f.trashed:
                items.append({"id": f.folder_id, "name": f.name, "mimeType": DRIVE_FOLDER_MIME})
        for rf in self.files_by_id.values():
            if rf.parent_id == folder_id:
                items.append({"id": rf.file_id, "name": rf.name, "mimeType": rf.mime_type})
        return items

    def ensure_subfolder(
        self,
        token: OAuthTokenBundle,
        parent_id: str,
        name: str,
        *,
        case_insensitive: bool = False,
    ) -> str:
        self._require_valid_token(token)
        parent = self.folders.get(parent_id)
        if parent is None or not parent.accessible:
            raise DriveAccessDeniedError(f"Parent folder `{parent_id}` is inaccessible.")
        self._check_owner(token, parent)
        existing = sorted(
            [
                f
                for f in self.folders.values()
                if f.parent_id == parent_id
                and not f.trashed
                and (f.name.lower() == name.lower() if case_insensitive else f.name == name)
            ],
            key=lambda f: f.folder_id,
        )
        if existing:
            return existing[0].folder_id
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
            owner_email=parent.owner_email,
        )
        return new_id

    def ensure_root_cuprum_folder(self, token: OAuthTokenBundle, *, name: str = "CUPRUM") -> str:
        self._require_valid_token(token)
        clean_name = name.strip() or "CUPRUM"
        owner = token.account_email or self.default_user_email
        existing = sorted(
            [
                f
                for f in self.folders.values()
                if f.parent_id is None
                and not f.trashed
                and f.accessible
                and f.name.lower() == clean_name.lower()
                and (not f.owner_email or f.owner_email.lower() == owner.lower())
            ],
            key=lambda f: (0 if f.name == clean_name else 1, f.folder_id),
        )
        if existing:
            return existing[0].folder_id
        new_id = f"fld_{uuid.uuid4().hex[:12]}"
        self.add_folder(
            new_id,
            clean_name,
            parent_id=None,
            can_read=True,
            can_create=True,
            can_update=True,
            can_delete=True,
            owner_email=owner,
        )
        return new_id

    def create_or_update_probe(self, token: OAuthTokenBundle, parent_id: str, name: str, content: bytes) -> str:
        self._require_valid_token(token)
        parent = self.folders.get(parent_id)
        if parent is None or not parent.capabilities.can_create or not parent.capabilities.can_update:
            raise DriveInsufficientPermissionsError(f"Folder `{parent_id}` lacks create/update permissions.")
        self._check_owner(token, parent)
        fid = f"probe_{uuid.uuid4().hex[:10]}"
        self.probes_created.append(fid)
        return fid

    def delete_probe_file(self, token: OAuthTokenBundle, file_id: str) -> None:
        self._require_valid_token(token)
        self.probes_deleted.append(file_id)

    def list_files_in_folder(self, token: OAuthTokenBundle, folder_id: str) -> list[RemoteDriveFile]:
        self._require_valid_token(token)
        validate_folder_id(folder_id)
        node = self.folders.get(folder_id)
        if node is None or not node.accessible:
            raise DriveFolderNotFoundError(f"Folder `{folder_id}` does not exist or is inaccessible.")
        self._check_owner(token, node)
        if not node.capabilities.can_read:
            raise DriveAccessDeniedError(f"Read permission denied on folder `{folder_id}`.")
        return [rf for rf in self.files_by_id.values() if rf.parent_id == folder_id]

    def list_files(self, token: OAuthTokenBundle, folder_id: str | None = None) -> list[RemoteDriveFile]:
        if folder_id is None:
            self.global_list_called = True
            raise DriveFolderNotFoundError("Global Drive listing is disallowed; pass folder_id.")
        return self.list_files_in_folder(token, folder_id)

    def upsert_file_in_folder(
        self,
        token: OAuthTokenBundle,
        name: str,
        content: bytes,
        sha256: str,
        version: str,
        *,
        folder_id: str,
        existing_file_id: str | None = None,
    ) -> RemoteDriveFile:
        self._require_valid_token(token)
        validate_folder_id(folder_id)
        parent = self.folders.get(folder_id)
        if parent is None or not parent.accessible:
            raise DriveAccessDeniedError(f"Target folder `{folder_id}` inaccessible.")
        self._check_owner(token, parent)

        now = datetime.now(timezone.utc).isoformat()
        target_id = existing_file_id
        if target_id is None:
            matches = sorted(
                [
                    rf
                    for rf in self.files_by_id.values()
                    if rf.parent_id == folder_id and rf.name == name and rf.cuprum_managed
                ],
                key=lambda r: r.file_id,
            )
            if matches:
                target_id = matches[0].file_id

        if target_id is not None and target_id in self.files_by_id:
            if not parent.capabilities.can_update:
                raise DriveInsufficientPermissionsError(f"Folder `{folder_id}` lacks update permission.")
            existing = self.files_by_id[target_id]
            updated = RemoteDriveFile(
                file_id=existing.file_id,
                name=name,
                sha256=sha256,
                version=version,
                content=content,
                parent_id=existing.parent_id,
                modified_time=now,
                cuprum_managed=True,
            )
            self.files_by_id[existing.file_id] = updated
            return updated

        if not parent.capabilities.can_create:
            raise DriveInsufficientPermissionsError(f"Folder `{folder_id}` lacks create permission.")
        new_id = f"gdrive_{uuid.uuid4().hex[:12]}"
        created = RemoteDriveFile(
            file_id=new_id,
            name=name,
            sha256=sha256,
            version=version,
            content=content,
            parent_id=folder_id,
            modified_time=now,
            cuprum_managed=True,
        )
        self.files_by_id[new_id] = created
        return created

    def download_file(self, token: OAuthTokenBundle, file_id: str) -> RemoteDriveFile:
        self._require_valid_token(token)
        if file_id in self.files_by_id:
            return self.files_by_id[file_id]
        raise FileNotFoundError(file_id)
