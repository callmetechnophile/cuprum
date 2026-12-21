"""Validate Cuprum electronics tool registry manifests against JSON Schema Draft 2020-12."""

from __future__ import annotations

import hashlib
import json
import sys
from pathlib import Path
from typing import Any
import re

from jsonschema import Draft202012Validator


ROOT_DIR = Path(__file__).resolve().parents[2]
REGISTRY_DIR = Path(__file__).resolve().parents[1]
SCHEMA_PATH = REGISTRY_DIR / "schema" / "tool-registry.schema.json"
POD_SCHEMA_PATH = REGISTRY_DIR / "schema" / "tool-pod-spec.schema.json"
DATA_DIR = REGISTRY_DIR / "data"
PROCEDURES_DOC = ROOT_DIR / "docs" / "tool-library" / "installation-procedures.md"
COMMANDS_DOC = ROOT_DIR / "docs" / "tool-library" / "installation-commands.md"
REQUIREMENTS_TABLE_DOC = ROOT_DIR / "docs" / "tool-library" / "tool-requirements-table.md"

FORBIDDEN_EXTERNAL_TOOLS = {"ansys", "comsol"}
FORBIDDEN_INSTALL_PATTERNS = (
    re.compile(r"\bnpm\s+(install|ci)\b", re.IGNORECASE),
    re.compile(r"(?:^|\s)npx\s+", re.IGNORECASE),
)
BARE_PIP_PATTERN = re.compile(r"(?<![/\w.-])(?:pip3?|python3?\s+-m\s+pip)\s+install\b", re.IGNORECASE)
ISOLATED_VENV_PIP_PATTERN = re.compile(
    r"(?:/opt/cuprum/venvs/[a-z0-9_]+-[a-z0-9_-]+|/mnt/d/Packages/venvs/[a-z0-9_]+-[a-z0-9_-]+)/bin/(?:pip3?|python3?\s+-m\s+pip)\s+install\b",
    re.IGNORECASE,
)


def _has_forbidden_install_cmd(text: str) -> bool:
    if "--break-system-packages" in text:
        return True
    for pat in FORBIDDEN_INSTALL_PATTERNS:
        if pat.search(text):
            return True
    for m in BARE_PIP_PATTERN.finditer(text):
        # Allow pip only when invoked directly via an isolated <TOOL_CATEGORY>-<TOOL_NAME> venv binary
        prefix_start = max(0, m.start() - 120)
        window = text[prefix_start : m.end()]
        if not ISOLATED_VENV_PIP_PATTERN.search(window):
            return True
    return False


def load_json(path: Path) -> Any:
    with path.open("r", encoding="utf-8") as handle:
        return json.load(handle)


