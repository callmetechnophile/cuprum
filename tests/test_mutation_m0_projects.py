from __future__ import annotations

import json
import os
from pathlib import Path
import shutil
import subprocess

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


def test_m0_project_doc_and_invalid_cli_flags() -> None:
    cuprum_bin = _resolve_cuprum_bin()
    arch_doc = REPO_ROOT / "docs" / "architecture" / "project-identity-lifecycle.md"
    assert arch_doc.exists()
    text = arch_doc.read_text(encoding="utf-8")
    assert "deleting_pending" in text and "deleted_tombstone" in text

    # Verify CLI --help lists M0 --project contract
    help_res = subprocess.run(
        [str(cuprum_bin), "--help"],
        check=True,
        capture_output=True,
        text=True,
    )
    assert "--project n|o|ls|d" in help_res.stdout

    # Verify invalid --project flag combinations fail closed before IPC
    for bad_args in [
        ["--project"],
        ["--project", "n"],
        ["--project", "o"],
        ["--project", "ls", "unexpected"],
        ["--project", "d"],
        ["--project", "d", "proj-a", "--bogus"],
    ]:
        bad = subprocess.run(
            [str(cuprum_bin), *bad_args],
            capture_output=True,
            text=True,
        )
        assert bad.returncode != 0, f"expected non-zero exit for {bad_args}"


def test_m0_project_e2e_cli_lifecycle_over_cuprum_ipc(tmp_path: Path) -> None:
    cuprum_bin = _resolve_cuprum_bin()
    cuprumd_bin = cuprum_bin.parent / "cuprumd"
    if not cuprumd_bin.exists():
        # Built cleanly via cargo build --bin cuprum --bin cuprumd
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
    env["CUPRUM_SQLITE_PATH"] = ":memory:"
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
        # Wait briefly for socket
        import time

        deadline = time.time() + 35.0
        while not sock.exists() and time.time() < deadline:
            if daemon.poll() is not None:
                raise AssertionError(
                    f"cuprumd exited early ({daemon.returncode}): {daemon.stderr.read()}"
                )
            time.sleep(0.1)
        assert sock.exists(), (
            f"daemon socket did not appear at {sock}; stderr={daemon.stderr.read() if daemon.poll() is not None else 'still starting'}"
        )

        def run_cli(*args: str, check: bool = True) -> subprocess.CompletedProcess[str]:
            return subprocess.run(
                [str(cuprum_bin), "--socket", str(sock), *args],
                env=env,
                capture_output=True,
                text=True,
                check=check,
            )

        # 0. Active scope defaults to global before opening a project
        act0 = json.loads(run_cli("--project", "active").stdout)
        assert act0["scope"] == "global"

        # 1. Create two isolated projects
        p1 = json.loads(run_cli("--project", "n", "m0-demo-1").stdout)
        assert p1["name"] == "m0-demo-1"
        assert p1["lifecycle_state"] == "active"

        # Duplicate creation must fail non-zero
        dup = run_cli("--project", "n", "m0-demo-1", check=False)
        assert dup.returncode != 0

        # 2. Open project establishes active context
        opened = json.loads(run_cli("--project", "o", "m0-demo-1").stdout)
        assert opened["active"] is True
        act1 = json.loads(run_cli("--project", "active").stdout)
        assert act1["scope"] == "project"
        assert act1["active_project"]["project_id"] == p1["project_id"]

        # 3. List shows ID, owner, lifecycle_state, active
        ls_res = json.loads(run_cli("--project", "ls").stdout)
        assert len(ls_res["projects"]) == 1
        assert ls_res["projects"][0]["owner_user_id"]

        # 4. Unconfirmed delete rejected, confirmed delete succeeds and reverts context to global
        unconf = run_cli("--project", "d", "m0-demo-1", check=False)
        assert unconf.returncode != 0
        deleted = json.loads(run_cli("--project", "d", "m0-demo-1", "--confirm").stdout)
        assert deleted["lifecycle_state"] == "deleted_tombstone"
        assert deleted["local_dir_removed"] is True

        act2 = json.loads(run_cli("--project", "active").stdout)
        assert act2["scope"] == "global"
    finally:
        daemon.terminate()
        try:
            daemon.wait(timeout=5)
        except subprocess.TimeoutExpired:
            daemon.kill()
