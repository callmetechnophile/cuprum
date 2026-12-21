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


def test_m4_device_doc_and_invalid_cli_flags() -> None:
    cuprum_bin = _resolve_cuprum_bin()
    doc = REPO_ROOT / "docs" / "architecture" / "device-discovery-registry.md"
    assert doc.exists()
    text = doc.read_text(encoding="utf-8")
    assert "ProbeField<T>" in text and "permission_denied" in text

    help_res = subprocess.run(
        [str(cuprum_bin), "--help"],
        check=True,
        capture_output=True,
        text=True,
    )
    assert "--device ls" in help_res.stdout and "--config [--human | --json]" in help_res.stdout

    for bad_args in [
        ["--device"],
        ["--device", "bogus"],
        ["--device", "ls", "--bogus"],
        ["--config", "--bogus"],
    ]:
        bad = subprocess.run(
            [str(cuprum_bin), *bad_args],
            capture_output=True,
            text=True,
        )
        assert bad.returncode != 0, f"expected non-zero exit for {bad_args}"


def test_m4_device_and_config_e2e_cli_over_cuprum_ipc(tmp_path: Path) -> None:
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

        cfg = json.loads(run_cli("--config").stdout)
        assert cfg["schema_version"] == 1
        assert cfg["origin"] == "local"
        assert cfg["ram"]["technology"]["status"] in (
            "permission_denied",
            "not_exposed",
            "available",
            "unavailable",
            "unknown",
        )
        assert len(cfg["storage"]) >= 1

        cfg_human = json.loads(run_cli("--config", "--human").stdout)
        assert "Host:" in cfg_human["human_summary"]

        devs = json.loads(run_cli("--device", "ls").stdout)
        assert len(devs["devices"]) >= 1
        assert devs["devices"][0]["origin"] == "local"
    finally:
        daemon.terminate()
        daemon.wait(timeout=5)
