"""OAuth2 PKCE + loopback flow, Windows DPAPI credential storage, and log redaction."""

from __future__ import annotations

import base64
import ctypes
import ctypes.wintypes
import hashlib
import http.server
import json
import os
import re
import secrets
import shutil
import subprocess
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
import webbrowser
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Protocol

DRIVE_FILE_SCOPE = "https://www.googleapis.com/auth/drive.file"
DRIVE_READONLY_SCOPE = "https://www.googleapis.com/auth/drive.readonly"
DRIVE_FULL_SCOPE = "https://www.googleapis.com/auth/drive"

GOOGLE_AUTH_URL = "https://accounts.google.com/o/oauth2/v2/auth"
GOOGLE_TOKEN_URL = "https://oauth2.googleapis.com/token"
GOOGLE_REVOKE_URL = "https://oauth2.googleapis.com/revoke"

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


class OAuthStateMismatchError(AuthenticationError):
    """Raised when the OAuth callback `state` fails CSRF verification."""


_SECRET_PATTERNS = [
    re.compile(r"(Bearer\s+)[A-Za-z0-9\-._~+/]+=*", re.IGNORECASE),
    re.compile(
        r'(["\'](?:access_token|refresh_token|id_token|client_secret|oauth_token|code_verifier|authorization_code|picker_api_key|api_key)["\']\s*:\s*["\'])[^"\']*(["\'])',
        re.IGNORECASE,
    ),
    re.compile(
        r"((?:access_token|refresh_token|id_token|client_secret|oauth_token|code_verifier|authorization_code|picker_api_key|api_key|code)\s*=\s*)[^\s,&;\"']+",
        re.IGNORECASE,
    ),
    re.compile(r"\bya29\.[A-Za-z0-9\-._]+"),
    re.compile(r"\b1//[A-Za-z0-9\-._]+"),
    re.compile(r"\bGOCSPX-[A-Za-z0-9\-._]+"),
    re.compile(r"\bAIza[A-Za-z0-9\-._]{20,}"),
]


def redact_sensitive_text(text: str) -> str:
    """Strips OAuth bearer tokens, refresh tokens, API keys, and client secrets from log text."""
    cleaned = text
    for pattern in _SECRET_PATTERNS:
        if pattern.groups == 2:
            cleaned = pattern.sub(r"\1[REDACTED]\2", cleaned)
        elif pattern.groups == 1:
            cleaned = pattern.sub(r"\1[REDACTED]", cleaned)
        else:
            cleaned = pattern.sub("[REDACTED]", cleaned)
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


def sanitize_account_key(profile_or_email: str) -> str:
    return re.sub(r"[^a-zA-Z0-9_.-]", "_", profile_or_email.strip().lower() or "default")


