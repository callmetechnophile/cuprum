from __future__ import annotations

import json
import subprocess
from pathlib import Path

import pytest

REPO_ROOT = Path(__file__).resolve().parent.parent
FIXTURE_DIR = REPO_ROOT / "tests" / "fixtures" / "hpc" / "h4"


def test_h4_execution_and_provenance_fixtures_consistent() -> None:
    valid = json.loads((FIXTURE_DIR / "exec_valid_verilator.json").read_text(encoding="utf-8"))
    assert "@sha256:" in valid["image_ref"]
    assert valid["policy"]["rootless"] is True
    assert valid["policy"]["privileged"] is False
    assert valid["request_gpu"] is False
    assert valid["request_mpi"] is False

    prov = json.loads((FIXTURE_DIR / "provenance_multinode_cpu.json").read_text(encoding="utf-8"))
    assert prov["pbs_job_id"] == valid["allocation"]["pbs_job_id"]
    assert len(prov["assigned_vnodes"]) == 2
    assert prov["cleanup_executed"] is True


def test_h4_adversarial_fixtures_present() -> None:
    for name in [
        "exec_unpinned_tag_invalid.json",
        "exec_privileged_invalid.json",
        "exec_no_pbs_allocation_invalid.json",
        "exec_overcommit_invalid.json",
        "exec_gpu_mpi_disabled_invalid.json",
    ]:
        assert (FIXTURE_DIR / name).is_file(), f"Missing adversarial fixture: {name}"


def test_cuprum_cli_h4_exec_in_pbs_rejects_unpinned_or_privileged_spec() -> None:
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
            "exec-in-pbs",
            "--spec",
            str(FIXTURE_DIR / "exec_unpinned_tag_invalid.json"),
            "--plan-only",
        ],
        capture_output=True,
        text=True,
    )
    assert proc.returncode != 0
