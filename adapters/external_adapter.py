"""Versioned JSON External API Adapter invoked exclusively by Rust core.

Permitted scope ONLY:
  - google_oauth: OAuth2 PKCE browser flow, refresh, revocation, safe account status
  - google_drive: Google Drive API v3 folder validation, initialization, listing, bidirectional diff
  - google_colab: Official Google Colab CLI discovery, session lifecycle, transfer, execution

Prohibited: local OS diagnostics, package installation, Podman/Buildah, local SQLite,
local tool registry, workload estimation, job scheduling, or local CLI commands.
"""

from __future__ import annotations

import json
import os
import sys
from pathlib import Path
from typing import Any

REPO_ROOT = Path(__file__).resolve().parents[1]
PY_IFACE = REPO_ROOT / "interfaces" / "python"
if str(PY_IFACE) not in sys.path:
    sys.path.insert(0, str(PY_IFACE))
DRIVE_DIR = REPO_ROOT / "adapters" / "google-drive"
COLAB_DIR = REPO_ROOT / "adapters" / "google-colab"
for _p in (str(DRIVE_DIR), str(COLAB_DIR)):
    if _p not in sys.path:
        sys.path.insert(0, _p)

from dataclasses import asdict
from datetime import datetime, timezone
import hashlib
from colab_cli_adapter import (  # noqa: E402
    ColabAdapterError,
    ColabAuthenticationError,
    GoogleColabCliAdapter,
    UnsupportedColabCapabilityError,
)
from cuprum_api.authentication import (  # noqa: E402
    DEFAULT_AUTH_SCOPES,
    DRIVE_FILE_SCOPE,
    DRIVE_FULL_SCOPE,
    AuthenticationError,
    CredentialStore,
    LoopbackOAuthFlow,
    OAuth2ClientConfig,
    OAuthTokenBundle,
    PickerSelectionGrant,
    ScopeAuthorizationError,
    TokenExpiredError,
    authorize_folder_via_picker,
    build_platform_credential_store,
    current_os_user_id,
    generate_pkce_challenge,
    pop_pending_pkce_state,
    redact_sensitive_text,
    save_pending_pkce_state,
    validate_explicit_account_identifier,
)
from cuprum_api.colab_adapter import ColabAdapter  # noqa: E402
from cuprum_api.drive_adapter import (  # noqa: E402
    DriveAccessDeniedError,
    DriveAdapter,
    DriveFolderNotFoundError,
    DriveInsufficientPermissionsError,
    DriveSyncConflictError,
    SyncMappingRecord,
    TransientDriveError,
)
from google_drive_v3 import GoogleDriveV3Backend, LocalGooglePickerFlow  # noqa: E402

PROTOCOL_VERSION = "1.0"

PERMITTED_OPERATIONS: dict[str, set[str]] = {
    "google_oauth": {"build_auth_url", "authenticate", "refresh", "revoke", "account_status"},
    "google_drive": {
        "open_picker",
        "validate_folder",
        "initialize_folder",
        "ensure_cuprum_folder",
        "sync_bidirectional",
        "list_files",
        "upload_admin_config",
        "download_admin_config",
    },
    "google_colab": {
        "detect_cli",
        "discover_capabilities",
        "authenticate",
        "list_sessions",
        "create_session",
        "ensure_workspace",
        "upload_file",
        "download_file",
        "execute_script",
        "execute_notebook",
        "list_remote_files",
        "get_job_logs",
        "stop_session",
    },
}


def _default_credential_store(environment: str = "prod") -> CredentialStore:
    return build_platform_credential_store(environment=environment)


def _assert_workspace_path_contained(candidate: Path, *, allow_missing: bool = False) -> Path:
    ws_env = os.environ.get("CUPRUM_WORKSPACE_ROOT") or os.environ.get("CUPRUM_HOME")
    allowed_roots = [REPO_ROOT.resolve()]
    if ws_env:
        allowed_roots.append(Path(ws_env).resolve())
    resolved = candidate.resolve(strict=not allow_missing)
    if not any(resolved == root or root in resolved.parents for root in allowed_roots):
        raise PermissionError(f"Path `{candidate}` escapes allowed Cuprum workspace roots.")
    return resolved


def _resolve_account_key(payload: dict[str, Any], *, required: bool = True) -> str:
    raw = str(
        payload.get("account_sub")
        or payload.get("provider_sub")
        or payload.get("account_email")
        or ""
    ).strip()
    if not raw:
        if required:
            raise AuthenticationError(
                "Explicit account identifier (`account_sub` or verified `account_email`) is required."
            )
        return ""
    return validate_explicit_account_identifier(raw)


def _load_account_token(store: CredentialStore, payload: dict[str, Any]):
    candidates = [
        str(payload[k]).strip()
        for k in ("account_sub", "provider_sub", "account_email")
        if payload.get(k)
    ]
    for cand in candidates:
        validate_explicit_account_identifier(cand)
        tok = store.load_token(cand)
        if tok is not None:
            return cand, tok
    return (candidates[0] if candidates else ""), None


def _account_config_path(ws_dir: Path, account_key: str) -> Path:
    sub_hash = hashlib.sha256(account_key.strip().lower().encode("utf-8")).hexdigest()[:16]
    # Avoid double `metadata/metadata` when ws_dir already ends in `metadata`
    meta_dir = ws_dir if ws_dir.name == "metadata" else (ws_dir / "metadata")
    return meta_dir / "drive" / f"drive_{sub_hash}.yaml"