@dataclass(slots=True)
class OAuth2ClientConfig:
    """Google Desktop OAuth2 client configuration loaded from external JSON/env (never hardcoded)."""

    client_id: str
    client_secret: str | None = None
    auth_uri: str = GOOGLE_AUTH_URL
    token_uri: str = GOOGLE_TOKEN_URL
    revoke_uri: str = GOOGLE_REVOKE_URL
    environment: str = "prod"
    picker_api_key: str | None = None

    @property
    def project_number(self) -> str:
        prefix = self.client_id.split("-", 1)[0]
        return prefix if prefix.isdigit() else ""

    @classmethod
    def from_installed_json(
        cls,
        path: Path,
        *,
        environment: str = "prod",
        picker_api_key: str | None = None,
    ) -> OAuth2ClientConfig:
        raw = json.loads(path.read_text(encoding="utf-8"))
        section = raw.get("installed") or raw.get("web") or raw
        client_id = section.get("client_id")
        if not client_id:
            raise AuthenticationError(f"OAuth client JSON `{path}` missing `client_id`.")
        return cls(
            client_id=client_id,
            client_secret=section.get("client_secret"),
            auth_uri=section.get("auth_uri", GOOGLE_AUTH_URL),
            token_uri=section.get("token_uri", GOOGLE_TOKEN_URL),
            environment=environment,
            picker_api_key=picker_api_key or os.environ.get("CUPRUM_GOOGLE_PICKER_API_KEY"),
        )

    @classmethod
    def from_env(
        cls,
        *,
        environment: str | None = None,
        config_path: Path | None = None,
    ) -> OAuth2ClientConfig:
        env_name = (environment or os.environ.get("CUPRUM_ENV") or "prod").strip().lower()
        if env_name not in {"dev", "prod"}:
            raise AuthenticationError(f"Unsupported Cuprum OAuth environment `{env_name}`; expected 'dev' or 'prod'.")
        suffix = f"_{env_name.upper()}"
        explicit_file = config_path or (
            Path(os.environ[f"CUPRUM_GOOGLE_OAUTH_CLIENT{suffix}"])
            if os.environ.get(f"CUPRUM_GOOGLE_OAUTH_CLIENT{suffix}")
            else (
                Path(os.environ["CUPRUM_GOOGLE_OAUTH_CLIENT"])
                if os.environ.get("CUPRUM_GOOGLE_OAUTH_CLIENT")
                else None
            )
        )
        if explicit_file is not None and explicit_file.exists():
            return cls.from_installed_json(explicit_file, environment=env_name)

        client_id = os.environ.get(f"CUPRUM_GOOGLE_CLIENT_ID{suffix}") or os.environ.get("CUPRUM_GOOGLE_CLIENT_ID")
        client_secret = os.environ.get(f"CUPRUM_GOOGLE_CLIENT_SECRET{suffix}") or os.environ.get(
            "CUPRUM_GOOGLE_CLIENT_SECRET"
        )
        picker_key = os.environ.get(f"CUPRUM_GOOGLE_PICKER_API_KEY{suffix}") or os.environ.get(
            "CUPRUM_GOOGLE_PICKER_API_KEY"
        )
        if client_id:
            return cls(
                client_id=client_id,
                client_secret=client_secret,
                environment=env_name,
                picker_api_key=picker_key,
            )

        default_path = Path(
            "/mnt/d/Electronics/secrets/google-oauth-client.json"
            if os.name != "nt"
            else r"D:\Electronics\secrets\google-oauth-client.json"
        )
        if default_path.exists():
            return cls.from_installed_json(default_path, environment=env_name, picker_api_key=picker_key)

        raise AuthenticationError(
            "Google OAuth client is not configured. Set CUPRUM_GOOGLE_CLIENT_ID or CUPRUM_GOOGLE_OAUTH_CLIENT."
        )


@dataclass(slots=True)
class PkceChallenge:
    code_verifier: str
    code_challenge: str
    state: str
    method: str = "S256"


def generate_pkce_challenge() -> PkceChallenge:
    """Generates RFC 7636 PKCE S256 verifier/challenge and cryptographic state."""
    verifier = secrets.token_urlsafe(64)[:96]
    digest = hashlib.sha256(verifier.encode("ascii")).digest()
    challenge = base64.urlsafe_b64encode(digest).decode("ascii").rstrip("=")
    state = secrets.token_urlsafe(32)
    return PkceChallenge(code_verifier=verifier, code_challenge=challenge, state=state)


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
    token_uri: str = GOOGLE_TOKEN_URL
    scopes: tuple[str, ...] = (DRIVE_FILE_SCOPE,)
    expires_at_epoch: float | None = None
    picker_granted_folder_ids: tuple[str, ...] = ()
    account_email: str | None = None
    display_name: str | None = None
    environment: str = "prod"

    def is_expired(self, now_epoch: float | None = None, *, leeway_seconds: float = 60.0) -> bool:
        if self.expires_at_epoch is None:
            return False
        now = time.time() if now_epoch is None else now_epoch
        return (now + max(0.0, leeway_seconds)) >= self.expires_at_epoch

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
            "account_email": self.account_email,
            "display_name": self.display_name,
            "environment": self.environment,
            "scopes": list(self.scopes),
            "expires_at_epoch": self.expires_at_epoch,
            "picker_granted_folder_count": len(self.picker_granted_folder_ids),
        }


