"""Loopback HTTPServer integration tests for GoogleDriveV3Backend and LocalGooglePickerFlow."""

from __future__ import annotations

import hashlib
import http.server
import json
import sys
import threading
import time
import urllib.parse
import urllib.request
from pathlib import Path

import pytest

ROOT_DIR = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT_DIR / "interfaces" / "python"))
sys.path.insert(0, str(ROOT_DIR / "adapters" / "google-drive"))

import google_drive_v3  # noqa: E402
from cuprum_api.authentication import OAuthTokenBundle, TokenExpiredError  # noqa: E402
from cuprum_api.drive_adapter import (  # noqa: E402
    DriveAccessDeniedError,
    DriveFolderNotFoundError,
    TransientDriveError,
)
from google_drive_v3 import GoogleDriveV3Backend, LocalGooglePickerFlow  # noqa: E402


class _FakeDriveApiState:
    def __init__(self) -> None:
        self.folder_id = "1CuprumFolderABC123"
        self.requests: list[tuple[str, str, bytes]] = []
        self.files: dict[str, dict[str, object]] = {
            "file_old_001": {
                "id": "file_old_001",
                "name": "electronics-tools.json",
                "parents": [self.folder_id],
                "modifiedTime": "2026-12-01T00:00:00Z",
                "sha256Checksum": hashlib.sha256(b"v1").hexdigest(),
                "appProperties": {"cuprum_managed": "true", "version": "1.0.0"},
                "content": b"v1",
            },
            "file_page2_002": {
                "id": "file_page2_002",
                "name": "cuprum-config.yaml",
                "parents": [self.folder_id],
                "modifiedTime": "2026-12-02T00:00:00Z",
                "sha256Checksum": hashlib.sha256(b"cfg").hexdigest(),
                "appProperties": {"cuprum_managed": "true", "version": "1.0.0"},
                "content": b"cfg",
            },
        }
        self.forced_status: int | None = None
        self.created_count = 0


def _start_fake_drive_server(state: _FakeDriveApiState):
    class Handler(http.server.BaseHTTPRequestHandler):
        def _send_json(self, status: int, obj: object) -> None:
            raw = json.dumps(obj).encode("utf-8")
            self.send_response(status)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(raw)))
            self.end_headers()
            self.wfile.write(raw)

        def do_GET(self) -> None:  # noqa: N802
            parsed = urllib.parse.urlparse(self.path)
            state.requests.append(("GET", self.path, b""))
            if state.forced_status is not None:
                self.send_response(state.forced_status)
                self.end_headers()
                return
            qs = urllib.parse.parse_qs(parsed.query)
            if parsed.path == "/drive/v3/files":
                token = (qs.get("pageToken") or [None])[0]
                meta1 = {k: v for k, v in state.files["file_old_001"].items() if k != "content"}
                meta2 = {k: v for k, v in state.files["file_page2_002"].items() if k != "content"}
                if token is None:
                    self._send_json(
                        200,
                        {
                            "files": [meta1],
                            "nextPageToken": "page2",
                        },
                    )
                else:
                    rest = [
                        {k: v for k, v in fobj.items() if k != "content"}
                        for fid, fobj in state.files.items()
                        if fid != "file_old_001"
                    ]
                    self._send_json(200, {"files": rest})
                return
            if parsed.path.startswith("/drive/v3/files/"):
                fid = urllib.parse.unquote(parsed.path.rsplit("/", 1)[-1])
                if fid == state.folder_id:
                    self._send_json(
                        200,
                        {
                            "id": state.folder_id,
                            "name": "CuprumRoot",
                            "mimeType": "application/vnd.google-apps.folder",
                            "trashed": False,
                            "permissions": [],
                            "capabilities": {
                                "canListChildren": True,
                                "canAddChildren": True,
                                "canEdit": True,
                                "canDelete": False,
                            },
                        },
                    )
                    return
                if fid in state.files:
                    if qs.get("alt") == ["media"]:
                        raw = state.files[fid]["content"]
                        assert isinstance(raw, bytes)
                        self.send_response(200)
                        self.send_header("Content-Length", str(len(raw)))
                        self.end_headers()
                        self.wfile.write(raw)
                    else:
                        fobj = dict(state.files[fid])
                        fobj.pop("content", None)
                        self._send_json(200, fobj)
                    return
                self._send_json(404, {"error": "not found"})
                return
            self._send_json(404, {"error": "unknown route"})

        def do_PATCH(self) -> None:  # noqa: N802
            parsed = urllib.parse.urlparse(self.path)
            length = int(self.headers.get("Content-Length", "0"))
            body = self.rfile.read(length)
            state.requests.append(("PATCH", self.path, body))
            if state.forced_status is not None:
                self.send_response(state.forced_status)
                self.end_headers()
                return
            fid = urllib.parse.unquote(parsed.path.rsplit("/", 1)[-1])
            if fid not in state.files:
                self._send_json(404, {"error": "not found"})
                return
            # Extract multipart JSON + octet-stream sections
            ctype = self.headers.get("Content-Type", "")
            boundary = ctype.split("boundary=")[-1].encode("utf-8")
            parts = body.split(b"--" + boundary)
            meta_json = json.loads(parts[1].split(b"\r\n\r\n", 1)[1].strip())
            payload = parts[2].split(b"\r\n\r\n", 1)[1].removesuffix(b"\r\n")
            sha = hashlib.sha256(payload).hexdigest()
            state.files[fid]["content"] = payload
            state.files[fid]["sha256Checksum"] = sha
            state.files[fid]["appProperties"] = meta_json.get("appProperties", {})
            resp = dict(state.files[fid])
            resp.pop("content", None)
            self._send_json(200, resp)

        def do_POST(self) -> None:  # noqa: N802
            length = int(self.headers.get("Content-Length", "0"))
            body = self.rfile.read(length)
            state.requests.append(("POST", self.path, body))
            state.created_count += 1
            ctype = self.headers.get("Content-Type", "")
            boundary = ctype.split("boundary=")[-1].encode("utf-8")
            parts = body.split(b"--" + boundary)
            meta_json = json.loads(parts[1].split(b"\r\n\r\n", 1)[1].strip())
            payload = parts[2].split(b"\r\n\r\n", 1)[1].removesuffix(b"\r\n")
            fid = f"created_{state.created_count}"
            sha = hashlib.sha256(payload).hexdigest()
            rec = {
                "id": fid,
                "name": meta_json["name"],
                "parents": meta_json["parents"],
                "modifiedTime": "2026-12-03T00:00:00Z",
                "sha256Checksum": sha,
                "appProperties": meta_json.get("appProperties", {}),
                "content": payload,
            }
            state.files[fid] = rec
            resp = dict(rec)
            resp.pop("content", None)
            self._send_json(200, resp)

        def log_message(self, format: str, *args: object) -> None:
            return

    server = http.server.HTTPServer(("127.0.0.1", 0), Handler)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    return server


