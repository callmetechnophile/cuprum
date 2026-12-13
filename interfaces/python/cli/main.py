"""Cuprum command-line interface routing all platform operations via Rust IPC."""

from __future__ import annotations

import argparse
import json
import os
import sys
from pathlib import Path
from typing import Sequence

from cuprum_api import CuprumClient, format_routing_prompt
from cuprum_api.authentication import (
    FileCredentialStore,
    LoopbackOAuthFlow,
    OAuth2ClientConfig,
    OAuthTokenBundle,
    WindowsDpapiCredentialStore,
)
from cuprum_api.diagnostics import discover_host_diagnostics
from cuprum_api.workspace import discover_workspace


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog="cuprum", description="Cuprum Electronics Workstation CLI")
    parser.add_argument("--socket", default=None, help="Rust core Unix Domain Socket path")
    sub = parser.add_subparsers(dest="command", required=True)

    sub.add_parser("doctor", help="Inspect workspace recovery and host diagnostics")
    sub.add_parser("health", help="Check Rust core daemon health")
    sub.add_parser("env", help="Inspect local environment via Rust core")
    sub.add_parser("storage", help="Inspect 50 GB logical cache/staging budget")

    cat_p = sub.add_parser("category", help="List tools in a category")
    cat_p.add_argument("category_id")

    analyze_p = sub.add_parser("analyze", help="Analyze simulation workload footprint and routing")
    analyze_p.add_argument("tool_id")
    analyze_p.add_argument("--input-mb", type=float, default=None)
    analyze_p.add_argument("--mesh-elements", type=int, default=None)
    analyze_p.add_argument("--gpu", action="store_true")

    route_p = sub.add_parser("route", help="Evaluate routing and prompt for mandatory user confirmation")
    route_p.add_argument("tool_id")
    route_p.add_argument("--input-mb", type=float, default=None)
    route_p.add_argument("--mesh-elements", type=int, default=None)
    route_p.add_argument("--gpu", action="store_true")
    route_p.add_argument("--hybrid", action="store_true")

    drive_p = sub.add_parser("drive", help="Manage Google Drive folder connection and sync")
    drive_sub = drive_p.add_subparsers(dest="drive_command", required=True)
    d_auth = drive_sub.add_parser("auth", help="Authenticate Google Drive via OAuth2 PKCE loopback flow")
    d_auth.add_argument(
        "--client-config",
        default=None,
        help="Path to external Desktop OAuth client JSON (defaults to CUPRUM_GOOGLE_OAUTH_CLIENT or D:\\Electronics\\secrets\\google-oauth-client.json)",
    )
    d_auth.add_argument("--print-url-only", action="store_true", help="Print authorization URL without opening browser")
    d_auth.add_argument("--env", choices=["dev", "prod"], default="prod")
    d_picker = drive_sub.add_parser("picker", help="Select a Google Drive folder using Google Picker")
    d_picker.add_argument("--sync-projects", action="store_true")
    d_picker.add_argument("--sync-results", action="store_true")
    d_conn = drive_sub.add_parser("connect", help="Connect a Google Drive folder URL")
    d_conn.add_argument("folder_url")
    d_conn.add_argument("--sync-mode", choices=["manual", "background"], default="manual")
    d_conn.add_argument("--config-path", default="cuprum_drive_sync.yaml")
    d_conn.add_argument("--sync-projects", action="store_true")
    d_conn.add_argument("--sync-results", action="store_true")
    drive_sub.add_parser("capabilities", help="Display connected Drive folder permissions")
    drive_sub.add_parser("status", help="Display connected Google account and sync status (no tokens)")
    d_sync = drive_sub.add_parser("sync", help="Synchronize local registry/config files or directory with Drive")
    d_sync.add_argument("files", nargs="+")
    d_sync.add_argument("--subfolder", default="registry")
    d_hist = drive_sub.add_parser("history", help="Show Google Drive synchronization history and conflicts")
    d_hist.add_argument("--limit", type=int, default=20)
    d_res = drive_sub.add_parser("resolve-conflict", help="Resolve a recorded synchronization conflict")
    d_res.add_argument("conflict_id")
    d_res.add_argument("resolution", choices=["keep_local", "keep_remote", "keep_both"])
    drive_sub.add_parser("disconnect", help="Disconnect local Google Drive session cleanly")
    drive_sub.add_parser("revoke", help="Revoke Google Drive OAuth access and clear local tokens")

    return parser


def _default_credential_store(environment: str = "prod"):
    store_dir = Path(r"D:\Electronics\secrets\tokens") if os.name == "nt" else Path("/mnt/d/Electronics/secrets/tokens")
    return WindowsDpapiCredentialStore(store_dir, environment=environment, allow_linux_file_fallback=True)


def _default_drive_backend():
    repo_root = Path(__file__).resolve().parents[3]
    drive_adapter_dir = str(repo_root / "adapters" / "google-drive")
    if drive_adapter_dir not in sys.path:
        sys.path.insert(0, drive_adapter_dir)
    from google_drive_v3 import GoogleDriveV3Backend

    return GoogleDriveV3Backend()


