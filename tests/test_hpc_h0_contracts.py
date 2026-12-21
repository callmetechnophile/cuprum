from __future__ import annotations

import json
from pathlib import Path

import pytest
from jsonschema import Draft202012Validator

REPO_ROOT = Path(__file__).resolve().parent.parent
SCHEMA_DIR = REPO_ROOT / "registry" / "schema" / "hpc"
FIXTURE_DIR = REPO_ROOT / "tests" / "fixtures" / "hpc" / "h0"


def _load_json(path: Path) -> dict:
    return json.loads(path.read_text(encoding="utf-8"))


@pytest.mark.parametrize(
    "schema_name",
    [
        "cluster-manifest.schema.json",
        "hpc-workload.schema.json",
        "controller-agent-protocol.schema.json",
        "hpc-persistence-entities.schema.json",
    ],
)
def test_h0_schemas_are_valid_draft_2020_12(schema_name: str) -> None:
    schema = _load_json(SCHEMA_DIR / schema_name)
    Draft202012Validator.check_schema(schema)
    assert schema["$schema"] == "https://json-schema.org/draft/2020-12/schema"


def test_cluster_manifest_valid_and_nfs_adversarial() -> None:
    schema = _load_json(SCHEMA_DIR / "cluster-manifest.schema.json")
    validator = Draft202012Validator(schema)

    valid = _load_json(FIXTURE_DIR / "cluster_manifest_valid.json")
    validator.validate(valid)

    invalid_nfs = _load_json(FIXTURE_DIR / "cluster_manifest_nfs_invalid.json")
    errors = list(validator.iter_errors(invalid_nfs))
    assert errors, "NFS controller SQLite storage must fail schema validation"


def test_workload_valid_and_unpinned_image_adversarial() -> None:
    schema = _load_json(SCHEMA_DIR / "hpc-workload.schema.json")
    validator = Draft202012Validator(schema)

    valid = _load_json(FIXTURE_DIR / "workload_valid.json")
    validator.validate(valid)
    assert valid["resource_view"]["observed_used"]["cpu_cores"]["quality"] == "unknown"
    assert valid["resource_view"]["observed_used"]["cpu_cores"]["value"] is None

    invalid = _load_json(FIXTURE_DIR / "workload_unpinned_image_invalid.json")
    errors = list(validator.iter_errors(invalid))
    assert errors, "Unpinned container image tag must fail schema validation"


def test_protocol_allowlist_and_heartbeat_validation() -> None:
    schema = _load_json(SCHEMA_DIR / "controller-agent-protocol.schema.json")
    validator = Draft202012Validator(schema)

    validator.validate(_load_json(FIXTURE_DIR / "protocol_command_valid.json"))
    validator.validate(_load_json(FIXTURE_DIR / "protocol_heartbeat_valid.json"))

    invalid_shell = _load_json(FIXTURE_DIR / "protocol_shell_exec_invalid.json")
    errors = list(validator.iter_errors(invalid_shell))
    assert errors, "Arbitrary shell execution RPC must fail schema validation"


def test_persistence_entity_validation() -> None:
    schema = _load_json(SCHEMA_DIR / "hpc-persistence-entities.schema.json")
    validator = Draft202012Validator(schema)

    validator.validate(_load_json(FIXTURE_DIR / "persistence_provenance_valid.json"))
