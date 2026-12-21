from __future__ import annotations

import json
import subprocess
from pathlib import Path

import pytest

REPO_ROOT = Path(__file__).resolve().parent.parent
FIXTURE_DIR = REPO_ROOT / "tests" / "fixtures" / "hpc" / "h3"
LAB_DIR = REPO_ROOT / "labs" / "openpbs-multinode"


def test_h3_multinode_fixtures_consistent() -> None:
    healthy = json.loads((FIXTURE_DIR / "pbsnodes_multinode_healthy.json").read_text(encoding="utf-8"))
    assert len(healthy["nodes"]) == 2
    assert healthy["nodes"]["pbs-exec-01"]["Mom"] == "pbs-exec-01.internal"
    assert healthy["nodes"]["pbs-exec-02"]["Mom"] == "pbs-exec-02.internal"

    down = json.loads((FIXTURE_DIR / "pbsnodes_node_down.json").read_text(encoding="utf-8"))
    assert "down" in down["nodes"]["pbs-exec-02"]["state"]

    multi_job = json.loads((FIXTURE_DIR / "qstat_multinode_job.json").read_text(encoding="utf-8"))
    exec_vnode = multi_job["Jobs"]["301.pbs-ctrl.internal"]["exec_vnode"]
    assert "pbs-exec-01" in exec_vnode and "pbs-exec-02" in exec_vnode

    restart = json.loads((FIXTURE_DIR / "reconcile_service_restart.json").read_text(encoding="utf-8"))
    assert restart["Jobs"]["301.pbs-ctrl.internal"]["job_state"] == "F"
    assert restart["Jobs"]["302.pbs-ctrl.internal"]["job_state"] == "R"


def test_h3_disposable_multinode_lab_files_present() -> None:
    for fname in ["compose.yaml", "pbs-ctrl.conf", "pbs-mom.conf", "run-multinode-smoke.sh", "README.md"]:
        assert (LAB_DIR / fname).is_file(), f"Missing H3 lab file: {fname}"
    compose = (LAB_DIR / "compose.yaml").read_text(encoding="utf-8")
    assert "pbs-ctrl:" in compose and "pbs-exec-01:" in compose and "pbs-exec-02:" in compose
    smoke = (LAB_DIR / "run-multinode-smoke.sh").read_text(encoding="utf-8")
    assert "cluster-check" in smoke and "reconcile" in smoke
    assert "sudo" not in smoke


def test_cuprum_cli_h3_scheduler_subcommands_validate_args() -> None:
    bin_candidates = [
        Path("/mnt/d/Packages/target-linux/debug/cuprum"),
        REPO_ROOT / "core" / "rust" / "target" / "debug" / "cuprum",
    ]
    cuprum_bin = next((p for p in bin_candidates if p.exists()), None)
    if cuprum_bin is None:
        pytest.skip("Built cuprum debug binary not present at default target paths")

    proc = subprocess.run(
        [str(cuprum_bin), "hpc", "scheduler", "reconcile", "--key", "bad"],
        capture_output=True,
        text=True,
    )
    assert proc.returncode != 0
