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


def test_m3_agent_doc_and_invalid_cli_flags() -> None:
    cuprum_bin = _resolve_cuprum_bin()
    doc = REPO_ROOT / "docs" / "architecture" / "agent-gateway.md"
    assert doc.exists()
    text = doc.read_text(encoding="utf-8")
    assert "AES-256-GCM" in text and "billing" in text.lower()

    help_res = subprocess.run(
        [str(cuprum_bin), "--help"],
        check=True,
        capture_output=True,
        text=True,
    )
    assert "agent creds|select|session|invoke|cancel|logs" in help_res.stdout

    for bad_args in [
        ["agent"],
        ["agent", "creds"],
        ["agent", "creds", "add", "--provider", "openai"],
        ["agent", "invoke", "--session", "s1"],
        ["agent", "cancel"],
    ]:
        bad = subprocess.run(
            [str(cuprum_bin), *bad_args],
            capture_output=True,
            text=True,
        )
        assert bad.returncode != 0, f"expected non-zero exit for {bad_args}"


def test_m3_agent_e2e_cli_lifecycle_over_cuprum_ipc(tmp_path: Path) -> None:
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
    # Allow explicit encrypted keystore fallback on headless Linux CI without D-Bus
    env["CUPRUM_ALLOW_FILE_KEYSTORE"] = "1"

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

        run_cli("--project", "n", "agent-proj", "--tool", "iverilog")
        run_cli("context", "reconcile", "--project", "agent-proj")

        raw_secret = "sk-e2e-agent-secret-value-5678"
        cred = json.loads(
            run_cli(
                "agent",
                "creds",
                "add",
                "--provider",
                "mock_test",
                "--label",
                "e2e",
                "--key",
                raw_secret,
            ).stdout
        )
        assert cred["masked_preview"] == "sk-e...5678"
        assert raw_secret not in json.dumps(cred)

        run_cli("agent", "creds", "validate", "--id", cred["credential_id"])
        run_cli(
            "agent",
            "select",
            "--project",
            "agent-proj",
            "--provider",
            "mock_test",
            "--model",
            "mock-gpt",
            "--cred",
            cred["credential_id"],
        )
        sess = json.loads(
            run_cli(
                "agent",
                "session",
                "--project",
                "agent-proj",
                "--provider",
                "mock_test",
                "--model",
                "mock-gpt",
                "--cred",
                cred["credential_id"],
            ).stdout
        )
        inv = json.loads(
            run_cli(
                "agent",
                "invoke",
                "--session",
                sess["session_id"],
                "--prompt",
                "Inspect project context",
            ).stdout
        )
        assert inv["provenance_event_id"] >= 1
        assert len(inv["context_node_ids"]) >= 1
        assert raw_secret not in json.dumps(inv)

        logs = json.loads(run_cli("agent", "logs", "--project", "agent-proj").stdout)
        assert len(logs["events"]) >= 1
        assert raw_secret not in json.dumps(logs)

        run_cli("agent", "cancel", "--session", sess["session_id"])
        run_cli("agent", "creds", "revoke", "--id", cred["credential_id"])
    finally:
        daemon.terminate()
        daemon.wait(timeout=5)
