"""Schema-driven update automation: detects schema changes and updates tool requirements, pods, docs, and manifests."""

from __future__ import annotations

import argparse
import hashlib
import json
import sys
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

from jsonschema import Draft202012Validator

ROOT_DIR = Path(__file__).resolve().parents[2]
REGISTRY_DIR = ROOT_DIR / "registry"
VALIDATION_DIR = REGISTRY_DIR / "validation"
if str(VALIDATION_DIR) not in sys.path:
    sys.path.insert(0, str(VALIDATION_DIR))

import build_registry_data  # noqa: E402
import export_tool_catalog  # noqa: E402
import generate_installation_docs  # noqa: E402
import generate_pods_from_schema  # noqa: E402
import generate_verification_report  # noqa: E402
import validate_registry  # noqa: E402

SCHEMA_FILES = {
    "tool_pod_spec": REGISTRY_DIR / "schema" / "tool-pod-spec.schema.json",
    "tool_registry": REGISTRY_DIR / "schema" / "tool-registry.schema.json",
    "tool_record": REGISTRY_DIR / "schema" / "tool.schema.json",
}
SYNC_STATUS_PATH = REGISTRY_DIR / "reports" / "schema-sync-status.json"
POD_CATALOG_PATH = REGISTRY_DIR / "catalog" / "tool-pods.json"


def compute_schema_hashes() -> dict[str, str]:
    hashes: dict[str, str] = {}
    for key, path in SCHEMA_FILES.items():
        raw = path.read_bytes()
        schema_obj = json.loads(raw.decode("utf-8"))
        Draft202012Validator.check_schema(schema_obj)
        hashes[key] = hashlib.sha256(raw).hexdigest()
    return hashes


def detect_schema_drift() -> dict[str, Any]:
    schema_hashes = compute_schema_hashes()
    prior_hashes: dict[str, str] = {}
    if SYNC_STATUS_PATH.is_file():
        prior_doc = json.loads(SYNC_STATUS_PATH.read_text(encoding="utf-8"))
        prior_hashes = prior_doc.get("schema_hashes", {})

    schema_changed = bool(prior_hashes) and prior_hashes != schema_hashes

    pod_catalog_stale = False
    if not POD_CATALOG_PATH.is_file():
        pod_catalog_stale = True
    else:
        pod_doc = json.loads(POD_CATALOG_PATH.read_text(encoding="utf-8"))
        if pod_doc.get("schema_sha256") != schema_hashes["tool_pod_spec"]:
            pod_catalog_stale = True

    pods_ok, pod_drifts, _ = generate_pods_from_schema.sync_all_pods(check_only=True)
    reg_errors = validate_registry.validate_registry()

    stale_pods_flag = schema_changed or pod_catalog_stale or (not pods_ok) or bool(reg_errors)
    return {
        "schema_hashes": schema_hashes,
        "previous_schema_hashes": prior_hashes,
        "schema_changed": schema_changed,
        "pod_catalog_stale": pod_catalog_stale,
        "pod_containerfile_drifts": pod_drifts,
        "registry_validation_errors": reg_errors,
        "drift_detected": stale_pods_flag,
    }


def run_schema_sync(apply_updates: bool = True) -> dict[str, Any]:
    pre_status = detect_schema_drift()
    if not apply_updates:
        return {
            "mode": "check",
            **pre_status,
            "synced": not pre_status["drift_detected"],
        }

    # 1. Validate schemas
    schema_hashes = compute_schema_hashes()

    # 2. Rebuild electronics-tools.json + categories/dependencies/compatibility/source-verification
    build_registry_data.main()

    # 3. Export canonical catalog/tools.json + catalog/tool-pods.json
    export_summary = export_tool_catalog.export_catalog()

    # 4. Sync schema-driven pod Containerfiles & pod-manifests.json
    _, updated_pod_files, manifest_doc = generate_pods_from_schema.sync_all_pods(check_only=False)

    # 5. Regenerate master 137-tool requirements table + installation procedures/commands
    tools_written, _ = generate_installation_docs.generate_docs()

    # 6. Regenerate registry/reports/verification-report.json
    rep = generate_verification_report.generate_report()
    (REGISTRY_DIR / "reports" / "verification-report.json").write_text(
        json.dumps(rep, indent=2) + "\n",
        encoding="utf-8",
    )

    # 7. Final strict validation gate after sync
    pods_ok, post_drifts, _ = generate_pods_from_schema.sync_all_pods(check_only=True)
    reg_errors = validate_registry.validate_registry()
    if not pods_ok or reg_errors:
        raise RuntimeError(
            f"Post-sync validation failed: pod_drifts={post_drifts}, reg_errors={reg_errors}"
        )

    pod_doc = json.loads(POD_CATALOG_PATH.read_text(encoding="utf-8"))
    pod_spec_hashes = {
        t["tool_id"]: t["pod_spec"]["pod_spec_sha256"]
        for t in pod_doc.get("tools", [])
    }

    sync_report = {
        "synced_at": datetime.now(timezone.utc).isoformat(),
        "schema_path": "registry/schema/tool-pod-spec.schema.json",
        "schema_hashes": schema_hashes,
        "previous_schema_hashes": pre_status.get("previous_schema_hashes", {}),
        "schema_changed_from_prior": pre_status["schema_changed"],
        "drift_detected_before_sync": pre_status["drift_detected"],
        "synced": True,
        "total_tools": export_summary["total_tools"],
        "docs_tools_written": tools_written,
        "verification_status_counts": export_summary["status_counts"],
        "updated_pod_files": updated_pod_files,
        "pod_manifests_schema_sha256": manifest_doc["schema_sha256"],
        "pod_spec_hashes": pod_spec_hashes,
    }
    SYNC_STATUS_PATH.write_text(json.dumps(sync_report, indent=2) + "\n", encoding="utf-8")
    return {"mode": "apply", **sync_report}


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Cuprum JSON Schema-to-Requirements & Pod Sync Automation.")
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--check", action="store_true", help="Check whether schema, requirements, pods, or docs are out of sync.")
    group.add_argument("--apply", action="store_true", help="Reconcile tool requirements, pods, tables, and reports from the JSON Schema.")
    args = parser.parse_args(argv)

    apply_mode = not args.check
    result = run_schema_sync(apply_updates=apply_mode)
    if args.check:
        if result["drift_detected"]:
            print(json.dumps(result, indent=2), file=sys.stderr)
            return 1
        print(
            f"Schema sync check PASSED: schema_sha256={result['schema_hashes']['tool_pod_spec'][:12]} "
            "(requirements, pods, and table are up to date)."
        )
        return 0

    print(
        f"Schema sync APPLIED: schema_sha256={result['schema_hashes']['tool_pod_spec'][:12]}, "
        f"tools={result['total_tools']}, updated_pod_files={len(result['updated_pod_files'])}, "
        f"verified={result['verification_status_counts'].get('verified', 0)}/{result['total_tools']}."
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