def authorize_folder_via_picker(
    bundle: OAuthTokenBundle,
    grant: PickerSelectionGrant,
) -> OAuthTokenBundle:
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
        account_email=bundle.account_email,
        display_name=bundle.display_name,
        environment=bundle.environment,
    )


class OAuthHttpTransport(Protocol):
    def post_form(self, url: str, data: dict[str, str]) -> tuple[int, dict[str, Any]]: ...


class UrllibOAuthTransport:
    def post_form(self, url: str, data: dict[str, str]) -> tuple[int, dict[str, Any]]:
        encoded = urllib.parse.urlencode(data).encode("utf-8")
        req = urllib.request.Request(
            url,
            data=encoded,
            headers={"Content-Type": "application/x-www-form-urlencoded"},
            method="POST",
        )
        try:
            with urllib.request.urlopen(req, timeout=20) as resp:
                raw = resp.read().decode("utf-8")
                return resp.status, json.loads(raw) if raw else {}
        except urllib.error.HTTPError as exc:
            body = exc.read().decode("utf-8", errors="replace")
            try:
                parsed = json.loads(body) if body else {}
            except json.JSONDecodeError:
                parsed = {"error": body}
            return exc.code, parsed
        except urllib.error.URLError as exc:
            raise AuthenticationError(f"OAuth network request failed: {exc.reason}") from exc


