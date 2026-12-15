#!/usr/bin/env python3
"""Run the RTL reference workload through Cuprum's real Rust IPC/job lifecycle."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import shutil
import signal
import socket
import subprocess
import sys
import time
from pathlib import Path
from typing import Any


def rpc(socket_path: Path, operation: str, payload: dict[str, Any], timeout: int = 60) -> Any:
    request = {
        "protocol_version": "1.0",
        "request_id": f"p1-rtl-{time.time_ns()}",
        "operation": operation,
        "payload": payload,
        "stream": False,
    }
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as client:
        client.settimeout(timeout)
        client.connect(str(socket_path))
        client.sendall((json.dumps(request, separators=(",", ":")) + "\n").encode())
        chunks = bytearray()
        while not chunks.endswith(b"\n"):
            part = client.recv(65536)
            if not part:
                raise RuntimeError(f"Cuprum IPC closed before replying to {operation}")
            chunks.extend(part)
    response = json.loads(chunks.decode())
    if response.get("status") != "success":
        error = response.get("error") or {}
        raise RuntimeError(
            f"Cuprum RPC {operation} failed ({error.get('code', 'UNKNOWN')}): "
            f"{error.get('message', response)}"
        )
    return response.get("data")


def wait_for_daemon(process: subprocess.Popen[bytes], socket_path: Path, log_path: Path) -> None:
    deadline = time.monotonic() + 45
    while time.monotonic() < deadline:
        if process.poll() is not None:
            raise RuntimeError(f"cuprumd exited with {process.returncode}; see {log_path}")
        if socket_path.exists():
            try:
                rpc(socket_path, "health_check", {}, timeout=3)
                return
            except (OSError, RuntimeError, TimeoutError):
                pass
        time.sleep(0.2)
    raise TimeoutError(f"cuprumd did not become ready; see {log_path}")


def run_job(
    socket_path: Path,
    project_root: Path,
    tool_id: str,
    command: list[str],
    memory_mb: int,
    cpu_cores: float,
) -> dict[str, Any]:
    analysis = rpc(
        socket_path,
        "analyze_workload",
        {
            "tool_id": tool_id,
            "simulation_type": "rtl_reference",
            "project_path": str(project_root),
            "project_size_mb": None,
            "input_file_size_mb": 0.01,
            "mesh_elements": 1024,
            "gpu_requested": False,
            "hybrid_supported": False,
        },
    )
    routing = analysis.get("routing") or {}
    local = next(
        (option for option in routing.get("options", []) if option.get("environment") == "local"),
        None,
    )
    if not local or not local.get("compatible"):
        raise RuntimeError(f"Cuprum rejected local execution for {tool_id}: {local or routing}")

    job_id = routing.get("job_id")
    if not job_id:
        raise RuntimeError(f"Cuprum did not return a scheduled job ID for {tool_id}")

    scheduled = rpc(
        socket_path,
        "confirm_execution",
        {
            "job_id": job_id,
            "selected_environment": "local",
            "confirmed_by_user": True,
            "allow_fallback": False,
        },
    )
    if scheduled.get("state") != "queued":
        raise RuntimeError(f"Unexpected scheduled state for {tool_id}: {scheduled}")

    started = rpc(
        socket_path,
        "start_job",
        {
            "job_id": job_id,
            "command": command,
            "project_host_dir": str(project_root),
            "timeout_secs": 900,
            "memory_mb": memory_mb,
            "cpu_cores": cpu_cores,
            "explicit_privilege_grant": False,
        },
        timeout=960,
    )
    if started.get("exit_code") != 0 or started.get("state") != "completed":
        raise RuntimeError(
            f"Cuprum job {tool_id} failed: state={started.get('state')} "
            f"exit_code={started.get('exit_code')} stdout={started.get('stdout', '')[-2000:]} "
            f"stderr={started.get('stderr', '')[-2000:]}"
        )

    status = rpc(socket_path, "get_job_status", {"job_id": job_id})
    provenance = rpc(socket_path, "collect_results", {"job_id": job_id})
    if status.get("state") != "completed":
        raise RuntimeError(f"Cuprum job status did not complete for {tool_id}: {status}")
    if not isinstance(provenance, dict) or provenance.get("job_id") != job_id:
        raise RuntimeError(f"Cuprum did not persist execution provenance for {tool_id}: {provenance}")
    if provenance.get("exit_code") != 0:
        raise RuntimeError(f"Cuprum provenance records a non-zero exit for {tool_id}: {provenance}")
    return {
        "tool_id": tool_id,
        "job_id": job_id,
        "analysis": analysis,
        "scheduled": scheduled,
        "started": started,
        "status": status,
        "provenance": provenance,
    }


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--daemon", type=Path, required=True)
    parser.add_argument("--repo-root", type=Path, required=True)
    parser.add_argument("--workspace", type=Path, required=True)
    parser.add_argument("--results", type=Path, required=True)
    args = parser.parse_args()

    repo_root = args.repo_root.resolve()
    workspace = args.workspace.resolve()
    results = args.results.resolve()
    fixture = Path(__file__).resolve().parent
    socket_path = workspace / "run" / "cuprum.sock"
    log_path = results / "cuprumd.log"
    workspace.mkdir(parents=True, exist_ok=True)
    (workspace / "registry").mkdir(parents=True, exist_ok=True)
    socket_path.parent.mkdir(parents=True, exist_ok=True)
    results.mkdir(parents=True, exist_ok=True)

    env = os.environ.copy()
    env.update(
        {
            "CUPRUM_HOME": str(repo_root),
            "CUPRUM_WORKSPACE_ROOT": str(workspace),
            "CUPRUM_PROJECTS_ROOT": str(workspace / "projects"),
            "CUPRUM_RESULTS_ROOT": str(workspace / "results"),
            "CUPRUM_REGISTRY_PATH": str(repo_root / "registry/data/electronics-tools.json"),
            "CUPRUM_SQLITE_PATH": str(workspace / "registry/cuprum.sqlite"),
            "CUPRUM_SOCKET_PATH": str(socket_path),
            "CUPRUM_SHOW_STARTUP_BANNER": "0",
        }
    )

    daemon_log = log_path.open("w", encoding="utf-8")
    daemon = subprocess.Popen(
        [str(args.daemon.resolve())],
        cwd=repo_root,
        env=env,
        stdout=daemon_log,
        stderr=subprocess.STDOUT,
    )
    try:
        wait_for_daemon(daemon, socket_path, log_path)
        project = rpc(
            socket_path,
            "project_create",
            {
                "name": "rtl-reference",
                "description": "Cuprum P1.1 RTL simulation, lint, synthesis and formal verification reference workload",
                "primary_tool_id": "yosys",
            },
        )
        project_root = Path(project["root_path"]).resolve()
        for tool_id in ("iverilog", "verilator", "symbiyosys"):
            rpc(
                socket_path,
                "project_associate_tool",
                {"project": "rtl-reference", "tool_id": tool_id},
            )
        shutil.copytree(fixture, project_root, dirs_exist_ok=True, ignore=shutil.ignore_patterns("README.md", "__pycache__"))

        simulation = run_job(
            socket_path,
            project_root,
            "iverilog",
            ["bash", "-lc", "bash ./run-iverilog.sh ./outputs"],
            memory_mb=2048,
            cpu_cores=2.0,
        )
        lint = run_job(
            socket_path,
            project_root,
            "verilator",
            ["bash", "-lc", "bash ./run-verilator.sh ./outputs"],
            memory_mb=2048,
            cpu_cores=2.0,
        )
        synthesis = run_job(
            socket_path,
            project_root,
            "yosys",
            ["bash", "-lc", "bash ./run-yosys.sh ./outputs"],
            memory_mb=4096,
            cpu_cores=2.0,
        )
        formal = run_job(
            socket_path,
            project_root,
            "symbiyosys",
            ["bash", "-lc", "bash ./run-formal.sh ./outputs"],
            memory_mb=4096,
            cpu_cores=2.0,
        )

        output_root = project_root / "outputs"
        required = [
            output_root / "iverilog-version.txt",
            output_root / "verilator-version.txt",
            output_root / "yosys-version.txt",
            output_root / "simulation.log",
            output_root / "negative-control.log",
            output_root / "verilator-lint.log",
            output_root / "yosys-synthesis.log",
            output_root / "adder-netlist.json",
            output_root / "formal" / "sby-version.txt",
            output_root / "formal" / "formal.log",
            output_root / "formal" / "sby" / "PASS",
            output_root / "formal" / "sby" / "engine_0" / "logfile_basecase.txt",
            output_root / "formal" / "sby" / "engine_0" / "logfile_induction.txt",
        ]
        missing = [str(path) for path in required if not path.is_file() or path.stat().st_size == 0]
        if missing:
            raise RuntimeError(f"Cuprum job completed without required evidence files: {missing}")

        (output_root / "tool-versions.txt").write_text(
            "\\n".join(
                (output_root / name).read_text(encoding="utf-8").strip()
                for name in ("iverilog-version.txt", "verilator-version.txt", "yosys-version.txt")
            ) + "\\n" + (output_root / "formal" / "sby-version.txt").read_text(encoding="utf-8").strip() + "\\n",
            encoding="utf-8",
        )
        required.append(output_root / "tool-versions.txt")
        shutil.copytree(output_root, results / "outputs", dirs_exist_ok=True)
        project_after = rpc(socket_path, "project_get", {"project": "rtl-reference"})
        expected_tools = {"iverilog", "verilator", "yosys", "symbiyosys"}
        if not expected_tools.issubset(set(project_after.get("associated_tools", []))):
            raise RuntimeError(f"Cuprum project does not record all workload tools: {project_after}")
        manifest = {
            "qualification": "P1.1",
            "execution_owner": "cuprumd / CuprumEngine / IPC start_job",
            "project": project_after,
            "jobs": [simulation, lint, synthesis, formal],
            "artifacts": {
                str(path.relative_to(output_root)): {
                    "size_bytes": path.stat().st_size,
                    "sha256": sha256(path),
                }
                for path in required
            },
            "assertions": {
                "simulation_vectors": 5,
                "negative_control_rejected": "NEGATIVE_CONTROL_PASS" in (output_root / "negative-control.log").read_text(),
                "formal_proof_passed": "DONE (PASS" in (output_root / "formal" / "formal.log").read_text(),
            },
        }
        if not manifest["assertions"]["negative_control_rejected"]:
            raise RuntimeError("RTL negative control did not prove that the testbench detects a defect")
        if not manifest["assertions"]["formal_proof_passed"]:
            raise RuntimeError("SymbiYosys did not report a passing formal proof")
        (results / "run-manifest.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
        print(json.dumps({"project_id": project_after["project_id"], "jobs": [job["job_id"] for job in (simulation, lint, synthesis, formal)], "results": str(results)}, indent=2))
        return 0
    finally:
        if daemon.poll() is None:
            daemon.send_signal(signal.SIGTERM)
            try:
                daemon.wait(timeout=15)
            except subprocess.TimeoutExpired:
                daemon.kill()
                daemon.wait(timeout=5)
        daemon_log.close()


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except Exception as exc:
        print(f"P1.1 Cuprum workload failed: {exc}", file=sys.stderr)
        raise