def validate_registry() -> list[str]:
    errors: list[str] = []

    schema = load_json(SCHEMA_PATH)
    Draft202012Validator.check_schema(schema)
    validator = Draft202012Validator(schema)

    tools_doc = load_json(DATA_DIR / "electronics-tools.json")
    for err in sorted(validator.iter_errors(tools_doc), key=lambda e: list(e.path)):
        path_str = ".".join(str(p) for p in err.path) or "<root>"
        errors.append(f"Schema error at {path_str}: {err.message}")

    categories_doc = load_json(DATA_DIR / "categories.json")
    deps_doc = load_json(DATA_DIR / "dependencies.json")
    compat_doc = load_json(DATA_DIR / "compatibility.json")
    verif_doc = load_json(DATA_DIR / "source-verification.json")

    seen_tool_ids: dict[str, str] = {}
    category_ids_in_tools: list[str] = []

    for cat in tools_doc.get("categories", []):
        cat_id = cat["category_id"]
        category_ids_in_tools.append(cat_id)
        for tool in cat.get("tools", []):
            tid = tool["tool_id"]
            tname_lower = tool["name"].lower()
            if tid in FORBIDDEN_EXTERNAL_TOOLS or any(f in tname_lower for f in FORBIDDEN_EXTERNAL_TOOLS):
                errors.append(f"Forbidden externally managed tool found in catalog: {tid} ({tool['name']})")
            if tid in seen_tool_ids:
                errors.append(f"Duplicate tool_id '{tid}' in {cat_id} and {seen_tool_ids[tid]}")
            seen_tool_ids[tid] = cat_id

            if tool["container"]["gui_required"] and tool["execution"]["colab_compatibility"] == "supported":
                errors.append(f"Tool '{tid}' requires GUI but claims full Colab support")

    cat_index_ids = [c["category_id"] for c in categories_doc.get("categories", [])]
    if cat_index_ids != category_ids_in_tools:
        errors.append(f"categories.json category_ids mismatch: {cat_index_ids} vs {category_ids_in_tools}")

    for cat in categories_doc.get("categories", []):
        for tid in cat.get("tool_ids", []):
            if tid not in seen_tool_ids:
                errors.append(f"categories.json references unknown tool_id '{tid}' in '{cat['category_id']}'")

    for tid, dep_entry in deps_doc.get("dependencies", {}).items():
        if tid not in seen_tool_ids:
            errors.append(f"dependencies.json references unknown tool_id '{tid}'")
        for req in dep_entry.get("tool_dependencies", []):
            if req not in seen_tool_ids:
                errors.append(f"dependencies.json tool '{tid}' depends on unknown tool_id '{req}'")

    compat_tools = compat_doc.get("tools", {})
    for tid in seen_tool_ids:
        if tid not in compat_tools:
            errors.append(f"compatibility.json missing entry for '{tid}'")
        if tid not in verif_doc.get("records", {}):
            errors.append(f"source-verification.json missing entry for '{tid}'")

    if "vscode_server" in seen_tool_ids:
        errors.append("vscode_server must be excluded from installable/updatable tool catalog")

    # Generated catalog/report consistency: canonical source data remains the
    # authority, while checked-in exports must be reproducible from that source.
    canonical_ids = set(seen_tool_ids)
    verification_ids = set(verif_doc.get("records", {}))
    for tid in sorted(verification_ids - canonical_ids):
        errors.append(f"source-verification.json contains unknown tool_id '{tid}'")

    catalog_path = REGISTRY_DIR / "catalog" / "tools.json"
    if catalog_path.is_file():
        catalog_doc = load_json(catalog_path)
        catalog_tools = catalog_doc.get("tools", [])
        catalog_ids = [tool.get("id") for tool in catalog_tools]
        if len(catalog_ids) != len(set(catalog_ids)):
            errors.append("catalog/tools.json contains duplicate canonical tool IDs")
        if set(catalog_ids) != canonical_ids:
            errors.append(
                "catalog/tools.json canonical IDs mismatch "
                f"(missing={sorted(canonical_ids - set(catalog_ids))}, "
                f"extra={sorted(set(catalog_ids) - canonical_ids)})"
            )
        if catalog_doc.get("total_tools") != len(canonical_ids):
            errors.append(
                "catalog/tools.json total_tools mismatch: "
                f"{catalog_doc.get('total_tools')} vs {len(canonical_ids)}"
            )

    pod_catalog_path = REGISTRY_DIR / "catalog" / "tool-pods.json"
    if POD_SCHEMA_PATH.is_file():
        pod_schema_bytes = POD_SCHEMA_PATH.read_bytes()
        expected_pod_schema_sha = hashlib.sha256(pod_schema_bytes).hexdigest()
        pod_schema = json.loads(pod_schema_bytes.decode("utf-8"))
        Draft202012Validator.check_schema(pod_schema)
        if pod_catalog_path.is_file():
            pod_doc = load_json(pod_catalog_path)
            pod_validator = Draft202012Validator(pod_schema)
            for err in sorted(pod_validator.iter_errors(pod_doc), key=lambda e: list(e.path)):
                path_str = ".".join(str(p) for p in err.path) or "<root>"
                errors.append(f"tool-pods.json schema error at {path_str}: {err.message}")
            if pod_doc.get("schema_sha256") != expected_pod_schema_sha:
                errors.append(
                    "catalog/tool-pods.json schema_sha256 mismatch against tool-pod-spec.schema.json "
                    f"({pod_doc.get('schema_sha256')} != {expected_pod_schema_sha}); run sync_schema_updates.py"
                )
            pod_ids = [t.get("tool_id") for t in pod_doc.get("tools", [])]
            if set(pod_ids) != canonical_ids or len(pod_ids) != len(canonical_ids):
                errors.append("catalog/tool-pods.json tool_ids mismatch against canonical registry")

    report_path = REGISTRY_DIR / "reports" / "verification-report.json"
    if report_path.is_file():
        report_doc = load_json(report_path)
        if report_doc.get("total_tools") != len(canonical_ids):
            errors.append(
                "verification-report.json total_tools mismatch: "
                f"{report_doc.get('total_tools')} vs {len(canonical_ids)}"
            )

    # Check category-index membership in both directions. The index must not
    # omit primary-category tools or contain duplicate/unknown identifiers.
    category_index = {
        category["category_id"]: category.get("tool_ids", [])
        for category in categories_doc.get("categories", [])
    }
    for category in tools_doc.get("categories", []):
        category_id = category["category_id"]
        indexed = category_index.get(category_id, [])
        if len(indexed) != len(set(indexed)):
            errors.append(f"categories.json contains duplicate tool IDs in '{category_id}'")
        for tool in category.get("tools", []):
            if tool["tool_id"] not in indexed:
                errors.append(
                    f"categories.json category '{category_id}' omits primary tool '{tool['tool_id']}'"
                )

    errors.extend(validate_installation_docs_and_containers(tools_doc))
    return errors


