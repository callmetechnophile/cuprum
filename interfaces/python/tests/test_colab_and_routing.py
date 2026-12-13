"""Tests for Google Colab CLI adapter & Rust-enforced compute routing/hybrid policy."""

from __future__ import annotations

import json
import os
import subprocess
import sys
import uuid
from pathlib import Path
from typing import Any

import pytest

ROOT_DIR = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT_DIR))
sys.path.insert(0, str(ROOT_DIR / "adapters" / "google-colab"))

from colab_cli_adapter import (  # noqa: E402
    CliResult,
    GoogleColabCliAdapter,
)
from cuprum_api.ipc import IpcTransportError, UnixSocketTransport, WindowsNamedPipeTransport  # noqa: E402


class MockColabCliRunner:
    def __init__(self) -> None:
        self.invocations: list[list[str]] = []

    def run(self, args: list[str], timeout: float = 60.0) -> CliResult:
        self.invocations.append(args)
        if args[1:] == ["--version"]:
            return CliResult(0, "colab 0.2.1", "")
        if args[1:] == ["--help"]:
            return CliResult(0, "auth new run exec sessions upload download ls log stop", "")
        if args[1] == "auth":
            return CliResult(0, "authenticated", "")
        if args[1] == "sessions":
            return CliResult(
                0,
                json.dumps({"sessions": [{"name": "rt-t4-01", "accelerator": "gpu", "gpu": "T4"}]}),
                "",
            )
        if args[1] == "new":
            return CliResult(0, "created", "")
        if args[1] == "upload":
            return CliResult(0, "uploaded", "")
        if args[1] == "download":
            dest = Path(args[-1])
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_text("artifact-data", encoding="utf-8")
            return CliResult(0, "downloaded", "")
        if args[1] == "exec":
            return CliResult(0, "simulation finished", "")
        if args[1] == "stop":
            return CliResult(0, "stopped", "")
        return CliResult(1, "", f"unexpected command: {args}")


def test_router_rejects_incompatible_choice_and_never_falls_back_silently(tmp_path: Path) -> None:
    if os.name == "nt":
        cuprumd = ROOT_DIR / "core" / "rust" / "target" / "debug" / "cuprumd.exe"
        endpoint = rf"\\.\pipe\cuprum-colab-route-{uuid.uuid4().hex}"
    else:
        cuprumd = next(
            p
            for p in (
                ROOT_DIR / "core" / "rust" / "target" / "debug" / "cuprumd",
                ROOT_DIR / "core" / "rust" / "target" / "release" / "cuprumd",
                Path("/mnt/d/Electronics/cache/rust-target-linux/release/cuprumd"),
                Path("/usr/local/bin/cuprumd"),
            )
            if p.exists()
        )
        endpoint = str(tmp_path / "cuprum_route.sock")

    env = os.environ.copy()
    env["CUPRUM_REGISTRY_PATH"] = str(ROOT_DIR / "registry" / "data" / "electronics-tools.json")
    env["CUPRUM_SQLITE_PATH"] = str(tmp_path / "cuprum.sqlite")
    env["CUPRUM_ALLOW_TEST_COLAB_OVERRIDE"] = "1"
    env["CUPRUM_WINDOWS_PIPE" if os.name == "nt" else "CUPRUM_SOCKET_PATH"] = endpoint

    proc = subprocess.Popen(
        [str(cuprumd)], cwd=str(ROOT_DIR), env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True
    )
    assert proc.stdout is not None and "listening on" in proc.stdout.readline()
    transport = WindowsNamedPipeTransport(endpoint) if os.name == "nt" else UnixSocketTransport(endpoint)

    try:
        transport.call(
            "update_colab_capabilities",
            {
                "authenticated": True,
                "session_active": True,
                "cpu_available": True,
                "gpu_available": True,
                "gpu_model": "T4",
                "gpu_vram_mb": 15360,
                "tpu_available": False,
            },
        )
        analysis = transport.call(
            "analyze_workload",
            {"tool_id": "pytorch", "input_file_size_mb": 5000.0, "gpu_requested": True, "hybrid_supported": True},
        )
        job_id = analysis["routing"]["job_id"]
        assert analysis["routing"]["user_confirmation_required"] is True
        assert analysis["routing"]["execution_started"] is False

        # Selecting colab_tpu for unsupported PyTorch workload must be rejected by Rust policy (no silent fallback)
        with pytest.raises(IpcTransportError) as bad_choice:
            transport.call(
                "confirm_execution",
                {"job_id": job_id, "selected_environment": "colab_tpu", "confirmed_by_user": True},
            )
        assert bad_choice.value.code == "POLICY_REJECTED"
    finally:
        proc.terminate()
        proc.wait(timeout=5)


