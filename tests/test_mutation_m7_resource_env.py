from __future__ import annotations

import json
import os
import socket
import subprocess
import time
from pathlib import Path

import pytest


REPO_ROOT = Path(__file__).resolve().parents[1]


def _resolve_cuprum_bin() -> Path:
    env_bin = os.environ.get("CUPRUM_BIN")
    if env_bin and Path(env_bin).exists():
        return Path(env_bin)
    target_dir = Path(os.environ.get("CARGO_TARGET_DIR", "/mnt/d/Packages/target-linux"))
    cand = target_dir / "debug" / "cuprum"
    if cand.exists():
        return cand
    local = REPO_ROOT / "core" / "rust" / "target" / "debug" / "cuprum"
    if local.exists():
        return local
    pytest.skip("cuprum binary not built")
    raise AssertionError("unreachable")


def test_m7_env_e2e_cli_and_immutable_resize_rejection(tmp_path: Path) -> None:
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

        run_cli("--project", "n", "env-proj")

        plan = json.loads(
            run_cli("env", "plan", "--tool", "verilator", "--cpu", "2", "--runtime", "local_process").stdout
        )
        assert plan["admitted"] is True
        assert plan["resource_view"]["requested"]["cpu_cores"] == 2
        assert plan["resource_view"]["scheduler_allocated"]["cpu_cores"]["quality"] == "unknown"

        opened = json.loads(
            run_cli(
                "--project",
                "o",
                "env-proj",
                "--env-open",
                "verilator",
                "--cpu",
                "2",
                "--mem-mb",
                "512",
                "--runtime",
                "local_process",
            ).stdout
        )
        assert opened["state"] == "active"
        env_id = opened["env_id"]

        # Live resize must fail closed with clear immutable explanation
        resz = run_cli("env", "resize", "--env-id", env_id, "--cpu", "4", check=False)
        assert resz.returncode != 0

        cleaned = json.loads(run_cli("env", "cleanup", "--env-id", env_id).stdout)
        assert cleaned["state"] == "cleaned_up"

        audits = json.loads(run_cli("env", "audit").stdout)
        kinds = [e["event_kind"] for e in audits["events"]]
        assert "resize_rejected_immutable" in kinds
        assert "environment_cleaned_up" in kinds
    finally:
        daemon.terminate()
        daemon.wait(timeout=5)
