"""Tests for Google Drive upload/download synchronization, retries, conflicts, and policy."""

from __future__ import annotations

import hashlib
from pathlib import Path

import pytest

from cuprum_api import (
    DriveAdapter,
    DrivePolicyError,
    DriveSyncConflictError,
    FileCredentialStore,
    OAuthTokenBundle,
    RemoteDriveFile,
    TransientDriveError,
    compare_versions,
)


class MockDriveBackend:
    def __init__(self, fail_once_on_upload: bool = False) -> None:
        self.files: dict[str, RemoteDriveFile] = {}
        self.fail_once_on_upload = fail_once_on_upload
        self._upload_attempts = 0

    def list_files(self, token: OAuthTokenBundle) -> list[RemoteDriveFile]:
        assert token.access_token
        return list(self.files.values())

    def upload_file(
        self,
        token: OAuthTokenBundle,
        name: str,
        content: bytes,
        sha256: str,
        version: str,
    ) -> RemoteDriveFile:
        self._upload_attempts += 1
        if self.fail_once_on_upload and self._upload_attempts == 1:
            raise TransientDriveError("429 rate limited")
        rf = RemoteDriveFile(
            file_id=f"id-{name}",
            name=name,
            sha256=sha256,
            version=version,
            content=content,
        )
        self.files[name] = rf
        return rf

    def download_file(self, token: OAuthTokenBundle, file_id: str) -> RemoteDriveFile:
        for rf in self.files.values():
            if rf.file_id == file_id:
                return rf
        raise FileNotFoundError(file_id)


def _setup_store(tmp_path: Path) -> FileCredentialStore:
    store = FileCredentialStore(tmp_path / "creds")
    store.save_token("default", OAuthTokenBundle(access_token="mock-access", refresh_token="mock-refresh"))
    return store


def test_drive_upload_download_round_trip_with_retry(tmp_path: Path) -> None:
    store = _setup_store(tmp_path)
    backend = MockDriveBackend(fail_once_on_upload=True)
    drive = DriveAdapter(
        backend=backend,
        credential_store=store,
        state_path=tmp_path / "sync_state.json",
        backoff_base_seconds=0.001,
    )

    manifest = tmp_path / "electronics-tools.json"
    manifest.write_text('{"registry_version":"1.0.0"}\n', encoding="utf-8")

    uploaded = drive.upload_registry(manifest, version="1.0.0", explicit_permission=True)
    assert uploaded["name"] == "electronics-tools.json"
    assert backend._upload_attempts == 2

    dl_dir = tmp_path / "downloaded"
    downloaded = drive.download_registry(dl_dir, explicit_permission=True)
    assert len(downloaded) == 1
    assert (dl_dir / "electronics-tools.json").read_text(encoding="utf-8") == manifest.read_text(encoding="utf-8")


def test_drive_conflict_detection_and_permission_gate(tmp_path: Path) -> None:
    store = _setup_store(tmp_path)
    backend = MockDriveBackend()
    drive = DriveAdapter(
        backend=backend,
        credential_store=store,
        state_path=tmp_path / "sync_state.json",
    )

    manifest = tmp_path / "electronics-tools.json"
    manifest.write_text('{"v":1}\n', encoding="utf-8")
    drive.upload_registry(manifest, version="1.0.0", explicit_permission=True)

    # Simulate remote concurrent edit
    remote_bytes = b'{"v":99}\n'
    remote_sha = hashlib.sha256(remote_bytes).hexdigest()
    backend.files["electronics-tools.json"] = RemoteDriveFile(
        file_id="id-electronics-tools.json",
        name="electronics-tools.json",
        sha256=remote_sha,
        version="1.1.0",
        content=remote_bytes,
    )

    # Local edit diverges from remote
    manifest.write_text('{"v":2}\n', encoding="utf-8")
    with pytest.raises(DriveSyncConflictError):
        drive.upload_registry(manifest, version="1.0.1", explicit_permission=True)

    with pytest.raises(PermissionError):
        drive.upload_registry(manifest, explicit_permission=False)


def test_drive_rejects_binaries_and_containers(tmp_path: Path) -> None:
    store = _setup_store(tmp_path)
    drive = DriveAdapter(backend=MockDriveBackend(), credential_store=store)

    bad_deb = tmp_path / "ngspice.deb"
    bad_deb.write_bytes(b"binary")
    with pytest.raises(DrivePolicyError):
        drive.upload_registry(bad_deb, artifact_kind="project_backup")

    bad_tar = tmp_path / "cuprum-tcad.tar.gz"
    bad_tar.write_bytes(b"container")
    with pytest.raises(DrivePolicyError):
        drive.upload_registry(bad_tar, artifact_kind="project_backup")


def test_version_comparison() -> None:
    assert compare_versions("1.0.0", "1.0.1") == -1
    assert compare_versions("1.2.0", "1.2.0") == 0
    assert compare_versions("2.0.0", "1.9.9") == 1