def _parse_markdown_table(path: Path, expected_cols: int, label: str) -> tuple[list[dict[str, str]], list[str]]:
    errors: list[str] = []
    if not path.is_file():
        return [], [f"Missing synchronized installation doc: {path}"]
    lines = path.read_text(encoding="utf-8").splitlines()
    table_lines = [ln for ln in lines if ln.startswith("|") and ln.endswith("|")]
    if len(table_lines) < 3:
        return [], [f"{label}: missing Markdown table rows"]
    headers = [c.strip() for c in re.split(r"(?<!\\)\|", table_lines[0].strip("|"))]
    if len(headers) != expected_cols:
        errors.append(f"{label}: expected {expected_cols} columns, found {len(headers)}")
        return [], errors
    rows: list[dict[str, str]] = []
    for line in table_lines[2:]:
        cells = [c.strip() for c in re.split(r"(?<!\\)\|", line.strip("|"))]
        if len(cells) != expected_cols:
            errors.append(f"{label}: row column count {len(cells)} != {expected_cols}: {line[:80]}")
            continue
        rows.append(dict(zip(headers, cells)))
    return rows, errors


def validate_installation_docs_and_containers(tools_doc: dict[str, Any] | None = None) -> list[str]:
    errors: list[str] = []
    if tools_doc is None:
        tools_doc = load_json(DATA_DIR / "electronics-tools.json")
    tools_by_id = {
        t["tool_id"]: t
        for cat in tools_doc.get("categories", [])
        for t in cat.get("tools", [])
    }

    proc_rows, proc_errs = _parse_markdown_table(PROCEDURES_DOC, 20, "installation-procedures.md")
    cmd_rows, cmd_errs = _parse_markdown_table(COMMANDS_DOC, 10, "installation-commands.md")
    errors.extend(proc_errs)
    errors.extend(cmd_errs)

    if proc_rows:
        proc_ids = [r["Tool ID"].strip("`") for r in proc_rows]
        if set(proc_ids) != set(tools_by_id) or len(proc_ids) != len(tools_by_id):
            errors.append(
                f"installation-procedures.md tool count/IDs mismatch: {len(proc_ids)} vs {len(tools_by_id)}"
            )
        for row in proc_rows:
            tid = row["Tool ID"].strip("`")
            joined = " ".join(row.values())
            if _has_forbidden_install_cmd(joined):
                errors.append(f"Forbidden unisolated pip/npm command in installation-procedures.md for '{tid}'")
            if tid == "ovito" and "ovito-basic" not in joined:
                errors.append("installation-procedures.md ovito row missing ovito-basic")
            if tid == "saleae_logic" and "https://www.saleae.com/downloads" not in joined:
                errors.append("installation-procedures.md saleae_logic row missing official downloads URL")

    if cmd_rows:
        cmd_ids = [r["Tool ID"].strip("`") for r in cmd_rows]
        if set(cmd_ids) != set(tools_by_id) or len(cmd_ids) != len(tools_by_id):
            errors.append(
                f"installation-commands.md tool count/IDs mismatch: {len(cmd_ids)} vs {len(tools_by_id)}"
            )
        for row in cmd_rows:
            tid = row["Tool ID"].strip("`")
            tool = tools_by_id.get(tid)
            if tool:
                exp_v = (tool["execution"].get("verification_command") or "none").strip()
                got_v = row["Version Check Command"].strip("`").replace("\\|", "|")
                if got_v != exp_v:
                    errors.append(
                        f"installation-commands.md verification command mismatch for '{tid}': {got_v!r} vs {exp_v!r}"
                    )
            joined = " ".join(row.values())
            if _has_forbidden_install_cmd(joined):
                errors.append(f"Forbidden unisolated pip/npm command in installation-commands.md for '{tid}'")

    if REQUIREMENTS_TABLE_DOC.is_file():
        req_rows, req_errs = _parse_markdown_table(REQUIREMENTS_TABLE_DOC, 9, "tool-requirements-table.md")
        errors.extend(req_errs)
        if req_rows:
            req_ids = [r["Tool ID"].strip("`") for r in req_rows]
            if set(req_ids) != set(tools_by_id) or len(req_ids) != len(tools_by_id):
                errors.append(
                    f"tool-requirements-table.md tool count/IDs mismatch: {len(req_ids)} vs {len(tools_by_id)}"
                )
            for row in req_rows:
                tid = row["Tool ID"].strip("`")
                tool = tools_by_id.get(tid)
                if tool and "pod_spec" in tool:
                    exp_sha = tool["pod_spec"]["pod_spec_sha256"][:12]
                    if f"sha:{exp_sha}" not in row["Pod Image & Schema Hash"]:
                        errors.append(
                            f"tool-requirements-table.md stale pod_spec hash for '{tid}': expected sha:{exp_sha}"
                        )

    env_dir = ROOT_DIR / "environments"
    nonportable_flag_re = re.compile(r"-(?:march|mtune)=native\b", re.IGNORECASE)
    for cf in env_dir.rglob("*Containerfile*"):
        text = cf.read_text(encoding="utf-8")
        rel_cf = cf.relative_to(ROOT_DIR)
        if _has_forbidden_install_cmd(text):
            errors.append(f"Forbidden unisolated pip/npm install in Containerfile {rel_cf}")
        if nonportable_flag_re.search(text):
            errors.append(f"Non-portable CPU flag (-march=native/-mtune=native) in Containerfile {rel_cf}")
        from_lines = [ln.strip() for ln in text.splitlines() if ln.strip().upper().startswith("FROM ")]
        if not from_lines:
            errors.append(f"Containerfile missing FROM instruction: {rel_cf}")
        for fl in from_lines:
            if "@sha256:" not in fl:
                errors.append(f"Unpinned base image without @sha256 digest in {rel_cf}: {fl}")
        if re.search(r"https?://[^\s'\"]*(x86_64|amd64|linux-64|linux-portable)", text) and "TARGETARCH" not in text:
            errors.append(f"Containerfile hardcodes x86_64/amd64/linux-64 download URL without TARGETARCH: {rel_cf}")

    return errors


def main() -> int:
    errors = validate_registry()
    if errors:
        print(f"VALIDATION FAILED ({len(errors)} errors):", file=sys.stderr)
        for err in errors:
            print(f"  - {err}", file=sys.stderr)
        return 1

    tools_doc = load_json(DATA_DIR / "electronics-tools.json")
    total_tools = sum(len(c["tools"]) for c in tools_doc["categories"])
    verif_doc = load_json(DATA_DIR / "source-verification.json")
    counts: dict[str, int] = {}
    for rec in verif_doc["records"].values():
        st = rec["status"]
        counts[st] = counts.get(st, 0) + 1

    print(f"Registry validation PASSED: {len(tools_doc['categories'])} categories, {total_tools} unique tools.")
    print(f"Verification breakdown: {json.dumps(counts, sort_keys=True)}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
