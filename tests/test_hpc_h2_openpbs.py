from __future__ import annotations

import json
import subprocess
from pathlib import Path

import pytest

REPO_ROOT = Path(__file__).resolve().parent.parent
FIXTURE_DIR = REPO_ROOT / "tests" / "fixtures" / "hpc" / "h2"
LAB_DIR = REPO_ROOT / "labs" / "openpbs-single-host"


def test_h2_pinned_openpbs_fixtures_present_and_consistent() -> None:
    version_text = (FIXTURE_DIR / "qstat_version.txt").read_text(encoding="utf-8")
    assert "23.06.06" in version_text

    queues = json.loads((FIXTURE_DIR / "qstat_queues.json").read_text(encoding="utf-8"))
    assert "workq" in queues["Queue"]
    assert queues["pbs_version"] == "23.06.06"

    nodes = json.loads((FIXTURE_DIR / "pbsnodes_single_host.json").read_text(encoding="utf-8"))
    assert nodes["nodes"]["pbs-lab-01"]["resources_available"]["ncpus"] == 16

    jobs = json.loads((FIXTURE_DIR / "qstat_jobs_lifecycle.json").read_text(encoding="utf-8"))
    states = {v["job_state"] for v in jobs["Jobs"].values()}
    assert states == {"Q", "R", "F"}

    failed = json.loads((FIXTURE_DIR / "qstat_finished_failed.json").read_text(encoding="utf-8"))
    assert len(failed["Jobs"]) == 3

    ambiguous = json.loads(
        (FIXTURE_DIR / "ambiguous_timeout_reconcile.json").read_text(encoding="utf-8")
    )
    assert (
        ambiguous["Jobs"]["201.pbs-lab-01.internal"]["Variable_List"]["CUPRUM_IDEMPOTENCY_KEY"]
        == "sub-20261221-h2-ambiguous-01"
    )


def test_h2_single_host_lab_artifacts_valid() -> None:
    for fname in ["Containerfile", "pbs.conf.template", "run-lab-smoke.sh", "README.md"]:
        assert (LAB_DIR / fname).is_file(), f"Missing lab artifact: {fname}"
    containerfile = (LAB_DIR / "Containerfile").read_text(encoding="utf-8")
    assert "OPENPBS_VERSION=23.06.06" in containerfile
    smoke = (LAB_DIR / "run-lab-smoke.sh").read_text(encoding="utf-8")
    assert "CUPRUM_IDEMPOTENCY_KEY" in smoke
    assert "sudo" not in smoke


def test_cuprum_cli_hpc_scheduler_handles_missing_pbs_gracefully() -> None:
    bin_candidates = [
        Path("/mnt/d/Packages/target-linux/debug/cuprum"),
        REPO_ROOT / "core" / "rust" / "target" / "debug" / "cuprum",
    ]
    cuprum_bin = next((p for p in bin_candidates if p.exists()), None)
    if cuprum_bin is None:
        pytest.skip("Built cuprum debug binary not present at default target paths")

    proc = subprocess.run(
        [str(cuprum_bin), "hpc", "scheduler", "invalid-subcmd"],
        capture_output=True,
        text=True,
    )
    assert proc.returncode != 0
    assert "Usage: cuprum hpc scheduler" in proc.stderr
