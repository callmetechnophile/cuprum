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
from colab_cli_adapter import (  # noqa: E402
    ColabAdapterError,
    ColabAuthenticationError,
    GoogleColabCliAdapter,
    UnsupportedColabCapabilityError,
)
from cuprum_api.authentication import (  # noqa: E402
    AuthenticationError,
    LoopbackOAuthFlow,
    OAuth2ClientConfig,
    TokenExpiredError,
    WindowsDpapiCredentialStore,
    generate_pkce_challenge,
    redact_sensitive_text,
)
from cuprum_api.colab_adapter import ColabAdapter  # noqa: E402
from cuprum_api.drive_adapter import (  # noqa: E402
    DriveAccessDeniedError,
    DriveAdapter,
    DriveFolderNotFoundError,
    DriveInsufficientPermissionsError,
    DriveSyncConflictError,
    TransientDriveError,
)
from google_drive_v3 import GoogleDriveV3Backend, LocalGooglePickerFlow  # noqa: E402

PROTOCOL_VERSION = "1.0"

PERMITTED_OPERATIONS: dict[str, set[str]] = {
    "google_oauth": {"build_auth_url", "authenticate", "refresh", "revoke", "account_status"},
    "google_drive": {"validate_folder", "initialize_folder", "sync_bidirectional", "list_files"},
    "google_colab": {
        "detect_cli",
        "discover_capabilities",
        "list_sessions",
        "create_session",
        "upload_file",
        "download_file",
        "execute_script",
        "execute_notebook",
        "stop_session",
    },
}