def test_google_drive_v3_http_pagination_upsert_and_error_mapping(monkeypatch: pytest.MonkeyPatch) -> None:
    state = _FakeDriveApiState()
    srv = _start_fake_drive_server(state)
    base = f"http://127.0.0.1:{srv.server_port}"
    monkeypatch.setattr(google_drive_v3, "DRIVE_API_V3", f"{base}/drive/v3")
    monkeypatch.setattr(google_drive_v3, "DRIVE_UPLOAD_V3", f"{base}/upload/drive/v3")
    try:
        token = OAuthTokenBundle(
            access_token="ya29.loopback-test-token",
            refresh_token="1//loopback-refresh",
            expires_at_epoch=time.time() + 3600,
            account_email="builder@example.com",
            provider_sub="sub-123",
        )
        backend = GoogleDriveV3Backend()

        # 1. Multi-page pagination scoped to parent folder
        files = backend.list_files_in_folder(token, state.folder_id)
        assert [f.file_id for f in files] == ["file_old_001", "file_page2_002"]
        get_reqs = [p for m, p, _ in state.requests if m == "GET" and p.startswith("/drive/v3/files?")]
        assert len(get_reqs) == 2
        assert state.folder_id in urllib.parse.unquote(get_reqs[0])
        assert "pageToken=page2" in get_reqs[1]

        # 2. Upsert with existing file ID uses PATCH and preserves file_id without POST
        new_bytes = b'{"tools":["yosys"]}'
        new_sha = hashlib.sha256(new_bytes).hexdigest()
        updated = backend.upsert_file_in_folder(
            token,
            "electronics-tools.json",
            new_bytes,
            new_sha,
            "1.0.1",
            folder_id=state.folder_id,
            existing_file_id="file_old_001",
        )
        assert updated.file_id == "file_old_001"
        assert updated.sha256 == new_sha
        assert state.created_count == 0
        assert any(m == "PATCH" and "file_old_001" in p for m, p, _ in state.requests)

        # 3. Upsert without explicit file ID reuses managed file in folder via deterministic lookup
        v3_bytes = b'{"tools":["yosys","verilator"]}'
        v3_sha = hashlib.sha256(v3_bytes).hexdigest()
        reused = backend.upsert_file_in_folder(
            token,
            "electronics-tools.json",
            v3_bytes,
            v3_sha,
            "1.0.2",
            folder_id=state.folder_id,
        )
        assert reused.file_id == "file_old_001"
        assert state.created_count == 0

        # 4. Creating brand new file uses POST multipart once, subsequent upsert updates same ID
        created = backend.upsert_file_in_folder(
            token,
            "new-manifest.json",
            b"{}",
            hashlib.sha256(b"{}").hexdigest(),
            "1.0.0",
            folder_id=state.folder_id,
        )
        assert created.file_id == "created_1"
        assert state.created_count == 1

        # 5. HTTP 401/403/404/429 error mapping
        state.forced_status = 401
        with pytest.raises(TokenExpiredError):
            backend.get_folder_metadata(token, state.folder_id)

        state.forced_status = 403
        with pytest.raises(DriveAccessDeniedError):
            backend.get_folder_metadata(token, state.folder_id)

        state.forced_status = 404
        with pytest.raises(DriveFolderNotFoundError):
            backend.get_folder_metadata(token, state.folder_id)

        state.forced_status = 429
        with pytest.raises(TransientDriveError):
            backend.get_folder_metadata(token, state.folder_id)
    finally:
        srv.shutdown()
        srv.server_close()


