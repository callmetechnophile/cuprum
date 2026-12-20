"""OAuth2 PKCE + loopback flow, Windows DPAPI credential storage, and log redaction."""

from __future__ import annotations

import base64
import ctypes
import ctypes.wintypes
import getpass
import hashlib
import hmac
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
OIDC_SCOPES = ("openid", "email", "profile")
DEFAULT_AUTH_SCOPES = (DRIVE_FILE_SCOPE, *OIDC_SCOPES)

GOOGLE_AUTH_URL = "https://accounts.google.com/o/oauth2/v2/auth"
GOOGLE_TOKEN_URL = "https://oauth2.googleapis.com/token"
GOOGLE_REVOKE_URL = "https://oauth2.googleapis.com/revoke"
GOOGLE_USERINFO_URL = "https://openidconnect.googleapis.com/v1/userinfo"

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


class SecretServiceUnavailableError(AuthenticationError):
    """Raised when a secure OS credential store is unavailable on native Linux."""


_SECRET_PATTERNS = [
    re.compile(r"(Bearer\s+)[A-Za-z0-9\-._~+/]+=*", re.IGNORECASE),
    re.compile(
        r'(["\'](?:access_token|refresh_token|id_token|client_secret|oauth_token|code_verifier|authorization_code|picker_api_key|api_key|code)["\']\s*:\s*["\'])[^"\']*(["\'])',
        re.IGNORECASE,
    ),
    re.compile(
        r"((?:access_token|refresh_token|id_token|client_secret|oauth_token|code_verifier|authorization_code|picker_api_key|api_key|code|token)\s*=\s*)[^\s,&;\"']+",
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


def validate_explicit_account_identifier(identifier: str) -> str:
    """Validates a real user/account key, rejecting anonymous 'default' fallbacks or path escapes."""
    cleaned = identifier.strip()
    if not cleaned or cleaned.lower() == "default":
        raise AuthenticationError(
            "Explicit user account identifier is required; anonymous 'default' accounts are prohibited."
        )
    if ".." in cleaned or "/" in cleaned or "\\" in cleaned or "\x00" in cleaned:
        raise AuthenticationError(f"Invalid account identifier `{cleaned}`.")
    return cleaned


_CACHED_OS_USER_ID: str | None = None


def current_os_user_id() -> str:
    """Returns a stable identifier for the current operating-system user."""
    global _CACHED_OS_USER_ID
    if _CACHED_OS_USER_ID is not None:
        return _CACHED_OS_USER_ID
    if os.name == "nt":
        try:
            proc = subprocess.run(
                ["whoami", "/user", "/fo", "csv", "/nh"],
                capture_output=True,
                text=True,
                timeout=5,
                check=False,
            )
            if proc.returncode == 0 and "," in proc.stdout:
                sid = proc.stdout.strip().splitlines()[0].split(",")[-1].strip().strip('"')
                if sid:
                    _CACHED_OS_USER_ID = f"win-sid:{sid}"
                    return _CACHED_OS_USER_ID
        except OSError:
            pass
        dom = os.environ.get("USERDOMAIN", "").strip()
        usr = os.environ.get("USERNAME", getpass.getuser()).strip()
        _CACHED_OS_USER_ID = f"win:{dom}\\{usr}" if dom else f"win:{usr}"
        return _CACHED_OS_USER_ID
    _CACHED_OS_USER_ID = f"uid:{os.getuid()}"
    return _CACHED_OS_USER_ID


def _decode_jwt_claims(id_token: str) -> dict[str, Any]:
    """Decodes JWT payload received directly over TLS from Google's OAuth2 token endpoint."""
    parts = id_token.split(".")
    if len(parts) < 2:
        return {}
    b64 = parts[1] + "=" * ((4 - len(parts[1]) % 4) % 4)
    try:
        raw = base64.urlsafe_b64decode(b64.encode("ascii"))
        parsed = json.loads(raw.decode("utf-8"))
        return parsed if isinstance(parsed, dict) else {}
    except Exception:
        return {}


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
        env_secrets = _read_user_secrets_env()
        resolved_picker = (
            picker_api_key
            or os.environ.get(f"CUPRUM_GOOGLE_PICKER_API_KEY_{environment.upper()}")
            or os.environ.get("CUPRUM_GOOGLE_PICKER_API_KEY")
            or env_secrets.get(f"CUPRUM_GOOGLE_PICKER_API_KEY_{environment.upper()}")
            or env_secrets.get("CUPRUM_GOOGLE_PICKER_API_KEY")
        )
        return cls(
            client_id=client_id,
            client_secret=section.get("client_secret"),
            auth_uri=section.get("auth_uri", GOOGLE_AUTH_URL),
            token_uri=section.get("token_uri", GOOGLE_TOKEN_URL),
            environment=environment,
            picker_api_key=resolved_picker,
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
        env_secrets = _read_user_secrets_env()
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

        client_id = (
            os.environ.get(f"CUPRUM_GOOGLE_CLIENT_ID{suffix}")
            or os.environ.get("CUPRUM_GOOGLE_CLIENT_ID")
            or env_secrets.get(f"CUPRUM_GOOGLE_CLIENT_ID{suffix}")
            or env_secrets.get("CUPRUM_GOOGLE_CLIENT_ID")
        )
        client_secret = (
            os.environ.get(f"CUPRUM_GOOGLE_CLIENT_SECRET{suffix}")
            or os.environ.get("CUPRUM_GOOGLE_CLIENT_SECRET")
            or env_secrets.get(f"CUPRUM_GOOGLE_CLIENT_SECRET{suffix}")
            or env_secrets.get("CUPRUM_GOOGLE_CLIENT_SECRET")
        )
        picker_key = (
            os.environ.get(f"CUPRUM_GOOGLE_PICKER_API_KEY{suffix}")
            or os.environ.get("CUPRUM_GOOGLE_PICKER_API_KEY")
            or env_secrets.get(f"CUPRUM_GOOGLE_PICKER_API_KEY{suffix}")
            or env_secrets.get("CUPRUM_GOOGLE_PICKER_API_KEY")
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
    scopes: tuple[str, ...] = DEFAULT_AUTH_SCOPES
    expires_at_epoch: float | None = None
    picker_granted_folder_ids: tuple[str, ...] = ()
    account_email: str | None = None
    display_name: str | None = None
    environment: str = "prod"
    provider_sub: str | None = None
    email_verified: bool = False
    os_user_id: str | None = None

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

    @property
    def account_key(self) -> str | None:
        return self.provider_sub or self.account_email

    def to_safe_summary(self) -> dict[str, object]:
        return {
            "authenticated": bool(self.access_token),
            "expired": self.is_expired(),
            "has_refresh_token": bool(self.refresh_token),
            "provider_sub": self.provider_sub,
            "account_email": self.account_email,
            "email_verified": self.email_verified,
            "display_name": self.display_name,
            "os_user_id": self.os_user_id,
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
        provider_sub=bundle.provider_sub,
        email_verified=bundle.email_verified,
        os_user_id=bundle.os_user_id,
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

    def get_json(self, url: str, *, bearer_token: str) -> tuple[int, dict[str, Any]]:
        req = urllib.request.Request(
            url,
            headers={"Authorization": f"Bearer {bearer_token}"},
            method="GET",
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
            raise AuthenticationError(f"OAuth userinfo request failed: {exc.reason}") from exc


class LoopbackOAuthFlow:
    """Authorization-code + PKCE desktop OAuth2/OIDC flow with local 127.0.0.1 callback."""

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
        scopes: tuple[str, ...] | None = None,
        explicit_broad_scope_authorized: bool = False,
        login_hint: str | None = None,
    ) -> str:
        validated = validate_requested_scopes(
            scopes or DEFAULT_AUTH_SCOPES,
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
            "prompt": "consent select_account",
        }
        if login_hint:
            params["login_hint"] = login_hint
        return f"{self._config.auth_uri}?{urllib.parse.urlencode(params)}"

    def run_local_browser_flow(
        self,
        *,
        scopes: tuple[str, ...] | None = None,
        explicit_broad_scope_authorized: bool = False,
        timeout_seconds: float = 120.0,
        open_browser: bool = True,
        login_hint: str | None = None,
        require_verified_oidc: bool = False,
    ) -> OAuthTokenBundle:
        effective_scopes = scopes or DEFAULT_AUTH_SCOPES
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
            scopes=effective_scopes,
            explicit_broad_scope_authorized=explicit_broad_scope_authorized,
            login_hint=login_hint,
        )
        srv_thread = threading.Thread(target=server.serve_forever, daemon=True)
        srv_thread.start()
        try:
            if open_browser:
                open_url_in_system_browser(auth_url)
            if not done.wait(timeout_seconds):
                raise AuthenticationError("Timed out waiting for OAuth2 browser callback.")
        finally:
            server.shutdown()
            server.server_close()

        if "error" in result_box:
            raise AuthenticationError(f"OAuth2 authorization denied: {result_box['error']}")
        if not hmac.compare_digest(result_box.get("state", ""), pkce.state):
            raise OAuthStateMismatchError("OAuth2 callback state mismatch (possible CSRF).")
        code = result_box.get("code")
        if not code:
            raise AuthenticationError("OAuth2 callback missing authorization code.")

        return self.exchange_code(
            code=code,
            redirect_uri=redirect_uri,
            code_verifier=pkce.code_verifier,
            scopes=effective_scopes,
            require_verified_oidc=require_verified_oidc,
        )

    def resolve_oidc_identity(self, access_token: str, id_token: str | None = None) -> dict[str, Any]:
        claims = _decode_jwt_claims(id_token) if id_token else {}
        if not claims.get("sub") or not claims.get("email"):
            get_json = getattr(self._http, "get_json", None)
            if callable(get_json):
                status, info = get_json(GOOGLE_USERINFO_URL, bearer_token=access_token)
                if status == 200 and isinstance(info, dict):
                    claims = {**info, **claims}
        return {
            "provider_sub": claims.get("sub"),
            "account_email": claims.get("email"),
            "email_verified": bool(claims.get("email_verified", False)),
            "display_name": claims.get("name") or claims.get("given_name"),
        }

    def exchange_code(
        self,
        *,
        code: str,
        redirect_uri: str,
        code_verifier: str,
        scopes: tuple[str, ...] | None = None,
        require_verified_oidc: bool = False,
    ) -> OAuthTokenBundle:
        effective_scopes = scopes or DEFAULT_AUTH_SCOPES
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
        ident = self.resolve_oidc_identity(body["access_token"], body.get("id_token"))
        sub = ident.get("provider_sub")
        email = ident.get("account_email")
        verified = bool(ident.get("email_verified", False))
        if require_verified_oidc:
            if not sub or not email or not verified:
                raise AuthenticationError(
                    "Google OIDC identity verification failed: missing verified email or subject identifier (`sub`)."
                )
        scope_str = str(body.get("scope") or "").strip()
        resolved_scopes = tuple(scope_str.split()) if scope_str else effective_scopes
        return OAuthTokenBundle(
            access_token=body["access_token"],
            refresh_token=body.get("refresh_token"),
            token_uri=self._config.token_uri,
            scopes=resolved_scopes,
            expires_at_epoch=expires_at,
            account_email=email,
            display_name=ident.get("display_name"),
            environment=self._config.environment,
            provider_sub=sub,
            email_verified=verified,
            os_user_id=current_os_user_id(),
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
        id_claims = _decode_jwt_claims(body["id_token"]) if body.get("id_token") else {}
        new_sub = id_claims.get("sub")
        if new_sub and bundle.provider_sub and new_sub != bundle.provider_sub:
            raise AuthenticationError(
                "OAuth2 refresh returned mismatched OIDC subject (`sub`); refusing token replacement."
            )
        return OAuthTokenBundle(
            access_token=body["access_token"],
            refresh_token=body.get("refresh_token") or bundle.refresh_token,
            token_uri=bundle.token_uri,
            scopes=bundle.scopes,
            expires_at_epoch=expires_at,
            picker_granted_folder_ids=bundle.picker_granted_folder_ids,
            account_email=id_claims.get("email") or bundle.account_email,
            display_name=id_claims.get("name") or bundle.display_name,
            environment=bundle.environment,
            provider_sub=bundle.provider_sub or new_sub,
            email_verified=bool(id_claims.get("email_verified", bundle.email_verified)),
            os_user_id=bundle.os_user_id or current_os_user_id(),
        )

    def revoke_token(self, token_value: str) -> None:
        status, body = self._http.post_form(self._config.revoke_uri, {"token": token_value})
        if status >= 400:
            raise AuthenticationError(redact_sensitive_text(f"OAuth2 token revocation failed: {body}"))

    def revoke_and_logout(self, store: CredentialStore, profile: str) -> bool:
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
            "provider_sub": bundle.provider_sub,
            "email_verified": bundle.email_verified,
            "os_user_id": bundle.os_user_id,
        }
    ).encode("utf-8")


def _bundle_from_json_dict(raw: dict[str, Any]) -> OAuthTokenBundle:
    return OAuthTokenBundle(
        access_token=raw["access_token"],
        refresh_token=raw.get("refresh_token"),
        token_uri=raw.get("token_uri", GOOGLE_TOKEN_URL),
        scopes=tuple(raw.get("scopes", DEFAULT_AUTH_SCOPES)),
        expires_at_epoch=raw.get("expires_at_epoch"),
        picker_granted_folder_ids=tuple(raw.get("picker_granted_folder_ids", ())),
        account_email=raw.get("account_email"),
        display_name=raw.get("display_name"),
        environment=raw.get("environment", "prod"),
        provider_sub=raw.get("provider_sub"),
        email_verified=bool(raw.get("email_verified", False)),
        os_user_id=raw.get("os_user_id"),
    )


def _atomic_write_restricted_bytes(path: Path, data: bytes) -> None:
    """Atomically writes `data` with 0o600/0o700 permissions enforced prior to writing bytes."""
    path.parent.mkdir(parents=True, exist_ok=True)
    if os.name != "nt":
        os.chmod(path.parent, 0o700)
    tmp_path = path.with_name(f".{path.name}.{secrets.token_hex(6)}.tmp")
    flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL
    if hasattr(os, "O_NOFOLLOW"):
        flags |= os.O_NOFOLLOW
    fd = os.open(tmp_path, flags, 0o600)
    try:
        with os.fdopen(fd, "wb") as handle:
            handle.write(data)
            handle.flush()
            os.fsync(handle.fileno())
        os.replace(tmp_path, path)
    finally:
        if tmp_path.exists():
            tmp_path.unlink(missing_ok=True)


class FileCredentialStore:
    """Test-only/explicit local credential store enforcing 0o600 atomic creation."""

    def __init__(self, store_dir: Path, *, environment: str = "prod") -> None:
        self.store_dir = store_dir
        self.environment = environment

    def _token_path(self, profile: str) -> Path:
        safe = sanitize_account_key(profile)
        return self.store_dir / self.environment / f"{safe}.token.json"

    def save_token(self, profile: str, bundle: OAuthTokenBundle) -> None:
        path = self._token_path(profile)
        if os.name != "nt" and path.parent.as_posix().startswith("/mnt/"):
            raise AuthenticationError(
                f"SECURITY ERROR: Refusing to store OAuth tokens on Windows DrvFs mount `{path.parent}`."
            )
        _atomic_write_restricted_bytes(path, _bundle_to_json_bytes(bundle) + b"\n")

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


class EncryptedLocalCredentialStore:
    """Explicit opt-in AES-256-GCM credential store bound to OS user, environment, and account key."""

    def __init__(
        self,
        store_dir: Path,
        *,
        environment: str = "prod",
        os_user_id: str | None = None,
        passphrase: str | None = None,
    ) -> None:
        self.store_dir = store_dir
        self.environment = environment
        self.os_user_id = os_user_id or current_os_user_id()
        self._passphrase = passphrase or os.environ.get("CUPRUM_KEYSTORE_PASSPHRASE") or ""

    @property
    def backend_name(self) -> str:
        return "linux_encrypted_aesgcm" if os.name != "nt" else "local_encrypted_aesgcm"

    def _token_path(self, profile: str) -> Path:
        safe = sanitize_account_key(profile)
        user_hash = hashlib.sha256(self.os_user_id.encode("utf-8")).hexdigest()[:12]
        return self.store_dir / self.environment / user_hash / f"{safe}.enc.json"

    def _aad(self, profile: str) -> bytes:
        return f"cuprum-v1|{self.environment}|{self.os_user_id}|{sanitize_account_key(profile)}".encode("utf-8")

    def _machine_material(self) -> bytes:
        if self._passphrase:
            return self._passphrase.encode("utf-8")
        for mid_path in (Path("/etc/machine-id"), Path("/var/lib/dbus/machine-id")):
            if mid_path.exists():
                val = mid_path.read_text(encoding="utf-8").strip()
                if val:
                    return f"{val}:{self.os_user_id}".encode("utf-8")
        return f"cuprum-host:{self.os_user_id}:{os.path.expanduser('~')}".encode("utf-8")

    def _derive_key(self, salt: bytes) -> bytes:
        from cryptography.hazmat.primitives import hashes
        from cryptography.hazmat.primitives.kdf.pbkdf2 import PBKDF2HMAC

        kdf = PBKDF2HMAC(algorithm=hashes.SHA256(), length=32, salt=salt, iterations=200_000)
        return kdf.derive(self._machine_material() + f"|{self.os_user_id}|{self.environment}".encode("utf-8"))

    def save_token(self, profile: str, bundle: OAuthTokenBundle) -> None:
        from cryptography.hazmat.primitives.ciphers.aead import AESGCM

        path = self._token_path(profile)
        if os.name != "nt" and path.parent.as_posix().startswith("/mnt/"):
            raise AuthenticationError(
                f"SECURITY ERROR: Refusing encrypted token storage on Windows DrvFs mount `{path.parent}`."
            )
        salt = secrets.token_bytes(16)
        nonce = secrets.token_bytes(12)
        key = self._derive_key(salt)
        ct = AESGCM(key).encrypt(nonce, _bundle_to_json_bytes(bundle), self._aad(profile))
        envelope = json.dumps(
            {
                "v": 1,
                "alg": "AES-256-GCM",
                "environment": self.environment,
                "os_user_id": self.os_user_id,
                "profile": sanitize_account_key(profile),
                "salt_b64": base64.b64encode(salt).decode("ascii"),
                "nonce_b64": base64.b64encode(nonce).decode("ascii"),
                "ct_b64": base64.b64encode(ct).decode("ascii"),
            }
        ).encode("utf-8")
        _atomic_write_restricted_bytes(path, envelope + b"\n")

    def load_token(self, profile: str) -> OAuthTokenBundle | None:
        from cryptography.hazmat.primitives.ciphers.aead import AESGCM

        path = self._token_path(profile)
        if not path.exists():
            return None
        try:
            env = json.loads(path.read_text(encoding="utf-8"))
            salt = base64.b64decode(env["salt_b64"])
            nonce = base64.b64decode(env["nonce_b64"])
            ct = base64.b64decode(env["ct_b64"])
            plain = AESGCM(self._derive_key(salt)).decrypt(nonce, ct, self._aad(profile))
        except Exception as exc:
            raise AuthenticationError(
                f"Encrypted credential decryption failed for `{profile}` (wrong user/account binding or tampered file)."
            ) from exc
        bundle = _bundle_from_json_dict(json.loads(plain.decode("utf-8")))
        if bundle.os_user_id and bundle.os_user_id != self.os_user_id:
            raise AuthenticationError(
                f"Cross-user credential access denied: expected {self.os_user_id}, got {bundle.os_user_id}."
            )
        return bundle

    def delete_token(self, profile: str) -> None:
        path = self._token_path(profile)
        if path.exists():
            path.unlink()


class LinuxSecretServiceCredentialStore:
    """Stores OAuth credentials in D-Bus Secret Service (GNOME Keyring / KeePassXC)."""

    def __init__(self, *, environment: str = "prod", os_user_id: str | None = None) -> None:
        self.environment = environment
        self.os_user_id = os_user_id or current_os_user_id()

    @property
    def backend_name(self) -> str:
        return "linux_secret_service"

    def _attrs(self, profile: str) -> dict[str, str]:
        return {
            "application": "cuprum",
            "environment": self.environment,
            "os_user_id": self.os_user_id,
            "account_key": sanitize_account_key(profile),
        }

    def _collection(self) -> Any:
        try:
            import secretstorage  # type: ignore[import-not-found]

            conn = secretstorage.dbus_init()
            collection = secretstorage.get_default_collection(conn)
            if collection.is_locked():
                collection.unlock()
            return collection
        except Exception as exc:
            raise SecretServiceUnavailableError(
                f"Linux Secret Service unavailable or locked: {exc}"
            ) from exc

    def save_token(self, profile: str, bundle: OAuthTokenBundle) -> None:
        coll = self._collection()
        attrs = self._attrs(profile)
        label = f"Cuprum Google OAuth ({self.environment}:{attrs['account_key']})"
        coll.create_item(label, attrs, _bundle_to_json_bytes(bundle), replace=True)

    def load_token(self, profile: str) -> OAuthTokenBundle | None:
        coll = self._collection()
        items = list(coll.search_items(self._attrs(profile)))
        if not items:
            return None
        bundle = _bundle_from_json_dict(json.loads(items[0].get_secret().decode("utf-8")))
        if bundle.os_user_id and bundle.os_user_id != self.os_user_id:
            raise AuthenticationError("Cross-user Secret Service credential mismatch.")
        return bundle

    def delete_token(self, profile: str) -> None:
        coll = self._collection()
        for item in list(coll.search_items(self._attrs(profile))):
            item.delete()


def _account_dpapi_entropy(environment: str, os_user_id: str, profile: str) -> bytes:
    raw = f"cuprum-dpapi-v1|{environment}|{os_user_id}|{sanitize_account_key(profile)}"
    return hashlib.sha256(raw.encode("utf-8")).digest()


class _DataBlob(ctypes.Structure):
    _fields_ = [("cbData", ctypes.wintypes.DWORD), ("pbData", ctypes.POINTER(ctypes.c_byte))]


def _dpapi_protect(data: bytes, entropy: bytes | None = None) -> bytes:
    crypt32 = ctypes.windll.crypt32  # type: ignore[attr-defined]
    kernel32 = ctypes.windll.kernel32  # type: ignore[attr-defined]
    in_buf = (ctypes.c_byte * len(data)).from_buffer_copy(data)
    in_blob = _DataBlob(len(data), in_buf)
    out_blob = _DataBlob()
    ent_ref = None
    if entropy:
        ent_buf = (ctypes.c_byte * len(entropy)).from_buffer_copy(entropy)
        ent_blob = _DataBlob(len(entropy), ent_buf)
        ent_ref = ctypes.byref(ent_blob)
    if not crypt32.CryptProtectData(ctypes.byref(in_blob), "cuprum", ent_ref, None, None, 0, ctypes.byref(out_blob)):
        raise AuthenticationError("Windows DPAPI CryptProtectData failed.")
    try:
        return ctypes.string_at(out_blob.pbData, out_blob.cbData)
    finally:
        kernel32.LocalFree(out_blob.pbData)


def _dpapi_unprotect(cipher: bytes, entropy: bytes | None = None) -> bytes:
    crypt32 = ctypes.windll.crypt32  # type: ignore[attr-defined]
    kernel32 = ctypes.windll.kernel32  # type: ignore[attr-defined]
    in_buf = (ctypes.c_byte * len(cipher)).from_buffer_copy(cipher)
    in_blob = _DataBlob(len(cipher), in_buf)
    out_blob = _DataBlob()
    ent_ref = None
    if entropy:
        ent_buf = (ctypes.c_byte * len(entropy)).from_buffer_copy(entropy)
        ent_blob = _DataBlob(len(entropy), ent_buf)
        ent_ref = ctypes.byref(ent_blob)
    if not crypt32.CryptUnprotectData(ctypes.byref(in_blob), None, ent_ref, None, None, 0, ctypes.byref(out_blob)):
        raise AuthenticationError("Windows DPAPI CryptUnprotectData failed (account/entropy mismatch or invalid ciphertext).")
    try:
        return ctypes.string_at(out_blob.pbData, out_blob.cbData)
    finally:
        kernel32.LocalFree(out_blob.pbData)


def _read_user_secrets_env() -> dict[str, str]:
    xdg_cfg = os.environ.get("XDG_CONFIG_HOME")
    base = Path(xdg_cfg) if xdg_cfg else (Path.home() / ".config")
    secrets_path = base / "cuprum" / "secrets.env"
    if not secrets_path.is_file():
        return {}
    out: dict[str, str] = {}
    try:
        for raw_line in secrets_path.read_text(encoding="utf-8", errors="ignore").splitlines():
            line = raw_line.strip()
            if not line or line.startswith("#") or "=" not in line:
                continue
            k, v = line.split("=", 1)
            key = k.strip().removeprefix("export ").strip()
            val = v.strip().strip('"').strip("'")
            if key and val:
                out[key] = val
    except OSError:
        return {}
    return out


def open_url_in_system_browser(url: str) -> bool:
    """Opens a localhost/OAuth URL via system browser, bridging WSL2 to Windows Start-Process."""
    try:
        if webbrowser.open(url):
            return True
    except webbrowser.Error:
        pass
    ps_bin = _resolve_wsl_powershell_bin()
    if ps_bin:
        try:
            proc = subprocess.run(
                [
                    ps_bin,
                    "-NoProfile",
                    "-NonInteractive",
                    "-Command",
                    "$u = [Console]::In.ReadLine().Trim(); if ($u) { Start-Process -FilePath $u }",
                ],
                input=url + "\n",
                capture_output=True,
                text=True,
                timeout=10,
                check=False,
            )
            return proc.returncode == 0
        except (OSError, subprocess.SubprocessError):
            return False
    return False


def _resolve_wsl_powershell_bin() -> str | None:
    fixed = Path("/mnt/c/Windows/System32/WindowsPowerShell/v1.0/powershell.exe")
    if fixed.exists():
        return str(fixed)
    return shutil.which("powershell.exe")


def _ps_protect_via_wsl_bridge(raw: bytes, entropy: bytes | None = None) -> bytes:
    """Invokes Windows DPAPI ProtectedData from WSL2 without passing secrets in CLI arguments."""
    ps_bin = _resolve_wsl_powershell_bin()
    if not ps_bin:
        raise AuthenticationError("Windows DPAPI bridge unavailable: powershell.exe not found.")
    script = (
        "Add-Type -AssemblyName System.Security; "
        "$payload = ([Console]::In.ReadToEnd().Trim() | ConvertFrom-Json); "
        "$raw = [Convert]::FromBase64String($payload.data); "
        "$ent = if ($payload.entropy) { [Convert]::FromBase64String($payload.entropy) } else { $null }; "
        "$enc = [System.Security.Cryptography.ProtectedData]::Protect($raw, $ent, [System.Security.Cryptography.DataProtectionScope]::CurrentUser); "
        "[Console]::Out.Write([Convert]::ToBase64String($enc))"
    )
    stdin_doc = json.dumps(
        {
            "data": base64.b64encode(raw).decode("ascii"),
            "entropy": base64.b64encode(entropy).decode("ascii") if entropy else None,
        }
    )
    proc = subprocess.run(
        [ps_bin, "-NoProfile", "-NonInteractive", "-Command", script],
        input=stdin_doc,
        capture_output=True,
        text=True,
        timeout=15,
        check=False,
    )
    if proc.returncode != 0 or not proc.stdout.strip():
        raise AuthenticationError(f"Windows DPAPI bridge encryption failed: {redact_sensitive_text(proc.stderr)}")
    return base64.b64decode(proc.stdout.strip().encode("ascii"))


def _ps_unprotect_via_wsl_bridge(cipher: bytes, entropy: bytes | None = None) -> bytes:
    ps_bin = _resolve_wsl_powershell_bin()
    if not ps_bin:
        raise AuthenticationError("Windows DPAPI bridge unavailable: powershell.exe not found.")
    script = (
        "Add-Type -AssemblyName System.Security; "
        "$payload = ([Console]::In.ReadToEnd().Trim() | ConvertFrom-Json); "
        "$enc = [Convert]::FromBase64String($payload.data); "
        "$ent = if ($payload.entropy) { [Convert]::FromBase64String($payload.entropy) } else { $null }; "
        "$raw = [System.Security.Cryptography.ProtectedData]::Unprotect($enc, $ent, [System.Security.Cryptography.DataProtectionScope]::CurrentUser); "
        "[Console]::Out.Write([Convert]::ToBase64String($raw))"
    )
    stdin_doc = json.dumps(
        {
            "data": base64.b64encode(cipher).decode("ascii"),
            "entropy": base64.b64encode(entropy).decode("ascii") if entropy else None,
        }
    )
    proc = subprocess.run(
        [ps_bin, "-NoProfile", "-NonInteractive", "-Command", script],
        input=stdin_doc,
        capture_output=True,
        text=True,
        timeout=15,
        check=False,
    )
    if proc.returncode != 0 or not proc.stdout.strip():
        raise AuthenticationError(
            f"Windows DPAPI bridge decryption failed: {redact_sensitive_text(proc.stderr)}"
        )
    return base64.b64decode(proc.stdout.strip().encode("ascii"))


class WindowsDpapiCredentialStore:
    """Encrypts OAuth credentials at rest using account-bound Windows DPAPI or encrypted local store."""

    def __init__(
        self,
        store_dir: Path,
        *,
        environment: str = "prod",
        allow_linux_file_fallback: bool = False,
        os_user_id: str | None = None,
    ) -> None:
        self.store_dir = store_dir
        self.environment = environment
        self.allow_linux_file_fallback = allow_linux_file_fallback
        self.os_user_id = os_user_id or current_os_user_id()
        # Non-WSL fallback is strictly AES-256-GCM encrypted (never plaintext token JSON)
        self._encrypted_fallback = EncryptedLocalCredentialStore(
            store_dir,
            environment=environment,
            os_user_id=self.os_user_id,
        )

    @property
    def backend_name(self) -> str:
        if os.name == "nt":
            return "windows_dpapi"
        if _resolve_wsl_powershell_bin():
            return "wsl2_windows_dpapi_bridge"
        if self.allow_linux_file_fallback:
            return self._encrypted_fallback.backend_name
        return "unavailable_fail_closed"

    def _dpapi_path(self, profile: str) -> Path:
        safe = sanitize_account_key(profile)
        return self.store_dir / self.environment / f"{safe}.dpapi.bin"

    def save_token(self, profile: str, bundle: OAuthTokenBundle) -> None:
        raw = _bundle_to_json_bytes(bundle)
        path = self._dpapi_path(profile)
        entropy = _account_dpapi_entropy(self.environment, self.os_user_id, profile)
        if os.name == "nt":
            _atomic_write_restricted_bytes(path, _dpapi_protect(raw, entropy))
            return
        if _resolve_wsl_powershell_bin():
            _atomic_write_restricted_bytes(path, _ps_protect_via_wsl_bridge(raw, entropy))
            return
        if self.allow_linux_file_fallback:
            self._encrypted_fallback.save_token(profile, bundle)
            return
        raise AuthenticationError(
            "Secure OS credential bridge unavailable on non-WSL Linux; enable Linux Secret Service or explicit encrypted store."
        )

    def load_token(self, profile: str) -> OAuthTokenBundle | None:
        path = self._dpapi_path(profile)
        entropy = _account_dpapi_entropy(self.environment, self.os_user_id, profile)
        if os.name == "nt":
            if not path.exists():
                legacy = self.store_dir / f"{sanitize_account_key(profile)}.dpapi.bin"
                if not legacy.exists():
                    return None
                path = legacy
            bundle = _bundle_from_json_dict(
                json.loads(_dpapi_unprotect(path.read_bytes(), entropy).decode("utf-8"))
            )
            if bundle.os_user_id and bundle.os_user_id != self.os_user_id:
                raise AuthenticationError("Cross-user DPAPI credential access denied.")
            return bundle
        if _resolve_wsl_powershell_bin():
            if not path.exists():
                legacy = self.store_dir / f"{sanitize_account_key(profile)}.dpapi.bin"
                if not legacy.exists():
                    return None
                path = legacy
            bundle = _bundle_from_json_dict(
                json.loads(_ps_unprotect_via_wsl_bridge(path.read_bytes(), entropy).decode("utf-8"))
            )
            if bundle.os_user_id and bundle.os_user_id != self.os_user_id:
                raise AuthenticationError("Cross-user WSL2 DPAPI credential access denied.")
            return bundle
        if self.allow_linux_file_fallback:
            return self._encrypted_fallback.load_token(profile)
        return None

    def delete_token(self, profile: str) -> None:
        for path in (
            self._dpapi_path(profile),
            self.store_dir / f"{sanitize_account_key(profile)}.dpapi.bin",
        ):
            if path.exists():
                path.unlink()
        self._encrypted_fallback.delete_token(profile)


def _is_windows_host() -> bool:
    return os.name == "nt"


def build_platform_credential_store(
    *,
    environment: str = "prod",
    store_dir: Path | None = None,
    allow_encrypted_fallback: bool | None = None,
    os_user_id: str | None = None,
) -> CredentialStore:
    """Selects OS-backed credential storage and fails closed when no secure store is configured."""
    resolved_user = os_user_id or current_os_user_id()
    if _is_windows_host():
        target_dir = store_dir or (
            Path(os.environ.get("LOCALAPPDATA", r"D:\Electronics")) / "Cuprum" / "secrets" / "tokens"
        )
        return WindowsDpapiCredentialStore(
            target_dir,
            environment=environment,
            allow_linux_file_fallback=False,
            os_user_id=resolved_user,
        )

    xdg_data = Path(os.environ.get("XDG_DATA_HOME", str(Path.home() / ".local" / "share")))
    target_dir = store_dir or (xdg_data / "cuprum" / "secrets" / "tokens")

    if _resolve_wsl_powershell_bin():
        return WindowsDpapiCredentialStore(
            target_dir,
            environment=environment,
            allow_linux_file_fallback=False,
            os_user_id=resolved_user,
        )

    ss_store = LinuxSecretServiceCredentialStore(environment=environment, os_user_id=resolved_user)
    try:
        ss_store._collection()
        return ss_store
    except SecretServiceUnavailableError:
        opt_in = (
            allow_encrypted_fallback
            if allow_encrypted_fallback is not None
            else os.environ.get("CUPRUM_ALLOW_ENCRYPTED_FILE_FALLBACK", "").strip().lower()
            in {"1", "true", "yes"}
        )
        if opt_in:
            return EncryptedLocalCredentialStore(
                target_dir,
                environment=environment,
                os_user_id=resolved_user,
            )
        raise AuthenticationError(
            "Linux Secret Service (D-Bus keyring) is unavailable and plaintext storage is disabled. "
            "Start a Secret Service daemon or explicitly set CUPRUM_ALLOW_ENCRYPTED_FILE_FALLBACK=1 for AES-256-GCM local encryption."
        )


def save_pending_pkce_state(
    state: str,
    payload: dict[str, Any],
    *,
    environment: str = "prod",
    state_dir: Path | None = None,
    ttl_seconds: int = 600,
) -> Path:
    """Stores pending PKCE verifier encrypted at rest with strict 0o600 permissions (never plaintext)."""
    from cryptography.hazmat.primitives import hashes
    from cryptography.hazmat.primitives.ciphers.aead import AESGCM
    from cryptography.hazmat.primitives.kdf.pbkdf2 import PBKDF2HMAC

    safe_state = "".join(ch for ch in state if ch.isalnum() or ch in "-_")
    base = state_dir or (
        Path(os.environ.get("XDG_STATE_HOME", str(Path.home() / ".local" / "state"))) / "cuprum" / "pkce"
    )
    target = base / f"{environment}_{safe_state}.pkce.enc"
    os_uid = current_os_user_id()
    salt = secrets.token_bytes(16)
    nonce = secrets.token_bytes(12)
    key = PBKDF2HMAC(algorithm=hashes.SHA256(), length=32, salt=salt, iterations=100_000).derive(
        f"cuprum-pkce|{os_uid}|{environment}|{safe_state}".encode("utf-8")
    )
    record = json.dumps({**payload, "expires_at": time.time() + ttl_seconds}).encode("utf-8")
    ct = AESGCM(key).encrypt(nonce, record, safe_state.encode("utf-8"))
    env_bytes = json.dumps(
        {
            "v": 1,
            "salt_b64": base64.b64encode(salt).decode("ascii"),
            "nonce_b64": base64.b64encode(nonce).decode("ascii"),
            "ct_b64": base64.b64encode(ct).decode("ascii"),
        }
    ).encode("utf-8")
    _atomic_write_restricted_bytes(target, env_bytes)
    return target


def pop_pending_pkce_state(
    state: str,
    *,
    environment: str = "prod",
    state_dir: Path | None = None,
) -> dict[str, Any]:
    from cryptography.hazmat.primitives import hashes
    from cryptography.hazmat.primitives.ciphers.aead import AESGCM
    from cryptography.hazmat.primitives.kdf.pbkdf2 import PBKDF2HMAC

    safe_state = "".join(ch for ch in state if ch.isalnum() or ch in "-_")
    base = state_dir or (
        Path(os.environ.get("XDG_STATE_HOME", str(Path.home() / ".local" / "state"))) / "cuprum" / "pkce"
    )
    target = base / f"{environment}_{safe_state}.pkce.enc"
    if not target.exists():
        raise OAuthStateMismatchError("Pending PKCE state not found or already consumed.")
    try:
        env = json.loads(target.read_text(encoding="utf-8"))
        salt = base64.b64decode(env["salt_b64"])
        nonce = base64.b64decode(env["nonce_b64"])
        ct = base64.b64decode(env["ct_b64"])
        os_uid = current_os_user_id()
        key = PBKDF2HMAC(algorithm=hashes.SHA256(), length=32, salt=salt, iterations=100_000).derive(
            f"cuprum-pkce|{os_uid}|{environment}|{safe_state}".encode("utf-8")
        )
        plain = json.loads(AESGCM(key).decrypt(nonce, ct, safe_state.encode("utf-8")).decode("utf-8"))
    finally:
        target.unlink(missing_ok=True)
    if float(plain.get("expires_at", 0.0)) < time.time():
        raise OAuthStateMismatchError("Pending PKCE state expired.")
    return plain
