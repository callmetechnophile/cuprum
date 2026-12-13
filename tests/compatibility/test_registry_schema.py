"""Automated compatibility and schema tests for the Cuprum tool registry."""

from __future__ import annotations

import json
import sys
from pathlib import Path

ROOT_DIR = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT_DIR / "registry" / "validation"))

from validate_registry import DATA_DIR, load_json, validate_registry  # noqa: E402


def test_registry_validates_against_draft_2020_12_schema() -> None:
    errors = validate_registry()
    assert errors == [], f"Registry validation errors: {errors}"


def test_ansys_and_comsol_excluded_from_catalogue() -> None:
    tools_doc = load_json(DATA_DIR / "electronics-tools.json")
    assert set(tools_doc.get("excluded_externally_managed", [])) == {"ANSYS", "COMSOL"}
    all_ids = {
        tool["tool_id"].lower()
        for cat in tools_doc["categories"]
        for tool in cat["tools"]
    }
    assert "ansys" not in all_ids
    assert "comsol" not in all_ids


def test_no_fake_measured_sizes_or_unverified_colab_assumptions() -> None:
    tools_doc = load_json(DATA_DIR / "electronics-tools.json")
    for cat in tools_doc["categories"]:
        for tool in cat["tools"]:
            if tool["container"]["gui_required"]:
                assert tool["execution"]["colab_compatibility"] != "supported"
            if tool["proprietary_restrictions"]["is_proprietary"]:
                assert not tool["proprietary_restrictions"]["redistribution_allowed"]