class LoopbackOAuthFlow:
    """Authorization-code + PKCE desktop OAuth2 flow with local 127.0.0.1 callback."""

    def __init__(
        self,
        client_config: OAuth2ClientConfig,
        http_transport: OAuthHttpTransport | None = None,
    ) -> None:
        self._config = client_config
        self._http: OAuthHttpTransport = http_transport or UrllibOAuthTransport()

    def build_authorization_url(
        self,
        *,
        redirect_uri: str,
        pkce: PkceChallenge,
        scopes: tuple[str, ...] = (DRIVE_FILE_SCOPE,),
        explicit_broad_scope_authorized: bool = False,
    ) -> str:
        validated = validate_requested_scopes(
            scopes,
            explicit_broad_scope_authorized=explicit_broad_scope_authorized,
        )
        params = {
            "client_id": self._config.client_id,
            "redirect_uri": redirect_uri,
            "response_type": "code",
            "scope": " ".join(validated),
            "state": pkce.state,
            "code_challenge": pkce.code_challenge,
            "code_challenge_method": pkce.method,
            "access_type": "offline",
            "prompt": "consent",
        }
        return f"{self._config.auth_uri}?{urllib.parse.urlencode(params)}"

    def run_local_browser_flow(
        self,
        *,
        scopes: tuple[str, ...] = (DRIVE_FILE_SCOPE,),
        explicit_broad_scope_authorized: bool = False,
        timeout_seconds: float = 120.0,
        open_browser: bool = True,
    ) -> OAuthTokenBundle:
        pkce = generate_pkce_challenge()
        result_box: dict[str, str] = {}
        done = threading.Event()

        class _CallbackHandler(http.server.BaseHTTPRequestHandler):
            def do_GET(self) -> None:  # noqa: N802
                parsed = urllib.parse.urlparse(self.path)
                qs = urllib.parse.parse_qs(parsed.query)
                if parsed.path == "/favicon.ico" or not (set(qs.keys()) & {"code", "error", "state"}):
                    self.send_response(404)
                    self.end_headers()
                    return
                if "error" in qs:
                    result_box["error"] = qs["error"][0]
                if "state" in qs:
                    result_box["state"] = qs["state"][0]
                if "code" in qs:
                    result_box["code"] = qs["code"][0]
                self.send_response(200)
                self.send_header("Content-Type", "text/html; charset=utf-8")
                self.send_header("Cache-Control", "no-store")
                self.end_headers()
                self.wfile.write(b"<html><body><h3>Cuprum OAuth completed. You may close this window.</h3></body></html>")
                done.set()

            def log_message(self, format: str, *args: object) -> None:
                return

        server = http.server.HTTPServer(("127.0.0.1", 0), _CallbackHandler)
        port = server.server_address[1]
        redirect_uri = f"http://127.0.0.1:{port}"
        auth_url = self.build_authorization_url(
            redirect_uri=redirect_uri,
            pkce=pkce,
            scopes=scopes,
            explicit_broad_scope_authorized=explicit_broad_scope_authorized,
        )
        srv_thread = threading.Thread(target=server.serve_forever, daemon=True)
        srv_thread.start()
        try:
            if open_browser:
                webbrowser.open(auth_url)
            if not done.wait(timeout_seconds):
                raise AuthenticationError("Timed out waiting for OAuth2 browser callback.")
        finally:
            server.shutdown()
            server.server_close()

        if "error" in result_box:
            raise AuthenticationError(f"OAuth2 authorization denied: {result_box['error']}")
        if result_box.get("state") != pkce.state:
            raise OAuthStateMismatchError("OAuth2 callback state mismatch (possible CSRF).")
        code = result_box.get("code")
        if not code:
            raise AuthenticationError("OAuth2 callback missing authorization code.")

        return self.exchange_code(
            code=code,
            redirect_uri=redirect_uri,
            code_verifier=pkce.code_verifier,
            scopes=scopes,
        )

    def exchange_code(
        self,
        *,
        code: str,
        redirect_uri: str,
        code_verifier: str,
        scopes: tuple[str, ...] = (DRIVE_FILE_SCOPE,),
    ) -> OAuthTokenBundle:
        form: dict[str, str] = {
            "client_id": self._config.client_id,
            "code": code,
            "code_verifier": code_verifier,
            "grant_type": "authorization_code",
            "redirect_uri": redirect_uri,
        }
        if self._config.client_secret:
            form["client_secret"] = self._config.client_secret

        status, body = self._http.post_form(self._config.token_uri, form)
        if status >= 400 or "access_token" not in body:
            err_msg = redact_sensitive_text(str(body.get("error_description") or body.get("error") or status))
            raise AuthenticationError(f"OAuth2 token exchange failed: {err_msg}")

        expires_in = body.get("expires_in")
        expires_at = time.time() + float(expires_in) if expires_in is not None else None
        return OAuthTokenBundle(
            access_token=body["access_token"],
            refresh_token=body.get("refresh_token"),
            token_uri=self._config.token_uri,
            scopes=scopes,
            expires_at_epoch=expires_at,
            environment=self._config.environment,
        )

    def refresh_access_token(self, bundle: OAuthTokenBundle) -> OAuthTokenBundle:
        if not bundle.refresh_token:
            raise TokenExpiredError("Cannot refresh OAuth token: no refresh_token present.")
        form: dict[str, str] = {
            "client_id": self._config.client_id,
            "grant_type": "refresh_token",
            "refresh_token": bundle.refresh_token,
        }
        if self._config.client_secret:
            form["client_secret"] = self._config.client_secret

        status, body = self._http.post_form(bundle.token_uri or self._config.token_uri, form)
        if status >= 400 or "access_token" not in body:
            err_code = str(body.get("error", ""))
            if "invalid_grant" in err_code:
                raise AuthenticationError("OAuth2 refresh token was revoked or expired (invalid_grant).")
            raise AuthenticationError(redact_sensitive_text(f"OAuth2 token refresh failed: {body}"))

        expires_in = body.get("expires_in")
        expires_at = time.time() + float(expires_in) if expires_in is not None else None
        return OAuthTokenBundle(
            access_token=body["access_token"],
            refresh_token=body.get("refresh_token") or bundle.refresh_token,
            token_uri=bundle.token_uri,
            scopes=bundle.scopes,
            expires_at_epoch=expires_at,
            picker_granted_folder_ids=bundle.picker_granted_folder_ids,
            account_email=bundle.account_email,
            display_name=bundle.display_name,
            environment=bundle.environment,
        )

    def revoke_token(self, token_value: str) -> None:
        status, body = self._http.post_form(self._config.revoke_uri, {"token": token_value})
        if status >= 400:
            raise AuthenticationError(redact_sensitive_text(f"OAuth2 token revocation failed: {body}"))

    def revoke_and_logout(self, store: CredentialStore, profile: str = "default") -> bool:
        """Revokes the active token with Google OAuth and deletes locally persisted credentials."""
        bundle = store.load_token(profile)
        if bundle is None:
            return False
        target = bundle.refresh_token or bundle.access_token
        revoked_remote = False
        if target:
            try:
                self.revoke_token(target)
                revoked_remote = True
            except AuthenticationError:
                store.delete_token(profile)
                raise
        store.delete_token(profile)
        return revoked_remote