def test_mocked_colab_cli_lifecycle_and_bootstrap_rules(tmp_path: Path) -> None:
    runner = MockColabCliRunner()
    adapter = GoogleColabCliAdapter(cli_bin="colab", runner=runner)

    sessions = adapter.list_sessions()
    assert len(sessions) == 1
    assert sessions[0].gpu_model == "T4"

    script = tmp_path / "bootstrap_sim.py"
    script.write_text("print('ok')\n", encoding="utf-8")
    out_file = tmp_path / "results" / "out.csv"

    created = adapter.create_session(gpu="T4")
    adapter.upload_file(script, "/content/bootstrap_sim.py", session=created.session_name, user_authorized=True)
    res = adapter.execute_script(script, session=created.session_name)
    assert res.exit_code == 0
    adapter.download_file("/content/out.csv", out_file, session=created.session_name)
    assert out_file.read_text(encoding="utf-8") == "artifact-data"
    adapter.stop_session(session=created.session_name)


def test_hybrid_workflow_validation_via_rust_ipc(tmp_path: Path) -> None:
    if os.name == "nt":
        cuprumd = ROOT_DIR / "core" / "rust" / "target" / "debug" / "cuprumd.exe"
        endpoint = rf"\\.\pipe\cuprum-hybrid-{uuid.uuid4().hex}"
    else:
        cuprumd = next(
            p
            for p in (
                ROOT_DIR / "core" / "rust" / "target" / "debug" / "cuprumd",
                ROOT_DIR / "core" / "rust" / "target" / "release" / "cuprumd",
                Path("/mnt/d/Electronics/cache/rust-target-linux/release/cuprumd"),
                Path("/usr/local/bin/cuprumd"),
            )
            if p.exists()
        )
        endpoint = str(tmp_path / "cuprum_hyb.sock")

    env = os.environ.copy()
    env["CUPRUM_REGISTRY_PATH"] = str(ROOT_DIR / "registry" / "data" / "electronics-tools.json")
    env["CUPRUM_SQLITE_PATH"] = str(tmp_path / "cuprum.sqlite")
    env["CUPRUM_ALLOW_TEST_COLAB_OVERRIDE"] = "1"
    env["CUPRUM_WINDOWS_PIPE" if os.name == "nt" else "CUPRUM_SOCKET_PATH"] = endpoint

    proc = subprocess.Popen(
        [str(cuprumd)], cwd=str(ROOT_DIR), env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True
    )
    assert proc.stdout is not None and "listening on" in proc.stdout.readline()
    transport = WindowsNamedPipeTransport(endpoint) if os.name == "nt" else UnixSocketTransport(endpoint)

    try:
        res = transport.call(
            "validate_hybrid_workflow",
            {
                "workflow_id": "hybrid-tcad-ml",
                "stages": [
                    {
                        "stage_id": "pre",
                        "tool_id": "gmsh",
                        "environment": "local",
                        "input_files": ["a.geo"],
                        "output_files": ["a.msh"],
                        "dependencies": ["gmsh"],
                        "estimated_transfer_mb": 10.0,
                        "checkpoint_enabled": True,
                        "depends_on_stages": [],
                    },
                    {
                        "stage_id": "train",
                        "tool_id": "pytorch",
                        "environment": "colab_gpu",
                        "input_files": ["a.msh"],
                        "output_files": ["w.pt"],
                        "dependencies": ["pytorch"],
                        "estimated_transfer_mb": 20.0,
                        "checkpoint_enabled": True,
                        "depends_on_stages": ["pre"],
                    },
                ],
            },
        )
        assert res["valid"] is True
        assert res["stage_count"] == 2
    finally:
        proc.terminate()
        proc.wait(timeout=5)
