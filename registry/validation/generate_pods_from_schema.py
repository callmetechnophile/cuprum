"""Generate and synchronize OCI pod definitions (Containerfiles & manifests) directly from JSON Schema."""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import sys
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

from jsonschema import Draft202012Validator

ROOT_DIR = Path(__file__).resolve().parents[2]
REGISTRY_DIR = ROOT_DIR / "registry"
POD_SCHEMA_PATH = REGISTRY_DIR / "schema" / "tool-pod-spec.schema.json"
POD_CATALOG_PATH = REGISTRY_DIR / "catalog" / "tool-pods.json"
POD_MANIFESTS_PATH = REGISTRY_DIR / "catalog" / "pod-manifests.json"
REQUIREMENTS_TABLE_PATH = ROOT_DIR / "docs" / "tool-library" / "tool-requirements-table.md"

CATEGORY_ENV_FOLDERS: dict[str, str] = {
    "semiconductor_tcad": "tcad",
    "ic_design": "icdesign",
    "fpga_rtl": "fpga",
    "pcb_cad": "pcb",
    "embedded_firmware": "embedded",
    "programming_build": "programming_build",
    "instrumentation": "instrumentation",
    "rf_dsp": "rf-dsp",
    "ai_ml": "aiml",
    "infrastructure_devops": "infrastructure_devops",
    "documentation_data": "documentation",
}


def load_validated_pod_catalog() -> tuple[str, dict[str, Any]]:
    schema_bytes = POD_SCHEMA_PATH.read_bytes()
    schema_sha256 = hashlib.sha256(schema_bytes).hexdigest()
    schema = json.loads(schema_bytes.decode("utf-8"))
    Draft202012Validator.check_schema(schema)

    doc = json.loads(POD_CATALOG_PATH.read_text(encoding="utf-8"))
    errors = list(Draft202012Validator(schema).iter_errors(doc))
    if errors:
        raise ValueError(f"tool-pods.json failed schema validation: {errors[0].message}")
    if doc.get("schema_sha256") != schema_sha256:
        raise ValueError(
            f"tool-pods.json schema_sha256 ({doc.get('schema_sha256')}) != {schema_sha256}; regenerate catalog"
        )
    return schema_sha256, doc


def _stamp_label_line(text: str, new_label_line: str, expected_from: str | None = None, tool_version: str | None = None) -> str:
    lines = text.splitlines()
    if not lines:
        raise ValueError("Empty Containerfile")

    if expected_from and lines[0].strip().upper().startswith("FROM "):
        lines[0] = f"FROM {expected_from}"

    # Remove any previous generated schema provenance LABEL lines before re-inserting cleanly after line 2
    cleaned: list[str] = []
    for ln in lines:
        if "org.cuprum.schema_sha256=" in ln or "org.cuprum.schema=" in ln:
            continue
        cleaned.append(ln)

    if tool_version:
        cleaned = [
            (f"ARG TOOL_VERSION={tool_version}" if re.match(r"^ARG\s+TOOL_VERSION=", ln) else ln)
            for ln in cleaned
        ]

    # Insert immediately after the primary LABEL org.cuprum.* line (line index 1)
    insert_idx = 2 if len(cleaned) >= 2 and cleaned[1].lstrip().startswith("LABEL ") else 1
    cleaned.insert(insert_idx, new_label_line)
    return "\n".join(cleaned) + "\n"


