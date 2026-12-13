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
    d_conn.add_argument(
        "--allow-public-link",
        action="store_true",
        help="Explicitly confirm connecting to an 'Anyone with the link — Editor' folder after warning",
    )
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

    cfg_p = sub.add_parser("config", help="View or update user-owned Debian workspace paths")
    cfg_sub = cfg_p.add_subparsers(dest="config_command", required=True)
    cfg_sub.add_parser("get", help="Print configured workspace paths")
    cfg_set_p = cfg_sub.add_parser("set", help="Set workspace, project, or result directories")
    cfg_set_p.add_argument("--workspace-root", default=None)
    cfg_set_p.add_argument("--projects-root", default=None)
    cfg_set_p.add_argument("--results-root", default=None)
    cfg_set_p.add_argument("--wsl-storage-root", default=None)
    cfg_set_p.add_argument("--create-dirs", action="store_true")

    tools_p = sub.add_parser("tools", help="Inspect, install, or update demand-driven engineering tools")
    tools_sub = tools_p.add_subparsers(dest="tools_command", required=True)
    t_insp = tools_sub.add_parser("inspect", help="Inspect local tool & container digest readiness")
    t_insp.add_argument("tool_id")
    t_inst = tools_sub.add_parser("install", help="Install tool layer via Buildah if digest not present")
    t_inst.add_argument("tool_id")
    t_inst.add_argument("--project", default=None)
    t_inst.add_argument("--execute", action="store_true")
    t_upd = tools_sub.add_parser("update", help="Update tool layer via Buildah")
    t_upd.add_argument("tool_id")
    t_upd.add_argument("--execute", action="store_true")

    cnt_p = sub.add_parser("containers", help="Inspect or build rootless category containers")
    cnt_sub = cnt_p.add_subparsers(dest="containers_command", required=True)
    cnt_sub.add_parser("list", help="List local Podman images and digests")
    cnt_bld = cnt_sub.add_parser("build", help="Build a category image via Buildah")
    cnt_bld.add_argument("category_image")

    sess_p = sub.add_parser("session", help="Manage persistent Cuprum sessions and activity events")
    sess_sub = sess_p.add_subparsers(dest="session_command", required=True)
    sess_sub.add_parser("status", help="Show active session metadata")
    sess_sub.add_parser("start", help="Start a new persistent session")
    sess_ev = sess_sub.add_parser("events", help="List activity events for current/all sessions")
    sess_ev.add_argument("--limit", type=int, default=50)

    bk_p = sub.add_parser("backup", help="Create and list verified compressed session backups")
    bk_sub = bk_p.add_subparsers(dest="backup_command", required=True)
    bk_sub.add_parser("create", help="Create a verified .tar.gz backup with SHA-256 manifest")
    bk_sub.add_parser("list", help="List recorded backups")

    rst_p = sub.add_parser("restore", help="Verify SHA-256 and restore a backup into target workspace")
    rst_p.add_argument("archive_path")
    rst_p.add_argument("--sha256", default=None)
    rst_p.add_argument("--target-workspace", default=None)

    sd_p = sub.add_parser("shutdown", help="Flush session metadata and create clean shutdown backup")
    sd_p.add_argument("--no-backup", action="store_true")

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
            res = active_client.google_connect_folder(
                args.folder_url,
                config_path=Path(args.config_path),
                sync_mode=args.sync_mode,
                require_picker_grant=not args.allow_public_link,
                allow_public_link=args.allow_public_link,
                sync_projects=args.sync_projects,
                sync_results=args.sync_results,
            )
            conn = res["connection"]
            print(
                json.dumps(
                    {
                        "connected": conn.connected,
                        "message": conn.message,
                        "security_warnings": conn.security_warnings,
                        "config": conn.config.to_safe_yaml_dict(),
                        "rust_binding": res["rust_binding"],
                    },
                    indent=2,
                )
            )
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
                status = active_client.google_sync_status()
                if not status.get("connected") or not status.get("folder_validated") or not status.get("folder_initialized"):
                    raise PermissionError("Drive folder must be connected, validated, and initialized in Rust core before sync.")
                sync_res = active_client.drive.sync_now(paths, explicit_permission=True, target_subfolder=args.subfolder)
                rust_audit = active_client.transport.call(
                    "google_sync_now",
                    {
                        "account_email": status.get("account_email"),
                        "direction": "bidirectional",
                        "folder_id": status.get("folder_id"),
                        "uploaded_count": sync_res.get("uploaded_count", len(sync_res.get("uploaded", []))),
                        "downloaded_count": sync_res.get("downloaded_count", len(sync_res.get("downloaded", []))),
                        "sync_status": "completed",
                    },
                )
                res = {"sync": sync_res, "rust_audit": rust_audit}
            print(json.dumps(res, indent=2, default=str))
        elif args.drive_command == "history":
            print(json.dumps(active_client.google_sync_history(limit=args.limit), indent=2))
        elif args.drive_command == "resolve-conflict":
            print(json.dumps(active_client.google_resolve_conflict(args.conflict_id, args.resolution), indent=2))
        elif args.drive_command == "disconnect":
            print(json.dumps(active_client.google_disconnect(), indent=2))
        elif args.drive_command == "revoke":
            print(json.dumps(active_client.google_revoke_access(), indent=2))
    elif args.command == "config":
        if args.config_command == "get":
            print(json.dumps(active_client.config_get(), indent=2))
        elif args.config_command == "set":
            print(
                json.dumps(
                    active_client.config_set(
                        workspace_root=args.workspace_root,
                        projects_root=args.projects_root,
                        results_root=args.results_root,
                        wsl_storage_root=args.wsl_storage_root,
                        create_dirs=args.create_dirs,
                    ),
                    indent=2,
                )
            )
    elif args.command == "tools":
        if args.tools_command == "inspect":
            print(json.dumps(active_client.tool_inspect_local(args.tool_id), indent=2))
        elif args.tools_command == "install":
            print(json.dumps(active_client.tool_install(args.tool_id, project=args.project, execute_build=args.execute), indent=2))
        elif args.tools_command == "update":
            print(json.dumps(active_client.tool_update(args.tool_id, execute_build=args.execute), indent=2))
    elif args.command == "containers":
        if args.containers_command == "list":
            print(json.dumps(active_client.container_list(), indent=2))
        elif args.containers_command == "build":
            print(json.dumps(active_client.container_build(args.category_image), indent=2))
    elif args.command == "session":
        if args.session_command == "status":
            print(json.dumps(active_client.session_status(), indent=2))
        elif args.session_command == "start":
            print(json.dumps(active_client.session_start(), indent=2))
        elif args.session_command == "events":
            print(json.dumps(active_client.session_events(limit=args.limit), indent=2))
    elif args.command == "backup":
        if args.backup_command == "create":
            print(json.dumps(active_client.backup_create(), indent=2))
        elif args.backup_command == "list":
            print(json.dumps(active_client.backup_list(), indent=2))
    elif args.command == "restore":
        print(
            json.dumps(
                active_client.restore_archive(
                    args.archive_path,
                    expected_sha256=args.sha256,
                    target_workspace_root=args.target_workspace,
                ),
                indent=2,
            )
        )
    elif args.command == "shutdown":
        print(json.dumps(active_client.system_shutdown(create_backup=not args.no_backup), indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