class CredentialStore(Protocol):
    def save_token(self, profile: str, bundle: OAuthTokenBundle) -> None: ...
    def load_token(self, profile: str) -> OAuthTokenBundle | None: ...
    def delete_token(self, profile: str) -> None: ...


def _bundle_to_json_bytes(bundle: OAuthTokenBundle) -> bytes:
    return json.dumps(
        {
            "access_token": bundle.access_token,
            "refresh_token": bundle.refresh_token,
            "token_uri": bundle.token_uri,
            "scopes": list(bundle.scopes),
            "expires_at_epoch": bundle.expires_at_epoch,
            "picker_granted_folder_ids": list(bundle.picker_granted_folder_ids),
            "account_email": bundle.account_email,
            "display_name": bundle.display_name,
            "environment": bundle.environment,
        }
    ).encode("utf-8")


def _bundle_from_json_dict(raw: dict[str, Any]) -> OAuthTokenBundle:
    return OAuthTokenBundle(
        access_token=raw["access_token"],
        refresh_token=raw.get("refresh_token"),
        token_uri=raw.get("token_uri", GOOGLE_TOKEN_URL),
        scopes=tuple(raw.get("scopes", (DRIVE_FILE_SCOPE,))),
        expires_at_epoch=raw.get("expires_at_epoch"),
        picker_granted_folder_ids=tuple(raw.get("picker_granted_folder_ids", ())),
        account_email=raw.get("account_email"),
        display_name=raw.get("display_name"),
        environment=raw.get("environment", "prod"),
    )


class FileCredentialStore:
    """Stores OAuth tokens in an owner-restricted store outside repo/manifests."""

    def __init__(self, store_dir: Path, *, environment: str = "prod") -> None:
        self.store_dir = store_dir
        self.environment = environment

    def _token_path(self, profile: str) -> Path:
        safe = sanitize_account_key(profile)
        return self.store_dir / self.environment / f"{safe}.token.json"

    def save_token(self, profile: str, bundle: OAuthTokenBundle) -> None:
        path = self._token_path(profile)
        path.parent.mkdir(parents=True, exist_ok=True)
        try:
            os.chmod(path.parent, 0o700)
        except OSError:
            pass
        if os.name != "nt" and path.parent.as_posix().startswith("/mnt/"):
            raise AuthenticationError(
                f"SECURITY ERROR: Refusing to store plaintext OAuth tokens on Windows DrvFs mount `{path.parent}`."
            )
        path.write_text(_bundle_to_json_bytes(bundle).decode("utf-8") + "\n", encoding="utf-8")
        try:
            os.chmod(path, 0o600)
        except OSError:
            pass

    def load_token(self, profile: str) -> OAuthTokenBundle | None:
        path = self._token_path(profile)
        if not path.exists():
            legacy = self.store_dir / f"{sanitize_account_key(profile)}.token.json"
            if not legacy.exists():
                return None
            path = legacy
        return _bundle_from_json_dict(json.loads(path.read_text(encoding="utf-8")))

    def delete_token(self, profile: str) -> None:
        for path in (
            self._token_path(profile),
            self.store_dir / f"{sanitize_account_key(profile)}.token.json",
        ):
            if path.exists():
                path.unlink()


