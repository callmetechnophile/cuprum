from __future__ import annotations

import json
import os
from pathlib import Path
import shutil
import subprocess
import time

REPO_ROOT = Path(__file__).resolve().parents[1]


def _resolve_cuprum_bin() -> Path:
    if target_dir := os.environ.get("CARGO_TARGET_DIR"):
        explicit = Path(target_dir) / "debug" / "cuprum"
        if explicit.exists():
            return explicit
    candidates = [
        p
        for p in (
            REPO_ROOT / "core" / "rust" / "target" / "debug" / "cuprum",
            Path("/mnt/d/Packages/target-linux/debug/cuprum"),
            Path(shutil.which("cuprum")) if shutil.which("cuprum") else None,
        )
        if p is not None and p.exists()
    ]
    if candidates:
        return max(candidates, key=lambda p: p.stat().st_mtime)
    raise AssertionError("missing built cuprum binary")


def test_m2_context_doc_and_invalid_cli_flags() -> None:
    cuprum_bin = _resolve_cuprum_bin()
    arch_doc = REPO_ROOT / "docs" / "architecture" / "graph-context-engine.md"
    assert arch_doc.exists()
    text = arch_doc.read_text(encoding="utf-8")
    assert "Neo4j" in text and "Memgraph" in text and "Apache AGE" in text and "SqliteGraphContextStore" in text

    help_res = subprocess.run(
        [str(cuprum_bin), "--help"],
        check=True,
        capture_output=True,
        text=True,
    )
    assert "context status|reconcile|query|traverse|tombstone|purge|export|import" in help_res.stdout

    for bad_args in [
        ["context"],
        ["context", "traverse"],
        ["context", "tombstone", "--project", "p"],
        ["context", "purge"],
        ["context", "import"],
    ]:
        bad = subprocess.run(
            [str(cuprum_bin), *bad_args],
            capture_output=True,
            text=True,
        )
        assert bad.returncode != 0, f"expected non-zero exit for {bad_args}"


def test_m2_context_e2e_cli_lifecycle_over_cuprum_ipc(tmp_path: Path) -> None:
    cuprum_bin = _resolve_cuprum_bin()
    cuprumd_bin = cuprum_bin.parent / "cuprumd"
    if not cuprumd_bin.exists():
        raise AssertionError(f"missing built cuprumd binary at {cuprumd_bin}")

    ws = tmp_path / "ws"
    home = tmp_path / "home"
    sock = tmp_path / "cuprum.sock"
    ws.mkdir(parents=True)
    home.mkdir(parents=True)
    env = os.environ.copy()
    env["HOME"] = str(home)
    env["CUPRUM_WORKSPACE_ROOT"] = str(ws)
    env["CUPRUM_PROJECTS_ROOT"] = str(ws / "projects")
    env["CUPRUM_RESULTS_ROOT"] = str(ws / "results")
    env["CUPRUM_REGISTRY_PATH"] = str(REPO_ROOT / "registry" / "data" / "electronics-tools.json")
    env["CUPRUM_SQLITE_PATH"] = str(tmp_path / "cuprum.sqlite")
    env["CUPRUM_SOCKET_PATH"] = str(sock)
    env["CUPRUM_AUTHORITATIVE_DEBIAN_OVERRIDE"] = "1"

    daemon = subprocess.Popen(
        [str(cuprumd_bin)],
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )
    try:
        deadline = time.time() + 35.0
        while time.time() < deadline and not sock.exists():
            if daemon.poll() is not None:
                raise AssertionError(
                    f"cuprumd exited early ({daemon.returncode}): {daemon.stderr.read()}"
                )
            time.sleep(0.1)
        assert sock.exists(), "cuprum.sock not created"

        def run_cli(*args: str, check: bool = True) -> subprocess.CompletedProcess[str]:
            return subprocess.run(
                [str(cuprum_bin), "--socket", str(sock), *args],
                env=env,
                capture_output=True,
                text=True,
                check=check,
            )

        run_cli("--project", "n", "ctx-demo", "--tool", "iverilog")
        run_cli("--project", "o", "ctx-demo")

        rec = json.loads(run_cli("context", "reconcile", "--project", "ctx-demo").stdout)
        assert rec["nodes_upserted"] >= 4
        assert rec["edges_upserted"] >= 3

        st = json.loads(run_cli("context", "status", "--project", "ctx-demo").stdout)
        assert st["backend"] == "sqlite_property_graph_v15"
        assert st["active_nodes"] >= 4

        q = json.loads(run_cli("context", "query", "--project", "ctx-demo", "--kind", "project").stdout)
        assert len(q["nodes"]) == 1
        root_id = q["nodes"][0]["node_id"]

        trav = json.loads(
            run_cli("context", "traverse", "--project", "ctx-demo", "--start", root_id, "--depth", "3").stdout
        )
        assert len(trav["nodes"]) >= 3

        bundle_path = tmp_path / "ctx-bundle.json"
        exp = json.loads(
            run_cli("context", "export", "--project", "ctx-demo", "--out", str(bundle_path)).stdout
        )
        assert bundle_path.exists()
        assert len(exp["sha256"]) == 64

        imp = json.loads(
            run_cli("context", "import", "--project", "ctx-demo", "--in", str(bundle_path)).stdout
        )
        assert imp["imported_records"] >= 4
    finally:
        daemon.terminate()
        daemon.wait(timeout=5)
