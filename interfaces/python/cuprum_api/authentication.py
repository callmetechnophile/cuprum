"""OAuth2 credential management, least-privilege Drive scopes, and log redaction."""

from __future__ import annotations

import json
import os
import re
import time
from dataclasses import dataclass
from pathlib import Path
from typing import Protocol

DRIVE_FILE_SCOPE = "https://www.googleapis.com/auth/drive.file"
DRIVE_READONLY_SCOPE = "https://www.googleapis.com/auth/drive.readonly"
DRIVE_FULL_SCOPE = "https://www.googleapis.com/auth/drive"

BROAD_DRIVE_SCOPES = {
    DRIVE_FULL_SCOPE,
    DRIVE_READONLY_SCOPE,
    "https://www.googleapis.com/auth/drive.metadata",
}


class AuthenticationError(RuntimeError):
    """Raised when OAuth credentials are missing, invalid, or expired."""


class TokenExpiredError(AuthenticationError):
    """Raised when the OAuth2 access token has expired and needs refresh/re-auth."""


class ScopeAuthorizationError(AuthenticationError):
    """Raised when a broader Drive scope is requested without explicit user consent."""


_SECRET_PATTERNS = [
    re.compile(r"(Bearer\s+)[A-Za-z0-9\-._~+/]+=*", re.IGNORECASE),
    re.compile(r'("(?:access_token|refresh_token|client_secret|oauth_token)"\s*:\s*")[^"]*(")', re.IGNORECASE),
    re.compile(r"((?:access_token|refresh_token|client_secret|oauth_token)\s*=\s*)[^\s,;]+", re.IGNORECASE),
]


def redact_sensitive_text(text: str) -> str:
    """Strips OAuth bearer tokens, refresh tokens, and client secrets from log text."""
    cleaned = text
    for pattern in _SECRET_PATTERNS:
        if pattern.groups == 2:
            cleaned = pattern.sub(r"\1[REDACTED]\2", cleaned)
        else:
            cleaned = pattern.sub(r"\1[REDACTED]", cleaned)
    return cleaned


def validate_requested_scopes(
    requested_scopes: tuple[str, ...] | None = None,
    *,
    explicit_broad_scope_authorized: bool = False,
) -> tuple[str, ...]:
    """Enforces `drive.file` as default and blocks broader scopes unless explicitly authorized."""
    scopes = requested_scopes or (DRIVE_FILE_SCOPE,)
    for scope in scopes:
        if scope in BROAD_DRIVE_SCOPES and not explicit_broad_scope_authorized:
            raise ScopeAuthorizationError(
                f"Broad Google Drive scope `{scope}` requires explicit user authorization; "
                f"prefer `{DRIVE_FILE_SCOPE}` with Google Picker."
            )
    return scopes


@dataclass(slots=True)
class PickerSelectionGrant:
    """Represents an explicit user folder/file selection via Google Picker."""

    folder_id: str
    granted_by_picker: bool
    picker_session_id: str | None = None


@dataclass(slots=True)
class OAuthTokenBundle:
    access_token: str
    refresh_token: str | None = None
    token_uri: str = "https://oauth2.googleapis.com/token"
    scopes: tuple[str, ...] = (DRIVE_FILE_SCOPE,)
    expires_at_epoch: float | None = None
    picker_granted_folder_ids: tuple[str, ...] = ()

    def is_expired(self, now_epoch: float | None = None) -> bool:
        if self.expires_at_epoch is None:
            return False
        now = time.time() if now_epoch is None else now_epoch
        return now >= self.expires_at_epoch

    def has_scope(self, scope: str) -> bool:
        return scope in self.scopes

    def grants_folder_via_picker(self, folder_id: str) -> bool:
        if DRIVE_FULL_SCOPE in self.scopes:
            return True
        return folder_id in self.picker_granted_folder_ids

    def to_safe_summary(self) -> dict[str, object]:
        return {
            "authenticated": bool(self.access_token),
            "expired": self.is_expired(),
            "has_refresh_token": bool(self.refresh_token),
            "scopes": list(self.scopes),
            "expires_at_epoch": self.expires_at_epoch,
            "picker_granted_folder_count": len(self.picker_granted_folder_ids),
        }


def authorize_folder_via_picker(
    bundle: OAuthTokenBundle,
    grant: PickerSelectionGrant,
) -> OAuthTokenBundle:
    """Records an explicit Google Picker folder selection on the active token bundle."""
    if not grant.granted_by_picker or not grant.folder_id:
        raise AuthenticationError("Google Picker folder selection was cancelled or incomplete.")
    if grant.folder_id in bundle.picker_granted_folder_ids:
        return bundle
    return OAuthTokenBundle(
        access_token=bundle.access_token,
        refresh_token=bundle.refresh_token,
        token_uri=bundle.token_uri,
        scopes=bundle.scopes,
        expires_at_epoch=bundle.expires_at_epoch,
        picker_granted_folder_ids=(*bundle.picker_granted_folder_ids, grant.folder_id),
    )


class CredentialStore(Protocol):
    def save_token(self, profile: str, bundle: OAuthTokenBundle) -> None: ...
    def load_token(self, profile: str) -> OAuthTokenBundle | None: ...
    def delete_token(self, profile: str) -> None: ...


class FileCredentialStore:
    """Stores OAuth tokens in an owner-restricted JSON store outside repo/manifests."""

    def __init__(self, store_dir: Path) -> None:
        self.store_dir = store_dir

    def _token_path(self, profile: str) -> Path:
        safe = re.sub(r"[^a-zA-Z0-9_-]", "_", profile)
        return self.store_dir / f"{safe}.token.json"

    def save_token(self, profile: str, bundle: OAuthTokenBundle) -> None:
        self.store_dir.mkdir(parents=True, exist_ok=True)
        path = self._token_path(profile)
        payload = {
            "access_token": bundle.access_token,
            "refresh_token": bundle.refresh_token,
            "token_uri": bundle.token_uri,
            "scopes": list(bundle.scopes),
            "expires_at_epoch": bundle.expires_at_epoch,
            "picker_granted_folder_ids": list(bundle.picker_granted_folder_ids),
        }
        path.write_text(json.dumps(payload, indent=2) + "\n", encoding="utf-8")
        try:
            os.chmod(path, 0o600)
        except OSError:
            pass

    def load_token(self, profile: str) -> OAuthTokenBundle | None:
        path = self._token_path(profile)
        if not path.exists():
            return None
        raw = json.loads(path.read_text(encoding="utf-8"))
        return OAuthTokenBundle(
            access_token=raw["access_token"],
            refresh_token=raw.get("refresh_token"),
            token_uri=raw.get("token_uri", "https://oauth2.googleapis.com/token"),
            scopes=tuple(raw.get("scopes", (DRIVE_FILE_SCOPE,))),
            expires_at_epoch=raw.get("expires_at_epoch"),
            picker_granted_folder_ids=tuple(raw.get("picker_granted_folder_ids", ())),
        )

    def delete_token(self, profile: str) -> None:
        path = self._token_path(profile)
        if path.exists():
            path.unlink()