class _DataBlob(ctypes.Structure):
    _fields_ = [("cbData", ctypes.wintypes.DWORD), ("pbData", ctypes.POINTER(ctypes.c_byte))]


def _dpapi_protect(data: bytes) -> bytes:
    crypt32 = ctypes.windll.crypt32  # type: ignore[attr-defined]
    kernel32 = ctypes.windll.kernel32  # type: ignore[attr-defined]
    in_buf = (ctypes.c_byte * len(data)).from_buffer_copy(data)
    in_blob = _DataBlob(len(data), in_buf)
    out_blob = _DataBlob()
    if not crypt32.CryptProtectData(ctypes.byref(in_blob), "cuprum", None, None, None, 0, ctypes.byref(out_blob)):
        raise AuthenticationError("Windows DPAPI CryptProtectData failed.")
    try:
        return ctypes.string_at(out_blob.pbData, out_blob.cbData)
    finally:
        kernel32.LocalFree(out_blob.pbData)


def _dpapi_unprotect(cipher: bytes) -> bytes:
    crypt32 = ctypes.windll.crypt32  # type: ignore[attr-defined]
    kernel32 = ctypes.windll.kernel32  # type: ignore[attr-defined]
    in_buf = (ctypes.c_byte * len(cipher)).from_buffer_copy(cipher)
    in_blob = _DataBlob(len(cipher), in_buf)
    out_blob = _DataBlob()
    if not crypt32.CryptUnprotectData(ctypes.byref(in_blob), None, None, None, None, 0, ctypes.byref(out_blob)):
        raise AuthenticationError("Windows DPAPI CryptUnprotectData failed.")
    try:
        return ctypes.string_at(out_blob.pbData, out_blob.cbData)
    finally:
        kernel32.LocalFree(out_blob.pbData)


def _resolve_wsl_powershell_bin() -> str | None:
    fixed = Path("/mnt/c/Windows/System32/WindowsPowerShell/v1.0/powershell.exe")
    if fixed.exists():
        return str(fixed)
    return shutil.which("powershell.exe")


def _ps_protect_via_wsl_bridge(raw: bytes) -> bytes:
    """Invokes Windows DPAPI ProtectedData from WSL2 without passing secrets in CLI arguments."""
    ps_bin = _resolve_wsl_powershell_bin()
    if not ps_bin:
        raise AuthenticationError("Windows DPAPI bridge unavailable: powershell.exe not found.")
    script = (
        "Add-Type -AssemblyName System.Security; "
        "$b64 = [Console]::In.ReadToEnd().Trim(); "
        "$raw = [Convert]::FromBase64String($b64); "
        "$enc = [System.Security.Cryptography.ProtectedData]::Protect($raw, $null, [System.Security.Cryptography.DataProtectionScope]::CurrentUser); "
        "[Console]::Out.Write([Convert]::ToBase64String($enc))"
    )
    proc = subprocess.run(
        [ps_bin, "-NoProfile", "-NonInteractive", "-Command", script],
        input=base64.b64encode(raw).decode("ascii"),
        capture_output=True,
        text=True,
        timeout=15,
        check=False,
    )
    if proc.returncode != 0 or not proc.stdout.strip():
        raise AuthenticationError(f"Windows DPAPI bridge encryption failed: {redact_sensitive_text(proc.stderr)}")
    return base64.b64decode(proc.stdout.strip().encode("ascii"))


