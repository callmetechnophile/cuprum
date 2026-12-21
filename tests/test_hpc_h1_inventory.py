from __future__ import annotations

import json
import subprocess
from pathlib import Path

import pytest
from jsonschema import Draft202012Validator

REPO_ROOT = Path(__file__).resolve().parent.parent
SCHEMA_PATH = REPO_ROOT / "registry" / "schema" / "hpc" / "host-inventory.schema.json"
FIXTURE_DIR = REPO_ROOT / "tests" / "fixtures" / "hpc" / "h1"


def _load_json(path: Path) -> dict:
    return json.loads(path.read_text(encoding="utf-8"))


def test_h1_host_inventory_schema_is_valid_draft_2020_12() -> None:
    schema = _load_json(SCHEMA_PATH)
    Draft202012Validator.check_schema(schema)
    assert schema["$schema"] == "https://json-schema.org/draft/2020-12/schema"


def test_valid_debian13_amd64_inventory_fixture_passes_schema() -> None:
    schema = _load_json(SCHEMA_PATH)
    validator = Draft202012Validator(schema)
    valid = _load_json(FIXTURE_DIR / "inventory_debian13_amd64_valid.json")
    validator.validate(valid)
    assert valid["read_only"] is True
    assert valid["preflight"]["overall_status"] == "ready"


def test_unknown_zero_coercion_fails_schema() -> None:
    schema = _load_json(SCHEMA_PATH)
    validator = Draft202012Validator(schema)
    bad = _load_json(FIXTURE_DIR / "inventory_unknown_zero_coercion_invalid.json")
    errors = list(validator.iter_errors(bad))
    assert errors, "Unknown resource quality must not carry coerced numeric 0"


@pytest.mark.parametrize(
    "probe_file,expected_arch",
    [
        ("probe_debian13_amd64_ready.json", "x86_64"),
        ("probe_debian13_arm64_ready.json", "aarch64"),
        ("probe_ubuntu2404_amd64_ready.json", "x86_64"),
        ("probe_rocky9_amd64_selinux_ready.json", "x86_64"),
        ("probe_fedora41_amd64_ready.json", "x86_64"),
        ("probe_arch_amd64_ready.json", "x86_64"),
        ("probe_alpine321_musl_blocked.json", "x86_64"),
        ("probe_missing_commands_blocked.json", "x86_64"),
        ("probe_permission_denied_unknown.json", "x86_64"),
        ("probe_stale_data_degraded.json", "x86_64"),
        ("probe_nfs_controller_storage_blocked.json", "x86_64"),
    ],
)
def test_h1_probe_fixture_matrix_well_formed(probe_file: str, expected_arch: str) -> None:
    probe = _load_json(FIXTURE_DIR / probe_file)
    assert probe["userspace_arch"] == expected_arch
    assert "captured_at" in probe
    assert "storage_probes" in probe


def test_cuprum_cli_hpc_inventory_emits_schema_valid_json(tmp_path: Path) -> None:
    schema = _load_json(SCHEMA_PATH)
    validator = Draft202012Validator(schema)

    bin_candidates = [
        Path("/mnt/d/Packages/target-linux/debug/cuprum"),
        REPO_ROOT / "core" / "rust" / "target" / "debug" / "cuprum",
    ]
    cuprum_bin = next((p for p in bin_candidates if p.exists()), None)
    if cuprum_bin is None:
        pytest.skip("Built cuprum debug binary not present at default target paths")

    proc = subprocess.run(
        [
            str(cuprum_bin),
            "hpc",
            "inventory",
            "--role",
            "execution",
            "--path",
            str(tmp_path),
            "--json",
        ],
        capture_output=True,
        text=True,
        check=True,
    )
    payload = json.loads(proc.stdout)
    validator.validate(payload)
    assert payload["read_only"] is True
    assert list(tmp_path.iterdir()) == [], "Read-only CLI preflight must not write to target path"