def test_picker_single_use_nonce_blocks_replay_and_missing_token() -> None:
    picker = LocalGooglePickerFlow(app_id="783686068776", developer_key="AIzaSyDummyKey")
    tok = OAuthTokenBundle(access_token="ya29.picker-access-token", expires_at_epoch=time.time() + 3600)
    seen_urls: list[str] = []

    def fake_browser_bad_csrf(url: str) -> None:
        seen_urls.append(url)
        parsed = urllib.parse.urlparse(url)
        port = parsed.port
        with pytest.raises(urllib.error.HTTPError) as no_tok:
            urllib.request.urlopen(f"http://127.0.0.1:{port}/picker", timeout=5)
        assert no_tok.value.code == 403

        with urllib.request.urlopen(url, timeout=5) as ok_resp:
            assert ok_resp.status == 200
            html = ok_resp.read().decode("utf-8")
            assert "google.picker.PickerBuilder" in html

        with pytest.raises(urllib.error.HTTPError) as replay_err:
            urllib.request.urlopen(url, timeout=5)
        assert replay_err.value.code == 403

        bad_req = urllib.request.Request(
            f"http://127.0.0.1:{port}/selected",
            data=json.dumps({"folder_id": "1FolderValid12", "state": "wrong-state"}).encode("utf-8"),
            headers={"Content-Type": "application/json"},
            method="POST",
        )
        with pytest.raises(urllib.error.HTTPError) as bad_csrf:
            urllib.request.urlopen(bad_req, timeout=5)
        assert bad_csrf.value.code == 403

    with pytest.raises(DriveAccessDeniedError, match="CSRF"):
        picker.run_picker(tok, open_browser=False, on_ready=fake_browser_bad_csrf, timeout_seconds=10.0)

    def fake_browser_ok(url: str) -> None:
        parsed = urllib.parse.urlparse(url)
        port = parsed.port
        with urllib.request.urlopen(url, timeout=5) as ok_resp:
            html = ok_resp.read().decode("utf-8")
        marker = 'const CSRF_STATE = "'
        idx = html.index(marker) + len(marker)
        csrf = html[idx : html.index('"', idx)]
        ok_req = urllib.request.Request(
            f"http://127.0.0.1:{port}/selected",
            data=json.dumps({"folder_id": "1FolderValid12", "name": "Cuprum", "state": csrf}).encode("utf-8"),
            headers={"Content-Type": "application/json"},
            method="POST",
        )
        with urllib.request.urlopen(ok_req, timeout=5) as cb_resp:
            assert cb_resp.status == 200

    selected = picker.run_picker(tok, open_browser=False, on_ready=fake_browser_ok, timeout_seconds=10.0)
    assert selected["folder_id"] == "1FolderValid12"
    assert len(seen_urls) == 1