def main(argv: Sequence[str] | None = None, *, client: CuprumClient | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(list(argv) if argv is not None else None)
    if args.command == "doctor":
        ws_info: dict[str, object]
        try:
            ws = discover_workspace()
            ws_info = {"found": True, "root": str(ws.root), "source": ws.source}
        except Exception as exc:
            ws_info = {"found": False, "error": str(exc)}
        diag = discover_host_diagnostics().to_dict()
        print(json.dumps({"workspace": ws_info, "host": diag}, indent=2))
        return 0

    if args.command == "drive" and args.drive_command == "auth":
        env_name = args.env
        cfg_path = Path(args.client_config) if args.client_config else None
        client_cfg = OAuth2ClientConfig.from_env(environment=env_name, config_path=cfg_path)
        flow = LoopbackOAuthFlow(client_cfg)
        if args.print_url_only:
            from cuprum_api.authentication import generate_pkce_challenge

            pkce = generate_pkce_challenge()
            auth_url = flow.build_authorization_url(redirect_uri="http://127.0.0.1:0/callback", pkce=pkce)
            print(json.dumps({"environment": env_name, "client_id": client_cfg.client_id, "auth_url": auth_url, "scope": "drive.file"}, indent=2))
            return 0
        store = _default_credential_store(environment=env_name)
        token = flow.run_local_browser_flow()
        backend = _default_drive_backend()
        try:
            user_info = backend.get_authenticated_user(token)
            token = OAuthTokenBundle(
                access_token=token.access_token,
                refresh_token=token.refresh_token,
                token_uri=token.token_uri,
                scopes=token.scopes,
                expires_at_epoch=token.expires_at_epoch,
                picker_granted_folder_ids=token.picker_granted_folder_ids,
                account_email=user_info.get("email_address"),
                display_name=user_info.get("display_name"),
                environment=env_name,
            )
        except Exception:
            pass
        store.save_token("default", token)
        print(json.dumps({"authenticated": True, "summary": token.to_safe_summary()}, indent=2))
        return 0

    if client is not None:
        active_client = client
    elif args.command == "drive":
        cfg_default = (
            Path(r"D:\Electronics\registry\cuprum_drive_sync.yaml")
            if os.name == "nt"
            else Path("/mnt/d/Electronics/registry/cuprum_drive_sync.yaml")
        )
        active_client = CuprumClient(
            socket_path=Path(args.socket) if args.socket else None,
            drive_backend=_default_drive_backend(),
            credential_store=_default_credential_store(),
            drive_config_path=Path(getattr(args, "config_path", cfg_default)),
        )
    else:
        active_client = CuprumClient(socket_path=Path(args.socket) if args.socket else None)

    if args.command == "health":
        print(json.dumps(active_client.health(), indent=2))
    elif args.command == "env":
        print(json.dumps(active_client.inspect_environment(), indent=2))
    elif args.command == "storage":
        print(json.dumps(active_client.storage.status(), indent=2))
    elif args.command == "category":
        print(json.dumps(active_client.registry.get_category(args.category_id), indent=2))
    elif args.command == "analyze":
        outcome = active_client.jobs.analyze_workload(
            args.tool_id,
            input_file_size_mb=args.input_mb,
            mesh_elements=args.mesh_elements,
            gpu_requested=args.gpu,
        )
        print(json.dumps(outcome, indent=2))
    elif args.command == "route":
        result = active_client.router.route_with_confirmation(
            args.tool_id,
            prompt_fn=lambda decision: input(format_routing_prompt(decision) + "\n> "),
            input_file_size_mb=args.input_mb,
            mesh_elements=args.mesh_elements,
            gpu_requested=args.gpu,
            hybrid_supported=args.hybrid,
        )
        print(json.dumps(result, indent=2))
    elif args.command == "drive":
        if args.drive_command == "connect":
            res = active_client.drive.connect_folder(
                args.folder_url,
                config_path=Path(args.config_path),
                sync_mode=args.sync_mode,
                sync_projects=args.sync_projects,
                sync_results=args.sync_results,
            )
            print(json.dumps({"connected": res.connected, "message": res.message, "config": res.config.to_safe_yaml_dict()}, indent=2))
        elif args.drive_command == "picker":
            repo_root = Path(__file__).resolve().parents[3]
            drive_dir = str(repo_root / "adapters" / "google-drive")
            if drive_dir not in sys.path:
                sys.path.insert(0, drive_dir)
            from google_drive_v3 import LocalGooglePickerFlow

            cfg = OAuth2ClientConfig.from_env()
            picker_flow = LocalGooglePickerFlow(app_id=cfg.project_number, developer_key=cfg.picker_api_key)
            out = active_client.google_connect_folder(
                use_picker=True,
                picker_flow=picker_flow,
                sync_projects=args.sync_projects,
                sync_results=args.sync_results,
            )
            print(json.dumps({"connected": out["connection"].connected, "binding": out["rust_binding"]}, indent=2))
        elif args.drive_command == "capabilities":
            cfg = active_client.drive.folder_config
            if cfg is None:
                print(json.dumps({"connected": False, "message": "No Drive folder connected."}, indent=2))
            else:
                print(json.dumps({"connected": True, "folder_id": cfg.folder_id, "capabilities": cfg.capabilities.to_dict()}, indent=2))
        elif args.drive_command == "status":
            acct = active_client.google_account_status()
            sync_st = active_client.google_sync_status()
            print(json.dumps({"account": acct, "sync": sync_st}, indent=2))
        elif args.drive_command == "sync":
            paths = [Path(f) for f in args.files]
            if len(paths) == 1 and paths[0].is_dir():
                res = active_client.google_sync_now(paths[0], target_subfolder=args.subfolder)
            else:
                res = active_client.drive.sync_now(paths, explicit_permission=True, target_subfolder=args.subfolder)
            print(json.dumps(res, indent=2, default=str))
        elif args.drive_command == "history":
            print(json.dumps(active_client.google_sync_history(limit=args.limit), indent=2))
        elif args.drive_command == "resolve-conflict":
            print(json.dumps(active_client.google_resolve_conflict(args.conflict_id, args.resolution), indent=2))
        elif args.drive_command == "disconnect":
            print(json.dumps(active_client.google_disconnect(), indent=2))
        elif args.drive_command == "revoke":
            print(json.dumps(active_client.google_revoke_access(), indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
