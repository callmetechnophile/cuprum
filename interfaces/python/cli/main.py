"""Cuprum command-line interface routing all platform operations via Rust IPC."""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path
from typing import Sequence

from cuprum_api import CuprumClient, format_routing_prompt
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
    d_conn = drive_sub.add_parser("connect", help="Connect a Google Drive folder URL")
    d_conn.add_argument("folder_url")
    d_conn.add_argument("--sync-mode", choices=["manual", "background"], default="manual")
    d_conn.add_argument("--config-path", default="cuprum_drive_sync.yaml")
    drive_sub.add_parser("capabilities", help="Display connected Drive folder permissions")
    d_sync = drive_sub.add_parser("sync", help="Synchronize local registry/config files to Drive")
    d_sync.add_argument("files", nargs="+")

    return parser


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

    active_client = client or CuprumClient(socket_path=Path(args.socket) if args.socket else None)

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
            )
            print(json.dumps({"connected": res.connected, "message": res.message, "config": res.config.to_safe_yaml_dict()}, indent=2))
        elif args.drive_command == "capabilities":
            cfg = active_client.drive.folder_config
            if cfg is None:
                print(json.dumps({"connected": False, "message": "No Drive folder connected."}, indent=2))
            else:
                print(json.dumps({"connected": True, "folder_id": cfg.folder_id, "capabilities": cfg.capabilities.to_dict()}, indent=2))
        elif args.drive_command == "sync":
            res = active_client.drive.sync_now([Path(f) for f in args.files], explicit_permission=True)
            print(json.dumps(res, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
