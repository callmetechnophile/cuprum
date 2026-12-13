"""Validate Cuprum electronics tool registry manifests against JSON Schema Draft 2020-12."""

from __future__ import annotations

import json
import sys
from pathlib import Path
from typing import Any

from jsonschema import Draft202012Validator


REGISTRY_DIR = Path(__file__).resolve().parents[1]
SCHEMA_PATH = REGISTRY_DIR / "schema" / "tool-registry.schema.json"
DATA_DIR = REGISTRY_DIR / "data"

FORBIDDEN_EXTERNAL_TOOLS = {"ansys", "comsol"}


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
