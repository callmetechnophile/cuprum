"""Security tests verifying OAuth credential isolation and log redaction."""

from __future__ import annotations

from pathlib import Path

from cuprum_api import (
    DriveAdapter,
    FileCredentialStore,
    OAuthTokenBundle,
    TransientDriveError,
    redact_sensitive_text,
)


class LeakyDriveBackend:
    def list_files(self, token: OAuthTokenBundle):
        raise RuntimeError(f"HTTP 401 Authorization: Bearer {token.access_token} client_secret=xyz123")

    def upload_file(self, token, name, content, sha256, version):
        raise TransientDriveError("transient")

    def download_file(self, token, file_id):
        raise TransientDriveError("transient")


def test_oauth_token_store_and_safe_summary(tmp_path: Path) -> None:
    store = FileCredentialStore(tmp_path / "creds")
    bundle = OAuthTokenBundle(access_token="secret-tok-123", refresh_token="secret-ref-456")
    store.save_token("work", bundle)

    loaded = store.load_token("work")
    assert loaded is not None
    assert loaded.access_token == "secret-tok-123"
    summary = str(loaded.to_safe_summary())
    assert "secret-tok-123" not in summary
    assert "secret-ref-456" not in summary

    store.delete_token("work")
    assert store.load_token("work") is None


def test_redacts_tokens_in_logs_and_drive_errors(tmp_path: Path) -> None:
    raw = 'Authorization: Bearer ya29.abc123 {"refresh_token": "1//xyz"} client_secret=mysec'
    cleaned = redact_sensitive_text(raw)
    assert "ya29.abc123" not in cleaned
    assert "1//xyz" not in cleaned
    assert "mysec" not in cleaned

    store = FileCredentialStore(tmp_path / "creds")
    store.save_token("default", OAuthTokenBundle(access_token="tok-never-leak"))
    drive = DriveAdapter(backend=LeakyDriveBackend(), credential_store=store)
    manifest = tmp_path / "categories.json"
    manifest.write_text("{}\n", encoding="utf-8")

    try:
        drive.upload_registry(manifest)
    except RuntimeError as exc:
        assert "tok-never-leak" not in str(exc)
        assert "xyz123" not in str(exc)
        assert "[REDACTED]" in str(exc)
    else:
        raise AssertionError("Expected RuntimeError from LeakyDriveBackend")


def test_redacts_single_quoted_dicts_and_raw_google_prefixes() -> None:
    raw = "{'access_token': 'ya29.rawtok123', 'code_verifier': 'ver123'} GOCSPX-secret AIzaSyFakeKeyValue123456 1//refreshtok"
    cleaned = redact_sensitive_text(raw)
    for leaked in ("ya29.rawtok123", "ver123", "GOCSPX-secret", "AIzaSyFakeKeyValue123456", "1//refreshtok"):
        assert leaked not in cleaned
