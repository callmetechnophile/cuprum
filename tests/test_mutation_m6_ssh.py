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


def test_m6_ssh_doc_and_invalid_cli_flags() -> None:
    cuprum_bin = _resolve_cuprum_bin()
    doc = REPO_ROOT / "docs" / "architecture" / "ssh-identity-sessions.md"
    assert doc.exists()
    text = doc.read_text(encoding="utf-8")
    assert "strict_pinned" in text and "cuprum-ssh-v1" in text

    help_res = subprocess.run(
        [str(cuprum_bin), "--help"],
        check=True,
        capture_output=True,
        text=True,
    )
    assert "--ssh <profile>" in help_res.stdout

    for bad_args in [
        ["--ssh"],
        ["--ssh", "status"],
        ["--ssh", "--bogus"],
        ["--project", "o", "p1", "--ssh"],
    ]:
        bad = subprocess.run(
            [str(cuprum_bin), *bad_args],
            capture_output=True,
            text=True,
        )
        assert bad.returncode != 0, f"expected non-zero exit for {bad_args}"


def test_m6_ssh_e2e_cli_lifecycle_over_cuprum_ipc(tmp_path: Path) -> None:
    import socket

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

        def rpc(op: str, payload: dict) -> dict:
            req = json.dumps({"protocol_version": "1.0", "request_id": f"m6-{op}", "operation": op, "payload": payload}) + "\n"
            with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as s:
                s.connect(str(sock))
                s.sendall(req.encode("utf-8"))
                data = s.recv(65536).decode("utf-8")
            return json.loads(data.splitlines()[0])

        def run_cli(*args: str, check: bool = True) -> subprocess.CompletedProcess[str]:
            return subprocess.run(
                [str(cuprum_bin), "--socket", str(sock), *args],
                env=env,
                capture_output=True,
                text=True,
                check=check,
            )

        run_cli("--project", "n", "ssh-proj")
        fp = "SHA256:47DEQpj8HBSa-_TImW-5JCeuQeRkm5NMpJWZG3hSuFU"
        assert rpc("ssh_identity_register", {"username": "ci_alice"})["status"] == "success"
        assert rpc("ssh_profile_register", {"profile_name": "lab-hpc", "hostname": "hpc.local", "port": 22, "pinned_host_key_sha256": fp})["status"] == "success"
        assert rpc("ssh_mapping_set", {"username_or_id": "ci_alice", "profile_name": "lab-hpc", "remote_os_user": "cluster_alice", "credential_mode": "ssh_agent", "credential_ref": "agent://ci"})["status"] == "success"

        # Mismatched host key must fail closed
        bad_fp = run_cli("--project", "o", "ssh-proj", "--ssh", "lab-hpc", "--user", "ci_alice", "--host-key", "SHA256:BAD", check=False)
        assert bad_fp.returncode != 0

        # Valid project-bound SSH session works
        sess = json.loads(
            run_cli("--project", "o", "ssh-proj", "--ssh", "lab-hpc", "--user", "ci_alice", "--host-key", fp, "--workdir", "/work/ssh-proj").stdout
        )
        assert sess["connectivity_mode"] == "ssh_interactive_session"
        assert sess["remote_protocol_version"] == "cuprum-ssh-v1"
        sid = sess["session_id"]

        run_cli("--ssh", "attach", "--session", sid)
        run_cli("--ssh", "detach", "--session", sid)
        run_cli("--ssh", "terminate", "--session", sid)
        audits = json.loads(run_cli("--ssh", "audit").stdout)
        assert len(audits["events"]) >= 4
    finally:
        daemon.terminate()
        daemon.wait(timeout=5)