def render_tool_containerfile(tool: dict[str, Any], schema_sha256: str) -> str:
    """Synthesize a rootless Debian/Alpine Containerfile purely from the JSON Schema pod_spec."""
    tid = tool["tool_id"]
    cat = tool["category"]
    pod = tool["pod_spec"]
    reqs = tool["running_requirements"]
    cond = tool["installation_conditions"]
    ver = tool["version"].get("latest_stable") or "latest"
    base_image = pod.get("base_image") or reqs["base_image"]
    distro = reqs["base_os"]
    libc = reqs["libc"]

    lines = [
        f"FROM {base_image}",
        f'LABEL org.cuprum.tool="{tid}" org.cuprum.category="{cat}" org.cuprum.base_distro="{distro}" org.cuprum.libc="{libc}"',
        f'LABEL org.cuprum.schema="tool-pod-spec.schema.json" org.cuprum.schema_sha256="{schema_sha256}" org.cuprum.pod_spec_sha256="{pod["pod_spec_sha256"]}" org.cuprum.pod_buildable="{str(pod["pod_buildable"]).lower()}"',
        "",
        f"ARG TOOL_VERSION={ver}",
    ]
    apt_pkgs = [p["name"] for p in pod.get("apt_packages", [])]
    venv_spec = pod.get("venv_spec")
    conda_pkgs = [
        f"{p['name']}={p['version'].lstrip('=')}" if p.get("version") else p["name"]
        for p in pod.get("conda_packages", [])
    ]

    if distro == "alpine":
        if apt_pkgs:
            lines.append(f"RUN apk add --no-cache {' '.join(apt_pkgs)}")
    else:
        lines.append("ENV DEBIAN_FRONTEND=noninteractive")
        install_pkgs = list(apt_pkgs)
        if venv_spec:
            for base_py in ("python3", "python3-venv", "ca-certificates"):
                if base_py not in install_pkgs:
                    install_pkgs.append(base_py)
        if install_pkgs:
            lines.append(
                "RUN apt-get update && apt-get install -y --no-install-recommends "
                + " ".join(install_pkgs)
                + " && rm -rf /var/lib/apt/lists/*"
            )
        if venv_spec:
            vpath = venv_spec["venv_path"]
            pip_specs = " ".join(
                f'"{p["name"]}=={p["version"]}"' if p.get("version") else f'"{p["name"]}"'
                for p in venv_spec.get("packages", [])
            )
            lines.extend([
                f"ENV VIRTUAL_ENV={vpath}",
                f'ENV PATH="{vpath}/bin:$PATH"',
                f"RUN python3 -m venv --system-site-packages {vpath} \\",
                f"    && {vpath}/bin/pip install --no-cache-dir {pip_specs}",
            ])
        elif conda_pkgs:
            lines.append(f"# Conda requirements (micromamba): {' '.join(conda_pkgs)}")
        elif cond.get("blocked_reason"):
            lines.append(f"# BLOCKED: {cond['blocked_reason']}")

    for ev in pod.get("env", []):
        lines.append(f"ENV {ev}")
    lines.append(f"WORKDIR {pod.get('workdir', '/workspace')}")
    return "\n".join(lines) + "\n"