def _ps_unprotect_via_wsl_bridge(cipher: bytes) -> bytes:
    ps_bin = _resolve_wsl_powershell_bin()
    if not ps_bin:
        raise AuthenticationError("Windows DPAPI bridge unavailable: powershell.exe not found.")
    script = (
        "Add-Type -AssemblyName System.Security; "
        "$b64 = [Console]::In.ReadToEnd().Trim(); "
        "$enc = [Convert]::FromBase64String($b64); "
        "$raw = [System.Security.Cryptography.ProtectedData]::Unprotect($enc, $null, [System.Security.Cryptography.DataProtectionScope]::CurrentUser); "
        "[Console]::Out.Write([Convert]::ToBase64String($raw))"
    )
    proc = subprocess.run(
        [ps_bin, "-NoProfile", "-NonInteractive", "-Command", script],
        input=base64.b64encode(cipher).decode("ascii"),
        capture_output=True,
        text=True,
        timeout=15,
        check=False,
    )
    if proc.returncode != 0 or not proc.stdout.strip():
        raise AuthenticationError(f"Windows DPAPI bridge decryption failed: {redact_sensitive_text(proc.stderr)}")
    return base64.b64decode(proc.stdout.strip().encode("ascii"))


class WindowsDpapiCredentialStore:
    """Encrypts OAuth credentials at rest using Windows DPAPI (with WSL2->Windows DPAPI bridge)."""

    def __init__(
        self,
        store_dir: Path,
        *,
        environment: str = "prod",
        allow_linux_file_fallback: bool = False,
    ) -> None:
        self.store_dir = store_dir
        self.environment = environment
        self.allow_linux_file_fallback = allow_linux_file_fallback
        self._fallback = FileCredentialStore(store_dir, environment=environment)

    @property
    def backend_name(self) -> str:
        if os.name == "nt":
            return "windows_dpapi"
        if _resolve_wsl_powershell_bin():
            return "wsl2_windows_dpapi_bridge"
        return "linux_0600_file"

    def _dpapi_path(self, profile: str) -> Path:
        safe = sanitize_account_key(profile)
        return self.store_dir / self.environment / f"{safe}.dpapi.bin"

    def save_token(self, profile: str, bundle: OAuthTokenBundle) -> None:
        raw = _bundle_to_json_bytes(bundle)
        path = self._dpapi_path(profile)
        if os.name == "nt":
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(_dpapi_protect(raw))
            return
        if _resolve_wsl_powershell_bin():
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(_ps_protect_via_wsl_bridge(raw))
            return
        if self.allow_linux_file_fallback:
            self._fallback.save_token(profile, bundle)
            return
        raise AuthenticationError(
            "Secure OS credential bridge unavailable on non-WSL Linux without explicit file fallback."
        )

    def load_token(self, profile: str) -> OAuthTokenBundle | None:
        path = self._dpapi_path(profile)
        if os.name == "nt":
            if not path.exists():
                legacy = self.store_dir / f"{sanitize_account_key(profile)}.dpapi.bin"
                if not legacy.exists():
                    return None
                path = legacy
            return _bundle_from_json_dict(json.loads(_dpapi_unprotect(path.read_bytes()).decode("utf-8")))
        if _resolve_wsl_powershell_bin():
            if not path.exists():
                legacy = self.store_dir / f"{sanitize_account_key(profile)}.dpapi.bin"
                if not legacy.exists():
                    return None
                path = legacy
            return _bundle_from_json_dict(json.loads(_ps_unprotect_via_wsl_bridge(path.read_bytes()).decode("utf-8")))
        if self.allow_linux_file_fallback:
            return self._fallback.load_token(profile)
        return None

    def delete_token(self, profile: str) -> None:
        for path in (
            self._dpapi_path(profile),
            self.store_dir / f"{sanitize_account_key(profile)}.dpapi.bin",
        ):
            if path.exists():
                path.unlink()
        self._fallback.delete_token(profile)