def _epoch_to_iso(epoch: float | None) -> str | None:
    if epoch is None:
        return None
    return datetime.fromtimestamp(epoch, tz=timezone.utc).isoformat()


def _query_adc_tokeninfo_scopes(access_token: str) -> tuple[str, ...]:
    import urllib.error
    import urllib.parse
    import urllib.request

    req = urllib.request.Request(
        "https://oauth2.googleapis.com/tokeninfo",
        data=urllib.parse.urlencode({"access_token": access_token}).encode("utf-8"),
        headers={"Content-Type": "application/x-www-form-urlencoded"},
        method="POST",
    )
    try:
        with urllib.request.urlopen(req, timeout=10.0) as resp:
            info = json.loads(resp.read().decode("utf-8"))
    except (urllib.error.URLError, TimeoutError, json.JSONDecodeError, OSError) as exc:
        raise AuthenticationError(
            redact_sensitive_text(f"Failed verifying Google Cloud ADC token scopes: {exc}")
        ) from exc
    raw_scope = str(info.get("scope") or "").strip()
    return tuple(s for s in raw_scope.split() if s)


def _load_google_adc_token_bundle(
    expected_account: str,
    *,
    environment: str = "prod",
    scopes: list[str] | None = None,
    require_drive_scope: bool = False,
) -> tuple[dict[str, Any], OAuthTokenBundle]:
    import urllib.error
    import urllib.request

    try:
        import google.auth  # type: ignore[import-untyped]
        from google.auth.exceptions import GoogleAuthError  # type: ignore[import-untyped]
        from google.auth.transport.requests import Request  # type: ignore[import-untyped]
    except ImportError as exc:
        raise AuthenticationError(
            "google-auth library is unavailable for verifying Google Cloud ADC credentials."
        ) from exc

    try:
        creds, _ = google.auth.default(scopes=scopes)
        creds.refresh(Request())
        req = urllib.request.Request(
            "https://www.googleapis.com/oauth2/v3/userinfo",
            headers={"Authorization": f"Bearer {creds.token}"},
        )
        with urllib.request.urlopen(req, timeout=10.0) as resp:
            info = json.loads(resp.read().decode("utf-8"))
    except (GoogleAuthError, urllib.error.URLError, TimeoutError, json.JSONDecodeError, OSError) as exc:
        raise AuthenticationError(
            redact_sensitive_text(f"Failed verifying Google Cloud ADC userinfo: {exc}")
        ) from exc

    verified_email = str(info.get("email") or "").strip()
    sub = str(info.get("sub") or "").strip()
    email_verified = bool(info.get("email_verified", False))
    if not verified_email or not sub or not email_verified:
        raise AuthenticationError(
            "Google Cloud ADC credentials did not return a verified email and subject identity."
        )

    expected_clean = expected_account.strip()
    if expected_clean:
        if "@" in expected_clean:
            if verified_email.lower() != expected_clean.lower():
                raise AuthenticationError(
                    f"Google Cloud ADC credentials belong to `{verified_email}`, not `{expected_clean}`."
                )
        elif sub != expected_clean:
            raise AuthenticationError(
                f"Google Cloud ADC subject identity mismatch for `{expected_clean}`."
            )

    granted_scopes = _query_adc_tokeninfo_scopes(str(creds.token))
    if require_drive_scope and not (
        DRIVE_FULL_SCOPE in granted_scopes or DRIVE_FILE_SCOPE in granted_scopes
    ):
        raise ScopeAuthorizationError(
            "Google Cloud ADC credentials for "
            f"`{verified_email}` do not include Google Drive scope (`drive` or `drive.file`). "
            "Run: gcloud auth application-default login "
            "--scopes=openid,https://www.googleapis.com/auth/cloud-platform,"
            "https://www.googleapis.com/auth/userinfo.email,"
            "https://www.googleapis.com/auth/colaboratory,"
            "https://www.googleapis.com/auth/drive"
        )

    expires_at_epoch: float | None = None
    expiry = getattr(creds, "expiry", None)
    if expiry is not None:
        dt = expiry if expiry.tzinfo is not None else expiry.replace(tzinfo=timezone.utc)
        expires_at_epoch = dt.timestamp()

    effective_scopes = granted_scopes or tuple(scopes or ())
    bundle = OAuthTokenBundle(
        access_token=str(creds.token),
        refresh_token=None,
        scopes=effective_scopes,
        expires_at_epoch=expires_at_epoch,
        account_email=verified_email,
        display_name=info.get("name"),
        environment=environment,
        provider_sub=sub,
        email_verified=True,
        os_user_id=current_os_user_id(),
    )
    meta = {
        "account_email": verified_email,
        "provider_sub": sub,
        "email_verified": True,
        "display_name": info.get("name"),
        "credential_store_backend": "gcloud_adc",
        "scopes": list(effective_scopes),
        "has_refresh_token": bool(getattr(creds, "refresh_token", None)),
        "expires_at": _epoch_to_iso(expires_at_epoch),
        "summary": bundle.to_safe_summary(),
    }
    return meta, bundle


def _verify_google_adc_identity(expected_account: str) -> dict[str, Any]:
    scopes = [
        "openid",
        "https://www.googleapis.com/auth/cloud-platform",
        "https://www.googleapis.com/auth/userinfo.email",
        "https://www.googleapis.com/auth/colaboratory",
    ]
    meta, _ = _load_google_adc_token_bundle(
        expected_account,
        scopes=scopes,
        require_drive_scope=False,
    )
    return {
        "account_email": meta["account_email"],
        "provider_sub": meta["provider_sub"],
        "email_verified": True,
        "display_name": meta.get("display_name"),
        "credential_store_backend": "gcloud_adc",
        "scopes": meta["scopes"] or scopes,
    }