def _default_credential_store(environment: str = "prod") -> WindowsDpapiCredentialStore:
    store_dir = (
        Path(r"D:\Electronics\secrets\tokens")
        if os.name == "nt"
        else Path("/mnt/d/Electronics/secrets/tokens")
    )
    return WindowsDpapiCredentialStore(store_dir, environment=environment, allow_linux_file_fallback=True)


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
        if service == "google_oauth":
            store = _default_credential_store(environment=env_name)
            if operation == "account_status":
                tok = store.load_token("default")
                return {
                    "protocol_version": PROTOCOL_VERSION,
                    "request_id": request_id,
                    "status": "success",
                    "data": {
                        "authenticated": tok is not None,
                        "summary": tok.to_safe_summary() if tok else None,
                    },
                }

            cfg = OAuth2ClientConfig.from_env(environment=env_name)
            flow = LoopbackOAuthFlow(cfg)
            if operation == "build_auth_url" or (operation == "authenticate" and payload.get("print_url_only")):
                pkce = generate_pkce_challenge()
                auth_url = flow.build_authorization_url(redirect_uri="http://127.0.0.1:0/callback", pkce=pkce)
                return {
                    "protocol_version": PROTOCOL_VERSION,
                    "request_id": request_id,
                    "status": "success",
                    "data": {
                        "environment": env_name,
                        "client_id": cfg.client_id,
                        "auth_url": auth_url,
                        "scope": "https://www.googleapis.com/auth/drive.file",
                    },
                }
            if operation == "authenticate":
                token = flow.run_local_browser_flow(open_browser=bool(payload.get("open_browser", True)))
                store.save_token("default", token)
                return {
                    "protocol_version": PROTOCOL_VERSION,
                    "request_id": request_id,
                    "status": "success",
                    "data": {"authenticated": True, "summary": token.to_safe_summary()},
                }
            if operation == "refresh":
                tok = store.load_token("default")
                if tok is None or not tok.refresh_token:
                    return _error_response(request_id, "OAUTH_NO_REFRESH_TOKEN", "No stored refresh token.")
                refreshed = flow.refresh_access_token(tok.refresh_token, existing=tok)
                store.save_token("default", refreshed)
                return {
                    "protocol_version": PROTOCOL_VERSION,
                    "request_id": request_id,
                    "status": "success",
                    "data": {"refreshed": True, "summary": refreshed.to_safe_summary()},
                }
            if operation == "revoke":
                revoked = flow.revoke_and_logout(store, "default")
                return {
                    "protocol_version": PROTOCOL_VERSION,
                    "request_id": request_id,
                    "status": "success",
                    "data": {"revoked": revoked},
                }

        if service == "google_drive":
            store = _default_credential_store(environment=env_name)
            backend = GoogleDriveV3Backend()
            adapter = DriveAdapter(backend=backend, credential_store=store)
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
                )
                return {
                    "protocol_version": PROTOCOL_VERSION,
                    "request_id": request_id,
                    "status": "success",
                    "data": {
                        "initialized_subfolders": res.initialized_subfolders,
                        "config": res.config.to_safe_yaml_dict(),
                    },
                }
            if operation == "sync_bidirectional":
                local_path = Path(str(payload.get("local_path", "")))
                sub = str(payload.get("target_subfolder", "registry"))
                res = adapter.sync_bidirectional(local_path, target_subfolder=sub)
                return {
                    "protocol_version": PROTOCOL_VERSION,
                    "request_id": request_id,
                    "status": "success",
                    "data": {
                        "uploaded_count": len(res.get("uploaded", [])),
                        "downloaded_count": len(res.get("downloaded", [])),
                        "conflicts": res.get("conflicts", []),
                        "sync_entries": adapter.export_sync_entries(),
                    },
                }

        if service == "google_colab":
            cli = GoogleColabCliAdapter()
            helper = ColabAdapter()
            if operation == "detect_cli":
                detected = cli.detect_cli()
                caps = helper.discover_capabilities()
                return {
                    "protocol_version": PROTOCOL_VERSION,
                    "request_id": request_id,
                    "status": "success",
                    "data": {
                        "detected": detected is not None,
                        "cli_path": detected,
                        "version": ".".join(map(str, cli.get_cli_version())) if detected else None,
                        "note": caps.note,
                    },
                }
            if operation == "discover_capabilities":
                caps = helper.discover_capabilities()
                return {
                    "protocol_version": PROTOCOL_VERSION,
                    "request_id": request_id,
                    "status": "success",
                    "data": {
                        "cli_available": caps.cli_available,
                        "authenticated": caps.authenticated,
                        "cpu_available": caps.cpu_available,
                        "gpu_available": caps.gpu_available,
                        "tpu_available": caps.tpu_available,
                        "note": caps.note,
                    },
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
                return {
                    "protocol_version": PROTOCOL_VERSION,
                    "request_id": request_id,
                    "status": "success",
                    "data": {"session": asdict(session)},
                }
            if operation == "upload_file":
                out = cli.upload_file(
                    Path(str(payload.get("local_path", ""))),
                    str(payload.get("remote_path", "")),
                    session=payload.get("session_id"),
                    user_authorized=bool(payload.get("user_authorized", False)),
                )
                return {"protocol_version": PROTOCOL_VERSION, "request_id": request_id, "status": "success", "data": out}
            if operation == "download_file":
                out_path = cli.download_file(
                    str(payload.get("remote_path", "")),
                    Path(str(payload.get("local_path", ""))),
                    session=payload.get("session_id"),
                )
                return {
                    "protocol_version": PROTOCOL_VERSION,
                    "request_id": request_id,
                    "status": "success",
                    "data": {"local_path": str(out_path)},
                }
            if operation == "execute_script":
                out = cli.execute_script(
                    Path(str(payload.get("script_path", ""))),
                    session=payload.get("session_id"),
                    timeout=float(payload.get("timeout_seconds", 300)),
                )
                return {"protocol_version": PROTOCOL_VERSION, "request_id": request_id, "status": "success", "data": asdict(out)}
            if operation == "execute_notebook":
                out = cli.execute_notebook(
                    Path(str(payload.get("notebook_path", ""))),
                    session=payload.get("session_id"),
                    timeout=float(payload.get("timeout_seconds", 300)),
                )
                return {"protocol_version": PROTOCOL_VERSION, "request_id": request_id, "status": "success", "data": asdict(out)}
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