def sync_all_pods(check_only: bool = False) -> tuple[bool, list[str], dict[str, Any]]:
    schema_sha256, doc = load_validated_pod_catalog()
    drifts: list[str] = []

    by_category_tools: dict[str, list[dict[str, Any]]] = {}
    for tool in doc["tools"]:
        by_category_tools.setdefault(tool["category"], []).append(tool)

    # 1. Sync existing checked-in Containerfiles for per-tool isolated pods
    for tool in doc["tools"]:
        tid = tool["tool_id"]
        pod = tool["pod_spec"]
        cf_rel = pod.get("containerfile_path")
        if not cf_rel:
            continue
        cf_path = ROOT_DIR / cf_rel
        if not cf_path.is_file():
            continue
        is_per_tool = f"/tools/{tid}.Containerfile" in cf_rel.replace("\\", "/")
        if not is_per_tool:
            continue

        new_label = (
            f'LABEL org.cuprum.schema="tool-pod-spec.schema.json" '
            f'org.cuprum.schema_sha256="{schema_sha256}" '
            f'org.cuprum.pod_spec_sha256="{pod["pod_spec_sha256"]}" '
            f'org.cuprum.pod_buildable="{str(pod["pod_buildable"]).lower()}"'
        )
        expected_from = pod.get("base_image") if pod["pod_buildable"] else None
        tool_ver = (
            tool["version"].get("latest_stable")
            if tool["installation_conditions"]["method"] == "venv"
            else None
        )
        old_text = cf_path.read_text(encoding="utf-8")
        new_text = _stamp_label_line(old_text, new_label, expected_from=expected_from, tool_version=tool_ver)
        if old_text != new_text:
            drifts.append(cf_rel)
            if not check_only:
                cf_path.write_text(new_text, encoding="utf-8")

    # 2. Sync all 11 category base Containerfiles + build manifest index
    category_manifests: dict[str, Any] = {}
    for cat_id, folder in CATEGORY_ENV_FOLDERS.items():
        cat_cf = ROOT_DIR / "environments" / folder / "Containerfile"
        if not cat_cf.is_file():
            continue
        cat_tools = [
            t for t in by_category_tools.get(cat_id, [])
            if t["installation_conditions"]["isolation_strategy"] == "category_pod"
        ]
        cat_pod_sha = hashlib.sha256(
            json.dumps(
                [(t["tool_id"], t["pod_spec"]["pod_spec_sha256"]) for t in cat_tools],
                sort_keys=True,
                separators=(",", ":"),
            ).encode("utf-8")
        ).hexdigest()
        new_label = (
            f'LABEL org.cuprum.schema="tool-pod-spec.schema.json" '
            f'org.cuprum.schema_sha256="{schema_sha256}" '
            f'org.cuprum.category_pod_sha256="{cat_pod_sha}"'
        )
        old_text = cat_cf.read_text(encoding="utf-8")
        new_text = _stamp_label_line(old_text, new_label)
        rel = str(cat_cf.relative_to(ROOT_DIR)).replace("\\", "/")
        if old_text != new_text:
            drifts.append(rel)
            if not check_only:
                cat_cf.write_text(new_text, encoding="utf-8")
        category_manifests[cat_id] = {
            "containerfile_path": rel,
            "category_pod_sha256": cat_pod_sha,
            "tool_ids": [t["tool_id"] for t in cat_tools],
        }

    manifest_doc = {
        "schema_path": "registry/schema/tool-pod-spec.schema.json",
        "schema_sha256": schema_sha256,
        "generated_at": doc["generated_at"],
        "total_tools": len(doc["tools"]),
        "categories": category_manifests,
        "pods": {
            t["tool_id"]: {
                "pod_buildable": t["pod_spec"]["pod_buildable"],
                "image_ref": t["pod_spec"]["image_ref"],
                "containerfile_path": t["pod_spec"]["containerfile_path"],
                "isolation_strategy": t["installation_conditions"]["isolation_strategy"],
                "pod_spec_sha256": t["pod_spec"]["pod_spec_sha256"],
            }
            for t in doc["tools"]
        },
    }
    manifest_text = json.dumps(manifest_doc, indent=2) + "\n"
    existing_manifest = POD_MANIFESTS_PATH.read_text(encoding="utf-8") if POD_MANIFESTS_PATH.is_file() else ""
    if existing_manifest != manifest_text:
        drifts.append("registry/catalog/pod-manifests.json")
        if not check_only:
            POD_MANIFESTS_PATH.write_text(manifest_text, encoding="utf-8")

    return len(drifts) == 0, drifts, manifest_doc


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Generate or check schema-driven OCI pods.")
    parser.add_argument("--check", action="store_true", help="Exit non-zero if any pod Containerfile or manifest drifts from the JSON Schema.")
    parser.add_argument("--render-tool", help="Print a complete schema-derived Containerfile for the given tool_id.")
    args = parser.parse_args(argv)

    if args.render_tool:
        schema_sha256, doc = load_validated_pod_catalog()
        for t in doc["tools"]:
            if t["tool_id"] == args.render_tool:
                print(render_tool_containerfile(t, schema_sha256), end="")
                return 0
        print(f"Unknown tool_id: {args.render_tool}", file=sys.stderr)
        return 1

    ok, drifts, manifest_doc = sync_all_pods(check_only=args.check)
    if args.check:
        if not ok:
            print(f"POD SCHEMA DRIFT DETECTED ({len(drifts)} files): {drifts}", file=sys.stderr)
            return 1
        print(f"Pod schema check PASSED: schema_sha256={manifest_doc['schema_sha256'][:12]} total={manifest_doc['total_tools']}")
        return 0

    print(
        f"Synchronized schema-driven pods ({manifest_doc['total_tools']} tools, "
        f"updated={len(drifts)}, schema_sha256={manifest_doc['schema_sha256'][:12]})."
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