class _AdcCredentialStore:
    """Ephemeral ADC-backed CredentialStore that resolves short-lived tokens without duplicating secrets."""

    backend_name = "gcloud_adc"

    def __init__(
        self,
        expected_account: str,
        *,
        environment: str = "prod",
        require_drive_scope: bool = True,
    ) -> None:
        self._expected_account = expected_account
        self._environment = environment
        self._require_drive_scope = require_drive_scope
        self._cached_bundle: OAuthTokenBundle | None = None

    def load_token(self, account: str) -> OAuthTokenBundle | None:
        target = (account or self._expected_account).strip()
        validate_explicit_account_identifier(target)
        if self._cached_bundle is not None:
            matches = (
                (self._cached_bundle.provider_sub and target == self._cached_bundle.provider_sub)
                or (
                    self._cached_bundle.account_email
                    and target.lower() == self._cached_bundle.account_email.lower()
                )
            )
            if not matches:
                raise AuthenticationError(
                    f"Cross-account ADC credential access denied for `{target}`."
                )
            if not self._cached_bundle.is_expired():
                return self._cached_bundle
        _, bundle = _load_google_adc_token_bundle(
            target,
            environment=self._environment,
            require_drive_scope=self._require_drive_scope,
        )
        self._cached_bundle = bundle
        return bundle

    def save_token(self, account: str, token: OAuthTokenBundle) -> None:
        # Keep ADC bearer tokens strictly ephemeral in memory; gcloud manages the local ADC file.
        self._cached_bundle = token

    def delete_token(self, account: str) -> bool:
        self._cached_bundle = None
        return True


def _error_response(
    request_id: str,
    code: str,
    message: str,
    *,
    retryable: bool = False,
) -> dict[str, Any]:
    return {
        "protocol_version": PROTOCOL_VERSION,
        "request_id": request_id,
        "status": "error",
        "data": {},
        "error": {
            "code": code,
            "message": redact_sensitive_text(message),
            "retryable": retryable,
        },
    }