def test_upload_and_download_admin_config_root_folder_preserves_id_and_blocks_secrets(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    if str(ROOT_DIR / "adapters") not in sys.path:
        sys.path.insert(0, str(ROOT_DIR / "adapters"))
    import external_adapter  # noqa: E402
    from cuprum_api.authentication import FileCredentialStore  # noqa: E402
    from cuprum_api.drive_adapter import DriveAdapter, DrivePolicyError  # noqa: E402

    state = _FakeDriveApiState()
    srv = _start_fake_drive_server(state)
    base = f"http://127.0.0.1:{srv.server_port}"
    monkeypatch.setattr(google_drive_v3, "DRIVE_API_V3", f"{base}/drive/v3")
    monkeypatch.setattr(google_drive_v3, "DRIVE_UPLOAD_V3", f"{base}/upload/drive/v3")
    try:
        store = FileCredentialStore(tmp_path / "creds")
        token = OAuthTokenBundle(
            access_token="ya29.admin-sync-token",
            refresh_token="1//admin-refresh",
            expires_at_epoch=time.time() + 3600,
            scopes=("https://www.googleapis.com/auth/drive.file",),
            account_email="engineer@example.com",
            provider_sub="sub-admin-001",
        )
        store.save_token("sub-admin-001", token)
        adapter = DriveAdapter(
            backend=GoogleDriveV3Backend(),
            credential_store=store,
            profile="sub-admin-001",
        )

        safe_payload = {
            "schema_version": "1.0.0",
            "account_id": "11111111-2222-4333-8444-555555555555",
            "profile": {
                "full_name": "Ada Lovelace",
                "username": "ada_lovelace",
                "email": "engineer@example.com",
                "date_of_birth": None,
                "profile_logo": None,
            },
            "storage": {
                "sync_personal_details": False,
                "sync_profile_image": False,
            },
            "google": {
                "picker_api_key": {
                    "schema_version": "1.0.0",
                    "algorithm": "AES-256-GCM",
                    "key_reference": "cuprum-mk-v1",
                    "nonce": "AAAAAAAAAAAAAAAA",
                    "ciphertext": "QkJCQkJC",
                    "tag": "Q0NDQ0NDQ0NDQ0NDQ0NDQw==",
                }
            },
        }

        # Forbidden payloads must be rejected BEFORE any upload POST/PATCH is sent
        bad_token_payload = json.loads(json.dumps(safe_payload))
        bad_token_payload["refresh_token"] = "1//secret-refresh"
        before_req_count = len(state.requests)
        with pytest.raises(DrivePolicyError, match="Forbidden key"):
            adapter.upload_admin_config(bad_token_payload, folder_id=state.folder_id)
        assert len(state.requests) == before_req_count

        bad_dob_payload = json.loads(json.dumps(safe_payload))
        bad_dob_payload["profile"]["date_of_birth"] = "1995-04-12"
        with pytest.raises(DrivePolicyError, match="date_of_birth"):
            adapter.upload_admin_config(bad_dob_payload, folder_id=state.folder_id)

        # First upload creates <folder_id>/admin.json
        first = adapter.upload_admin_config(safe_payload, folder_id=state.folder_id)
        assert first["name"] == "admin.json"
        assert first["parent_id"] == state.folder_id
        assert first["preserved_existing_id"] is False
        first_id = first["file_id"]

        # Second upload updates existing file_id in place without duplicates
        v2_payload = json.loads(json.dumps(safe_payload))
        v2_payload["profile"]["full_name"] = "Ada Byron"
        second = adapter.upload_admin_config(v2_payload, folder_id=state.folder_id)
        assert second["file_id"] == first_id
        assert second["preserved_existing_id"] is True
        admin_entries = [f for f in state.files.values() if f["name"] == "admin.json"]
        assert len(admin_entries) == 1

        # Download back and verify parsed content + SHA-256
        dl = adapter.download_admin_config(folder_id=state.folder_id)
        assert dl["found"] is True
        assert dl["file_id"] == first_id
        assert dl["sha256"] == second["sha256"]
        assert dl["admin_config"]["profile"]["full_name"] == "Ada Byron"

        # Exercise external_adapter dispatch
        monkeypatch.setattr(external_adapter, "_default_credential_store", lambda environment="prod": store)
        resp = external_adapter.handle_adapter_request(
            {
                "protocol_version": "1.0",
                "request_id": "req-admin-dl-1",
                "service": "google_drive",
                "operation": "download_admin_config",
                "payload": {
                    "environment": "test",
                    "account_sub": "sub-admin-001",
                    "folder_id": state.folder_id,
                },
            }
        )
        assert resp["status"] == "success"
        assert resp["data"]["found"] is True
        assert resp["data"]["file_id"] == first_id
    finally:
        srv.shutdown()
        srv.server_close()
