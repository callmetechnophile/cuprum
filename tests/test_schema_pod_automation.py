"""Automated tests for tool-pod-spec JSON Schema, schema-driven pod generation, requirements table, and update automation."""

from __future__ import annotations

import hashlib
import json
import sys
from pathlib import Path

from jsonschema import Draft202012Validator

ROOT_DIR = Path(__file__).resolve().parents[1]
VALIDATION_DIR = ROOT_DIR / "registry" / "validation"
if str(VALIDATION_DIR) not in sys.path:
    sys.path.insert(0, str(VALIDATION_DIR))

import generate_pods_from_schema  # noqa: E402
import sync_schema_updates  # noqa: E402
import validate_registry  # noqa: E402


def test_tool_pod_schema_validates_all_137_tools_with_requirements_sizes_and_repos() -> None:
    schema_path = ROOT_DIR / "registry" / "schema" / "tool-pod-spec.schema.json"
    pods_path = ROOT_DIR / "registry" / "catalog" / "tool-pods.json"

    schema_bytes = schema_path.read_bytes()
    schema = json.loads(schema_bytes.decode("utf-8"))
    Draft202012Validator.check_schema(schema)

    doc = json.loads(pods_path.read_text(encoding="utf-8"))
    errors = list(Draft202012Validator(schema).iter_errors(doc))
    assert not errors, f"Schema validation errors: {[e.message for e in errors[:5]]}"
    assert doc["schema_sha256"] == hashlib.sha256(schema_bytes).hexdigest()
    assert doc["total_tools"] == 137
    assert len(doc["tools"]) == 137

    by_id = {t["tool_id"]: t for t in doc["tools"]}

    # All 87 APT tools must carry real measured sizes and resolved Debian 13 APT package versions
    apt_tools = [t for t in doc["tools"] if t["installation_conditions"]["method"] == "apt"]
    assert len(apt_tools) == 87
    for t in apt_tools:
        assert t["size"]["download_mb"] is not None and t["size"]["download_mb"] > 0
        assert t["size"]["container_image_mb"] is not None and t["size"]["container_image_mb"] > 77.0
        assert t["size"]["estimate_confidence"] == "high"
        apt_reqs = [r for r in t["running_requirements"]["runtime_dependencies"] if r["kind"] == "apt"]
        assert apt_reqs, f"{t['tool_id']} missing versioned apt requirements"
        assert all(r["resolved_version"] for r in apt_reqs), f"{t['tool_id']} missing resolved apt version"

    # The 12 formerly unpinned APT tools must now have verified live Debian 13 versions
    for tid in (
        "ngspice",
        "iverilog",
        "verilator",
        "yosys",
        "arm_gnu_toolchain",
        "gnu_octave",
        "z3",
        "gcc",
        "clang_llvm",
        "cmake",
        "ninja",
        "git",
    ):
        assert by_id[tid]["version"]["verification_status"] == "verified"
        assert by_id[tid]["version"]["latest_stable"]

    # Honest blockers keep pod_buildable=False and explicit blocked_reason
    for tid in ("openvaf", "saleae_logic", "apache_tvm"):
        assert by_id[tid]["pod_spec"]["pod_buildable"] is False
        assert by_id[tid]["installation_conditions"]["blocked_reason"]


def test_pods_and_requirements_table_match_schema_with_zero_drift() -> None:
    ok, drifts, manifest = generate_pods_from_schema.sync_all_pods(check_only=True)
    assert ok, f"Pod Containerfiles drifted from schema: {drifts}"
    assert manifest["total_tools"] == 137

    sync_check = sync_schema_updates.run_schema_sync(apply_updates=False)
    assert sync_check["synced"] is True
    assert sync_check["drift_detected"] is False
    assert not validate_registry.validate_registry()

    table_path = ROOT_DIR / "docs" / "tool-library" / "tool-requirements-table.md"
    text = table_path.read_text(encoding="utf-8")
    assert manifest["schema_sha256"][:12] in text
    assert "| `ngspice` |" in text
    assert "| `devsim` |" in text
    assert "| `saleae_logic` |" in text


def test_render_tool_containerfile_and_detect_schema_update_drift() -> None:
    schema_sha, doc = generate_pods_from_schema.load_validated_pod_catalog()
    ngspice = next(t for t in doc["tools"] if t["tool_id"] == "ngspice")
    rendered = generate_pods_from_schema.render_tool_containerfile(ngspice, schema_sha)
    assert f'org.cuprum.schema_sha256="{schema_sha}"' in rendered
    assert f'org.cuprum.pod_spec_sha256="{ngspice["pod_spec"]["pod_spec_sha256"]}"' in rendered
    assert "apt-get install -y --no-install-recommends ngspice" in rendered

    devsim = next(t for t in doc["tools"] if t["tool_id"] == "devsim")
    rendered_venv = generate_pods_from_schema.render_tool_containerfile(devsim, schema_sha)
    assert "/opt/cuprum/venvs/semiconductor_tcad-devsim/bin/pip install --no-cache-dir" in rendered_venv

    # Verify stamping helper detects when a simulated schema hash change differs from Containerfile
    updated_cf = generate_pods_from_schema._stamp_label_line(
        rendered,
        'LABEL org.cuprum.schema="tool-pod-spec.schema.json" org.cuprum.schema_sha256="' + ("0" * 64) + '"',
    )
    assert ("0" * 64) in updated_cf
    assert schema_sha not in updated_cf