def handle_adapter_request(req: dict[str, Any]) -> dict[str, Any]:
    request_id = str(req.get("request_id", ""))
    if req.get("protocol_version") != PROTOCOL_VERSION:
        return _error_response(
            request_id,
            "PROTOCOL_VERSION_MISMATCH",
            f"Expected protocol_version {PROTOCOL_VERSION!r}, got {req.get('protocol_version')!r}",
        )

    service = str(req.get("service", ""))
    operation = str(req.get("operation", ""))
    payload = req.get("payload") or {}

    if service not in PERMITTED_OPERATIONS or operation not in PERMITTED_OPERATIONS[service]:
        return _error_response(
            request_id,
            "OPERATION_OUTSIDE_ADAPTER_BOUNDARY",
            f"Operation `{service}.{operation}` is not permitted in Python external adapter.",
        )

    env_name = str(payload.get("environment") or os.environ.get("CUPRUM_ENV") or "prod").strip().lower()

    try:
        os_user = current_os_user_id()
        if service == "google_oauth":
            store = _default_credential_store(environment=env_name)
            backend_name = getattr(store, "backend_name", "secure_store")
            auth_mode = str(payload.get("auth_mode") or "").strip().lower() or "oauth2"
            if auth_mode not in {"oauth2", "adc"}:
                raise AuthenticationError(
                    f"Unsupported `auth_mode` `{auth_mode}` for Google OAuth (expected 'oauth2' or 'adc')."
                )
            if operation == "account_status":
                account_key = _resolve_account_key(payload, required=True)
                _, tok = _load_account_token(store, payload)
                if tok is None and auth_mode == "adc":
                    meta, tok = _load_google_adc_token_bundle(
                        account_key,
                        environment=env_name,
                        require_drive_scope=False,
                    )
                    backend_name = meta["credential_store_backend"]
                return {
                    "protocol_version": PROTOCOL_VERSION,
                    "request_id": request_id,
                    "status": "success",
                    "data": {
                        "authenticated": tok is not None,
                        "auth_mode": auth_mode,
                        "os_user_id": os_user,
                        "provider_sub": tok.provider_sub if tok else None,
                        "account_email": (tok.account_email if tok else None),
                        "email_verified": tok.email_verified if tok else False,
                        "credential_store_backend": backend_name,
                        "summary": tok.to_safe_summary() if tok else None,
                    },
                }

            if auth_mode == "adc":
                if operation == "build_auth_url" or (
                    operation == "authenticate" and payload.get("print_url_only")
                ):
                    raise AuthenticationError(
                        "`--print-url-only` / `build_auth_url` applies only to PKCE `oauth2` mode; "
                        "for `adc` mode run `gcloud auth application-default login`."
                    )
                if operation == "authenticate":
                    account_key = _resolve_account_key(payload, required=True)
                    meta, _ = _load_google_adc_token_bundle(
                        account_key,
                        environment=env_name,
                        require_drive_scope=True,
                    )
                    return {
                        "protocol_version": PROTOCOL_VERSION,
                        "request_id": request_id,
                        "status": "success",
                        "data": {
                            "authenticated": True,
                            "auth_mode": "adc",
                            "environment": env_name,
                            "os_user_id": os_user,
                            **meta,
                        },
                    }
                if operation == "refresh":
                    account_key = _resolve_account_key(payload, required=True)
                    meta, _ = _load_google_adc_token_bundle(
                        account_key,
                        environment=env_name,
                        require_drive_scope=True,
                    )
                    return {
                        "protocol_version": PROTOCOL_VERSION,
                        "request_id": request_id,
                        "status": "success",
                        "data": {
                            "refreshed": True,
                            "auth_mode": "adc",
                            "environment": env_name,
                            "os_user_id": os_user,
                            **meta,
                        },
                    }
                if operation == "revoke":
                    account_key = _resolve_account_key(payload, required=True)
                    matched_key, tok = _load_account_token(store, payload)
                    if tok is not None:
                        store.delete_token(matched_key or account_key)
                    return {
                        "protocol_version": PROTOCOL_VERSION,
                        "request_id": request_id,
                        "status": "success",
                        "data": {
                            "revoked": True,
                            "auth_mode": "adc",
                            "environment": env_name,
                            "os_user_id": os_user,
                            "provider_sub": (tok.provider_sub if tok else payload.get("account_sub")),
                            "account_email": (tok.account_email if tok else None)
                            or payload.get("account_email")
                            or account_key,
                            "note": "Cleared Cuprum ADC binding. Run `gcloud auth application-default revoke` to revoke host gcloud ADC tokens.",
                        },
                    }

            cfg = OAuth2ClientConfig.from_env(environment=env_name)
            flow = LoopbackOAuthFlow(cfg)
            if operation == "build_auth_url" or (operation == "authenticate" and payload.get("print_url_only")):
                pkce = generate_pkce_challenge()
                redirect_uri = str(payload.get("redirect_uri") or "http://127.0.0.1:0/callback")
                login_hint = str(payload.get("account_email") or "").strip() or None
                auth_url = flow.build_authorization_url(
                    redirect_uri=redirect_uri,
                    pkce=pkce,
                    scopes=DEFAULT_AUTH_SCOPES,
                    login_hint=login_hint,
                )
                save_pending_pkce_state(
                    pkce.state,
                    {"code_verifier": pkce.code_verifier, "redirect_uri": redirect_uri},
                    environment=env_name,
                )
                return {
                    "protocol_version": PROTOCOL_VERSION,
                    "request_id": request_id,
                    "status": "success",
                    "data": {
                        "environment": env_name,
                        "os_user_id": os_user,
                        "client_id": cfg.client_id,
                        "auth_url": auth_url,
                        "state": pkce.state,
                        "scopes": list(DEFAULT_AUTH_SCOPES),
                        "scope": "https://www.googleapis.com/auth/drive.file",
                    },
                }
            if operation == "authenticate":
                login_hint = str(payload.get("account_email") or "").strip() or None
                token = flow.run_local_browser_flow(
                    open_browser=bool(payload.get("open_browser", True)),
                    login_hint=login_hint,
                    require_verified_oidc=True,
                )
                primary_key = token.provider_sub or token.account_email
                if not primary_key:
                    raise AuthenticationError(
                        "OIDC authentication completed without verified `sub` or `account_email`."
                    )
                store.save_token(primary_key, token)
                if token.account_email and token.account_email != primary_key:
                    store.save_token(token.account_email, token)
                return {
                    "protocol_version": PROTOCOL_VERSION,
                    "request_id": request_id,
                    "status": "success",
                    "data": {
                        "authenticated": True,
                        "environment": env_name,
                        "os_user_id": token.os_user_id or os_user,
                        "provider_sub": token.provider_sub,
                        "account_email": token.account_email,
                        "email_verified": token.email_verified,
                        "display_name": token.display_name,
                        "scopes": list(token.scopes),
                        "has_refresh_token": bool(token.refresh_token),
                        "expires_at": _epoch_to_iso(token.expires_at_epoch),
                        "credential_store_backend": backend_name,
                        "summary": token.to_safe_summary(),
                    },
                }
            if operation == "refresh":
                account_key = _resolve_account_key(payload, required=True)
                matched_key, tok = _load_account_token(store, payload)
                if tok is None or not tok.refresh_token:
                    return _error_response(request_id, "OAUTH_NO_REFRESH_TOKEN", "No stored refresh token.")
                if payload.get("account_sub") and tok.provider_sub and payload["account_sub"] != tok.provider_sub:
                    raise AuthenticationError("Cross-account refresh mismatch (`account_sub` differs).")
                refreshed = flow.refresh_access_token(tok)
                canonical = refreshed.provider_sub or refreshed.account_email or matched_key or account_key
                store.save_token(canonical, refreshed)
                if refreshed.account_email and refreshed.account_email != canonical:
                    store.save_token(refreshed.account_email, refreshed)
                return {
                    "protocol_version": PROTOCOL_VERSION,
                    "request_id": request_id,
                    "status": "success",
                    "data": {
                        "refreshed": True,
                        "environment": env_name,
                        "os_user_id": refreshed.os_user_id or os_user,
                        "provider_sub": refreshed.provider_sub,
                        "account_email": refreshed.account_email or account_key,
                        "email_verified": refreshed.email_verified,
                        "scopes": list(refreshed.scopes),
                        "has_refresh_token": bool(refreshed.refresh_token),
                        "expires_at": _epoch_to_iso(refreshed.expires_at_epoch),
                        "credential_store_backend": backend_name,
                        "summary": refreshed.to_safe_summary(),
                    },
                }
            if operation == "revoke":
                account_key = _resolve_account_key(payload, required=True)
                matched_key, tok = _load_account_token(store, payload)
                revoked = False
                if tok is not None:
                    revoked = flow.revoke_and_logout(store, matched_key or account_key)
                if tok and tok.account_email and tok.account_email != matched_key:
                    store.delete_token(tok.account_email)
                if tok and tok.provider_sub and tok.provider_sub != matched_key:
                    store.delete_token(tok.provider_sub)
                return {
                    "protocol_version": PROTOCOL_VERSION,
                    "request_id": request_id,
                    "status": "success",
                    "data": {
                        "revoked": revoked,
                        "environment": env_name,
                        "os_user_id": os_user,
                        "provider_sub": tok.provider_sub if tok else payload.get("account_sub"),
                        "account_email": (tok.account_email if tok else None) or payload.get("account_email") or account_key,
                    },
                }

        if service == "google_drive":
            auth_mode = str(payload.get("auth_mode") or "").strip().lower() or "oauth2"
            if auth_mode not in {"oauth2", "adc"}:
                raise AuthenticationError(
                    f"Unsupported `auth_mode` `{auth_mode}` for Google Drive (expected 'oauth2' or 'adc')."
                )
            store: Any = _default_credential_store(environment=env_name)
            account_key = _resolve_account_key(payload, required=True)
            flow = None
            if auth_mode == "adc":
                store = _AdcCredentialStore(
                    account_key,
                    environment=env_name,
                    require_drive_scope=True,
                )
                tok = store.load_token(account_key)
                effective_profile = (tok.provider_sub or tok.account_email or account_key) if tok else account_key
                cfg = None
            else:
                matched_key, tok = _load_account_token(store, payload)
                effective_profile = matched_key or account_key
                try:
                    cfg = OAuth2ClientConfig.from_env(environment=env_name)
                    flow = LoopbackOAuthFlow(cfg)
                except AuthenticationError:
                    cfg = None

            if operation == "open_picker":
                if tok is None:
                    raise AuthenticationError("Authenticate with `cuprum auth login` before opening Google Picker.")
                if auth_mode == "adc":
                    raise AuthenticationError(
                        "Google Picker requires browser OAuth2 with a verified GCP Client ID and Picker API key. "
                        "In `adc` mode, authorize your Drive folder directly with "
                        "`cuprum drive connect <folder_url> --account <email>` or "
                        "`cuprum drive initialize <folder_url> --account <email>`."
                    )
                if tok.is_expired():
                    if flow is None or not tok.refresh_token:
                        raise TokenExpiredError("Access token expired before opening Google Picker.")
                    tok = flow.refresh_access_token(tok)
                    store.save_token(effective_profile, tok)
                if cfg is None:
                    cfg = OAuth2ClientConfig.from_env(environment=env_name)
                picker = LocalGooglePickerFlow(
                    app_id=cfg.project_number,
                    developer_key=cfg.picker_api_key,
                )
                selection = picker.run_picker(
                    tok,
                    open_browser=bool(payload.get("open_browser", True)),
                )
                updated_tok = authorize_folder_via_picker(
                    tok,
                    PickerSelectionGrant(
                        folder_id=selection["folder_id"],
                        granted_by_picker=True,
                    ),
                )
                store.save_token(effective_profile, updated_tok)
                if updated_tok.account_email and updated_tok.account_email != effective_profile:
                    store.save_token(updated_tok.account_email, updated_tok)
                return {
                    "protocol_version": PROTOCOL_VERSION,
                    "request_id": request_id,
                    "status": "success",
                    "data": {
                        "environment": env_name,
                        "os_user_id": os_user,
                        "provider_sub": updated_tok.provider_sub,
                        "account_email": updated_tok.account_email or payload.get("account_email") or account_key,
                        "selection_method": "picker",
                        "folder_id": selection["folder_id"],
                        "folder_name": selection["folder_name"],
                        "folder_url": selection["folder_url"],
                    },
                }

            backend = GoogleDriveV3Backend()
            ws_dir = Path(os.environ.get("CUPRUM_WORKSPACE_ROOT") or REPO_ROOT)
            raw_cfg = payload.get("config_path")
            drive_cfg = (
                _assert_workspace_path_contained(Path(str(raw_cfg)), allow_missing=True)
                if raw_cfg
                else _account_config_path(ws_dir, tok.provider_sub or account_key if tok else account_key)
            )
            adapter = DriveAdapter(
                backend=backend,
                credential_store=store,
                config_path=drive_cfg,
                profile=effective_profile,
                oauth_flow=flow,
                initial_entries=[
                    SyncMappingRecord(
                        logical_path=str(e["logical_path"]),
                        drive_file_id=e.get("drive_file_id"),
                        parent_folder_id=e.get("parent_folder_id"),
                        local_sha256=e.get("local_sha256"),
                        remote_sha256=e.get("remote_sha256"),
                        local_mtime=e.get("local_mtime"),
                        remote_mtime=e.get("remote_mtime"),
                        last_sync_at=e.get("last_sync_at"),
                        sync_status=str(e.get("sync_status") or "in_sync"),
                        file_version=str(e.get("file_version") or "1.0.0"),
                    )
                    for e in (payload.get("prior_sync_entries") or [])
                    if isinstance(e, dict) and e.get("logical_path")
                ],
            )
            if payload.get("folder_url") and operation == "sync_bidirectional":
                adapter.connect_folder(
                    str(payload["folder_url"]),
                    verify_write=False,
                    require_picker_grant=not bool(payload.get("allow_public_link", False)),
                    allow_public_link=bool(payload.get("allow_public_link", False)),
                )
            elif payload.get("folder_id") and operation == "sync_bidirectional" and adapter._folder_config is None:
                adapter.connect_folder(
                    f"https://drive.google.com/drive/folders/{payload['folder_id']}",
                    verify_write=False,
                    require_picker_grant=not bool(payload.get("allow_public_link", False)),
                    allow_public_link=bool(payload.get("allow_public_link", False)),
                )
            if operation == "list_files":
                fid = str(payload.get("folder_id", ""))
                files = adapter.list_files(fid)
                return {
                    "protocol_version": PROTOCOL_VERSION,
                    "request_id": request_id,
                    "status": "success",
                    "data": {
                        "files": [
                            {
                                "file_id": f.file_id,
                                "name": f.name,
                                "sha256": f.sha256,
                                "version": f.version,
                                "parent_id": f.parent_id,
                                "modified_time": f.modified_time,
                            }
                            for f in files
                        ]
                    },
                }
            if operation == "validate_folder":
                url = str(payload.get("folder_url", ""))
                res = adapter.connect_folder(
                    url,
                    require_picker_grant=not bool(payload.get("allow_public_link", False)),
                    allow_public_link=bool(payload.get("allow_public_link", False)),
                    sync_projects=bool(payload.get("sync_projects", False)),
                    sync_results=bool(payload.get("sync_results", False)),
                )
                return {
                    "protocol_version": PROTOCOL_VERSION,
                    "request_id": request_id,
                    "status": "success",
                    "data": {
                        "connected": res.connected,
                        "environment": env_name,
                        "os_user_id": os_user,
                        "provider_sub": tok.provider_sub if tok else res.config.provider_sub,
                        "account_email": (tok.account_email if tok else None) or res.config.account_email or account_key,
                        "folder_id": res.config.folder_id,
                        "folder_name": res.config.folder_name,
                        "folder_url": res.config.folder_url,
                        "cuprum_root_id": res.config.cuprum_root_id,
                        "subfolders": res.config.subfolders,
                        "can_read": res.permissions.can_read if hasattr(res, "permissions") else res.config.capabilities.can_read,
                        "can_create": res.permissions.can_create if hasattr(res, "permissions") else res.config.capabilities.can_create,
                        "can_update": res.permissions.can_update if hasattr(res, "permissions") else res.config.capabilities.can_update,
                        "can_delete": res.permissions.can_delete if hasattr(res, "permissions") else res.config.capabilities.can_delete,
                        "trashed": False,
                        "message": res.message,
                        "security_warnings": res.security_warnings,
                        "config": res.config.to_safe_yaml_dict(),
                    },
                }
            if operation == "initialize_folder":
                url = str(payload.get("folder_url", ""))
                res = adapter.connect_folder(
                    url,
                    verify_write=bool(payload.get("verify_write", True)),
                    require_picker_grant=not bool(payload.get("allow_public_link", False)),
                    allow_public_link=bool(payload.get("allow_public_link", False)),
                    sync_projects=bool(payload.get("sync_projects", False)),
                    sync_results=bool(payload.get("sync_results", False)),
                )
                return {
                    "protocol_version": PROTOCOL_VERSION,
                    "request_id": request_id,
                    "status": "success",
                    "data": {
                        "environment": env_name,
                        "os_user_id": os_user,
                        "provider_sub": tok.provider_sub if tok else res.config.provider_sub,
                        "account_email": (tok.account_email if tok else None) or res.config.account_email or account_key,
                        "folder_id": res.config.folder_id,
                        "cuprum_root_id": res.config.cuprum_root_id,
                        "subfolders": res.config.subfolders,
                        "sync_projects": res.config.sync_projects,
                        "sync_results": res.config.sync_results,
                        "initialized_subfolders": res.initialized_subfolders,
                        "config": res.config.to_safe_yaml_dict(),
                    },
                }
            if operation == "ensure_cuprum_folder":
                folder_name = str(payload.get("folder_name") or "CUPRUM")
                res = adapter.ensure_cuprum_workspace(
                    folder_name=folder_name,
                    verify_write=bool(payload.get("verify_write", True)),
                    sync_projects=bool(payload.get("sync_projects", False)),
                    sync_results=bool(payload.get("sync_results", False)),
                )
                return {
                    "protocol_version": PROTOCOL_VERSION,
                    "request_id": request_id,
                    "status": "success",
                    "data": {
                        "connected": res.connected,
                        "selection_method": "app_created",
                        "environment": env_name,
                        "os_user_id": os_user,
                        "provider_sub": tok.provider_sub if tok else res.config.provider_sub,
                        "account_email": (tok.account_email if tok else None) or res.config.account_email or account_key,
                        "folder_id": res.config.folder_id,
                        "folder_name": res.config.folder_name,
                        "folder_url": res.config.folder_url,
                        "cuprum_root_id": res.config.cuprum_root_id,
                        "subfolders": res.config.subfolders,
                        "can_read": res.config.capabilities.can_read,
                        "can_create": res.config.capabilities.can_create,
                        "can_update": res.config.capabilities.can_update,
                        "can_delete": res.config.capabilities.can_delete,
                        "trashed": False,
                        "initialized_subfolders": res.initialized_subfolders,
                        "message": res.message,
                        "config": res.config.to_safe_yaml_dict(),
                    },
                }
            if operation == "upload_admin_config":
                fid = str(payload.get("folder_id", ""))
                admin_payload = payload.get("admin_config")
                if admin_payload is None and payload.get("admin_config_json") is not None:
                    admin_payload = payload.get("admin_config_json")
                if admin_payload is None:
                    raise ValueError("Missing `admin_config` or `admin_config_json` payload.")
                res = adapter.upload_admin_config(
                    admin_payload,
                    folder_id=fid,
                    existing_file_id=payload.get("existing_file_id"),
                )
                return {
                    "protocol_version": PROTOCOL_VERSION,
                    "request_id": request_id,
                    "status": "success",
                    "data": {
                        "environment": env_name,
                        "os_user_id": os_user,
                        "provider_sub": tok.provider_sub if tok else None,
                        "account_email": (tok.account_email if tok else None) or account_key,
                        **res,
                    },
                }
            if operation == "download_admin_config":
                fid = str(payload.get("folder_id", ""))
                res = adapter.download_admin_config(
                    folder_id=fid,
                    file_id=payload.get("file_id"),
                )
                return {
                    "protocol_version": PROTOCOL_VERSION,
                    "request_id": request_id,
                    "status": "success",
                    "data": {
                        "environment": env_name,
                        "os_user_id": os_user,
                        "provider_sub": tok.provider_sub if tok else None,
                        "account_email": (tok.account_email if tok else None) or account_key,
                        **res,
                    },
                }
            if operation == "sync_bidirectional":
                local_path = _assert_workspace_path_contained(Path(str(payload.get("local_path", ""))))
                sub = str(payload.get("target_subfolder", "registry"))
                res = adapter.sync_bidirectional(local_path, target_subfolder=sub)
                return {
                    "protocol_version": PROTOCOL_VERSION,
                    "request_id": request_id,
                    "status": "success",
                    "data": {
                        "environment": env_name,
                        "os_user_id": os_user,
                        "provider_sub": tok.provider_sub if tok else None,
                        "account_email": (tok.account_email if tok else None) or account_key,
                        "folder_id": adapter._folder_config.folder_id if adapter._folder_config else None,
                        "uploaded_count": len(res.get("uploaded", [])),
                        "downloaded_count": len(res.get("downloaded", [])),
                        "conflicts": res.get("conflicts", []),
                        "sync_entries": adapter.export_sync_entries(),
                    },
                }

        if service == "google_colab":
            acct_key = _resolve_account_key(
                payload,
                required=operation not in {"detect_cli", "discover_capabilities"},
            )
            requested_mode = str(payload.get("auth_mode") or "").strip() or None
            cli = GoogleColabCliAdapter(
                account_id=acct_key or None,
                auth_mode=requested_mode if requested_mode in {"oauth2", "adc"} else None,
            )
            if operation == "detect_cli":
                detected = cli.detect_cli()
                return {
                    "protocol_version": PROTOCOL_VERSION,
                    "request_id": request_id,
                    "status": "success",
                    "data": {
                        "detected": detected is not None,
                        "cli_path": detected,
                        "version": ".".join(map(str, cli.get_cli_version())) if detected else None,
                    },
                }
            if operation == "discover_capabilities":
                detected = cli.detect_cli()
                caps = sorted(cli.discover_capabilities()) if detected else []
                return {
                    "protocol_version": PROTOCOL_VERSION,
                    "request_id": request_id,
                    "status": "success",
                    "data": {
                        "cli_available": detected is not None,
                        "subcommands": caps,
                        "cpu_available": detected is not None,
                        "gpu_available": None,
                        "tpu_available": None,
                        "note": "Real capabilities discovered via GoogleColabCliAdapter; GPU/TPU requires runtime session query.",
                    },
                }
            if operation == "authenticate":
                auth_mode = str(payload.get("auth_mode") or "oauth2")
                cfg_raw = payload.get("client_oauth_config")
                cfg_path = _assert_workspace_path_contained(Path(str(cfg_raw))) if cfg_raw else None
                ok = cli.authenticate(
                    session=payload.get("session_id"),
                    auth_mode=auth_mode,
                    client_oauth_config=cfg_path,
                )
                extra: dict[str, Any] = {"authenticated": ok, "auth_mode": auth_mode}
                if ok and auth_mode == "adc":
                    verified = _verify_google_adc_identity(acct_key)
                    extra.update(verified)
                    if verified.get("provider_sub"):
                        GoogleColabCliAdapter(account_id=verified["provider_sub"])._persist_auth_mode(
                            auth_mode
                        )
                return {
                    "protocol_version": PROTOCOL_VERSION,
                    "request_id": request_id,
                    "status": "success",
                    "data": extra,
                }
            if operation == "list_sessions":
                return {
                    "protocol_version": PROTOCOL_VERSION,
                    "request_id": request_id,
                    "status": "success",
                    "data": {"sessions": [asdict(s) for s in cli.list_sessions()]},
                }
            if operation == "create_session":
                session = cli.create_session(
                    session=payload.get("name"),
                    gpu=payload.get("gpu"),
                    tpu=payload.get("tpu"),
                    high_mem=bool(payload.get("high_mem", False)),
                )
                data_out: dict[str, Any] = {"session": asdict(session)}
                if bool(payload.get("ensure_workspace", True)) and "exec" in cli.discover_capabilities():
                    ws_dir = str(payload.get("workspace_dir") or "/content/CUPRUM")
                    target_sess = None if session.session_name == "default" else session.session_name
                    ws_info = cli.ensure_workspace_folder(ws_dir, session=target_sess)
                    data_out["workspace"] = ws_info
                return {
                    "protocol_version": PROTOCOL_VERSION,
                    "request_id": request_id,
                    "status": "success",
                    "data": data_out,
                }
            if operation == "ensure_workspace":
                ws_dir = str(payload.get("workspace_dir") or "/content/CUPRUM")
                ws_info = cli.ensure_workspace_folder(ws_dir, session=payload.get("session_id"))
                return {
                    "protocol_version": PROTOCOL_VERSION,
                    "request_id": request_id,
                    "status": "success",
                    "data": ws_info,
                }
            if operation == "upload_file":
                local_src = _assert_workspace_path_contained(Path(str(payload.get("local_path", ""))))
                out = cli.upload_file(
                    local_src,
                    str(payload.get("remote_path", "")),
                    session=payload.get("session_id"),
                    user_authorized=bool(payload.get("user_authorized", False)),
                )
                return {"protocol_version": PROTOCOL_VERSION, "request_id": request_id, "status": "success", "data": out}
            if operation == "download_file":
                local_dst = _assert_workspace_path_contained(Path(str(payload.get("local_path", ""))), allow_missing=True)
                out_path = cli.download_file(
                    str(payload.get("remote_path", "")),
                    local_dst,
                    session=payload.get("session_id"),
                )
                return {
                    "protocol_version": PROTOCOL_VERSION,
                    "request_id": request_id,
                    "status": "success",
                    "data": {"local_path": str(out_path)},
                }
            if operation == "execute_script":
                script_src = _assert_workspace_path_contained(Path(str(payload.get("script_path", ""))))
                out = cli.execute_script(
                    script_src,
                    session=payload.get("session_id"),
                    timeout=float(payload.get("timeout_seconds", 300)),
                )
                return {"protocol_version": PROTOCOL_VERSION, "request_id": request_id, "status": "success", "data": asdict(out)}
            if operation == "execute_notebook":
                nb_src = _assert_workspace_path_contained(Path(str(payload.get("notebook_path", ""))))
                out = cli.execute_notebook(
                    nb_src,
                    session=payload.get("session_id"),
                    timeout=float(payload.get("timeout_seconds", 300)),
                )
                return {"protocol_version": PROTOCOL_VERSION, "request_id": request_id, "status": "success", "data": asdict(out)}
            if operation == "list_remote_files":
                files = cli.list_remote_files(
                    str(payload.get("remote_dir") or "/content"),
                    session=payload.get("session_id"),
                )
                return {
                    "protocol_version": PROTOCOL_VERSION,
                    "request_id": request_id,
                    "status": "success",
                    "data": {"files": files},
                }
            if operation == "get_job_logs":
                out_log = _assert_workspace_path_contained(Path(str(payload.get("output_path", ""))), allow_missing=True)
                saved_log = cli.get_job_logs(
                    out_log,
                    session=payload.get("session_id"),
                    lines=payload.get("lines"),
                    log_type=payload.get("log_type"),
                )
                return {
                    "protocol_version": PROTOCOL_VERSION,
                    "request_id": request_id,
                    "status": "success",
                    "data": {"output_path": str(saved_log)},
                }
            if operation == "stop_session":
                cli.stop_session(session=payload.get("session_id"))
                return {
                    "protocol_version": PROTOCOL_VERSION,
                    "request_id": request_id,
                    "status": "success",
                    "data": {"stopped": True, "session": payload.get("session_id")},
                }

    except TransientDriveError as exc:
        return _error_response(request_id, "DRIVE_TRANSIENT_ERROR", str(exc), retryable=True)
    except (DriveAccessDeniedError, DriveInsufficientPermissionsError, DriveFolderNotFoundError) as exc:
        return _error_response(request_id, "DRIVE_PERMISSION_OR_FOLDER_ERROR", str(exc), retryable=False)
    except DriveSyncConflictError as exc:
        return _error_response(request_id, "DRIVE_SYNC_CONFLICT", str(exc), retryable=False)
    except (AuthenticationError, TokenExpiredError, ColabAuthenticationError) as exc:
        return _error_response(request_id, "AUTH_ERROR", str(exc), retryable=False)
    except UnsupportedColabCapabilityError as exc:
        return _error_response(request_id, "UNSUPPORTED_CAPABILITY", str(exc), retryable=False)
    except ColabAdapterError as exc:
        return _error_response(request_id, "COLAB_ERROR", str(exc), retryable=False)
    except Exception as exc:
        return _error_response(request_id, "EXTERNAL_ADAPTER_ERROR", str(exc), retryable=False)

    return _error_response(request_id, "UNKNOWN_OPERATION", f"Unhandled operation `{service}.{operation}`")


def main() -> int:
    raw = sys.stdin.readline()
    if not raw.strip():
        sys.stdout.write(json.dumps(_error_response("", "EMPTY_REQUEST", "Expected JSON line on stdin")) + "\n")
        return 1
    try:
        req = json.loads(raw)
    except json.JSONDecodeError as exc:
        sys.stdout.write(json.dumps(_error_response("", "INVALID_JSON", str(exc))) + "\n")
        return 1
    resp = handle_adapter_request(req)
    sys.stdout.write(json.dumps(resp) + "\n")
    sys.stdout.flush()
    return 0 if resp.get("status") == "success" else 1


if __name__ == "__main__":
    raise SystemExit(main())
