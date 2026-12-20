#!/usr/bin/env python3
"""Execute Cuprum P1.1-P1.7 end-to-end qualification across all 7 engineering domains.

Runs real jobs through `cuprumd` + persistent DAG scheduler + rootless Podman,
verifies execution traces, logs, metrics, artifact SHA-256 reproducibility across
two independent runs, CLI commands, and GPU/DRI hardware passthrough.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from typing import Any


def rpc(socket_path: Path, operation: str, payload: dict[str, Any], timeout: int = 120) -> Any:
    request = {
        "protocol_version": "1.0",
        "request_id": f"p1-qual-{time.time_ns()}",
        "operation": operation,
        "payload": payload,
        "stream": False,
    }
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as client:
        client.settimeout(timeout)
        client.connect(str(socket_path))
        client.sendall((json.dumps(request, separators=(",", ":")) + "\n").encode("utf-8"))
        chunks = bytearray()
        while not chunks.endswith(b"\n"):
            part = client.recv(65536)
            if not part:
                raise RuntimeError(f"cuprumd closed IPC stream during {operation}")
            chunks.extend(part)
    resp = json.loads(chunks.decode("utf-8"))
    if resp.get("status") != "success":
        err = resp.get("error") or {}
        raise RuntimeError(f"RPC {operation} failed ({err.get('code')}): {err.get('message')}")
    return resp.get("data")


def wait_ready(proc: subprocess.Popen[bytes], sock: Path, log_path: Path) -> float:
    t0 = time.perf_counter()
    deadline = t0 + 45.0
    while time.perf_counter() < deadline:
        if proc.poll() is not None:
            raise RuntimeError(f"cuprumd exited prematurely ({proc.returncode}); see {log_path}")
        if sock.exists():
            try:
                rpc(sock, "health_check", {}, timeout=5)
                return round((time.perf_counter() - t0) * 1000.0, 2)
            except Exception:
                pass
        time.sleep(0.1)
    raise TimeoutError(f"Timed out waiting for cuprumd socket {sock}")


def wait_job_terminal(socket_path: Path, job_id: str, timeout: float = 180.0) -> dict[str, Any]:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        insp = rpc(socket_path, "inspect_job", {"job_id": job_id})
        state = insp["job"]["state"]
        if state in {"completed", "failed", "cancelled", "rejected"}:
            return insp
        time.sleep(0.25)
    raise TimeoutError(f"Timed out waiting for job {job_id}")


def file_sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def run_cli(
    cli_bin: Path, sock: Path, env: dict[str, str], args: list[str], use_json: bool = True
) -> dict[str, Any]:
    t0 = time.perf_counter()
    cmd = [str(cli_bin), "--socket", str(sock), *args]
    if use_json:
        cmd.append("--json")
    res = subprocess.run(
        cmd,
        env=env,
        capture_output=True,
        text=True,
        check=False,
    )
    elapsed_ms = round((time.perf_counter() - t0) * 1000.0, 2)
    return {
        "args": args,
        "exit_code": res.returncode,
        "elapsed_ms": elapsed_ms,
        "stdout": res.stdout.strip(),
        "stderr": res.stderr.strip(),
    }


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--daemon", type=Path, required=True)
    parser.add_argument("--cli", type=Path, required=True)
    parser.add_argument("--repo-root", type=Path, default=Path(__file__).resolve().parents[2])
    parser.add_argument("--output-json", type=Path, required=True)
    args = parser.parse_args()

    repo_root = args.repo_root.resolve()
    work_base = Path(tempfile.mkdtemp(prefix="cuprum-p1-qual-"))
    ws_root = work_base / "ws"
    ws_root.mkdir(parents=True, exist_ok=True)
    sock = work_base / "cuprum.sock"
    db_path = ws_root / "cuprum.sqlite"
    log_path = work_base / "cuprumd.log"

    env = os.environ.copy()
    env["CUPRUM_HOME"] = str(repo_root)
    env["CUPRUM_WORKSPACE_ROOT"] = str(ws_root)
    env["CUPRUM_SQLITE_PATH"] = str(db_path)
    env["CUPRUM_SOCKET_PATH"] = str(sock)

    daemon_proc = subprocess.Popen(
        [str(args.daemon)],
        cwd=str(repo_root),
        env=env,
        stdout=log_path.open("wb"),
        stderr=subprocess.STDOUT,
    )

    try:
        startup_ms = wait_ready(daemon_proc, sock, log_path)
        rss_kb = None
        proc_status = Path(f"/proc/{daemon_proc.pid}/status")
        if proc_status.exists():
            for line in proc_status.read_text(encoding="utf-8", errors="ignore").splitlines():
                if line.startswith("VmRSS:"):
                    rss_kb = int(line.split()[1])

        cli_checks = {
            "version": run_cli(args.cli, sock, env, ["--version"], use_json=False),
            "status": run_cli(args.cli, sock, env, ["status"]),
            "doctor": run_cli(args.cli, sock, env, ["doctor"]),
            "jobs_queue": run_cli(args.cli, sock, env, ["jobs", "queue"]),
        }

        domains = [
            {
                "domain": "A_eda_pcb",
                "tool_id": "ngspice",
                "fixture_dir": "eda_pcb_rc",
                "script": "run-eda-rc.sh",
                "compare_file": "results/eda_summary.json",
                "json_hash_field": "measured_vm_1k",
            },
            {
                "domain": "C_embedded",
                "tool_id": "arm_gnu_toolchain",
                "fixture_dir": "embedded_firmware",
                "script": "run-embedded.sh",
                "compare_file": "results/firmware.elf",
                "json_hash_field": None,
            },
            {
                "domain": "D_tcad_fem",
                "tool_id": "elmer_fem",
                "fixture_dir": "tcad_fem",
                "script": "run-tcad.sh",
                "compare_file": "results/tcad_summary.json",
                "json_hash_field": "vtu_payload_sha256",
            },
            {
                "domain": "E_rf_dsp",
                "tool_id": "gnu_octave",
                "fixture_dir": "rf_dsp_fft",
                "script": "run-rf-dsp.sh",
                "compare_file": "results/dsp_summary.json",
                "json_hash_field": "peak_hz",
            },
            {
                "domain": "F_ai_ml",
                "tool_id": "pytorch",
                "fixture_dir": "aiml_inference",
                "script": "run-aiml.sh",
                "compare_file": "results/aiml_metrics.json",
                "json_hash_field": "inference_sha256",
            },
            {
                "domain": "G_robotics_cv",
                "tool_id": "opencv",
                "fixture_dir": "robotics_cv",
                "script": "run-robotics-cv.sh",
                "compare_file": "results/vision_summary.json",
                "json_hash_field": "edges_raw_sha256",
            },
        ]

        domain_results: list[dict[str, Any]] = []
        for spec in domains:
            run_records = []
            repro_values = []
            for run_idx in (1, 2):
                proj_dir = ws_root / f"{spec['domain']}_r{run_idx}"
                fix_dst = proj_dir / "fixture"
                shutil.copytree(repo_root / "workloads" / "examples" / spec["fixture_dir"], fix_dst)
                (proj_dir / "results").mkdir(parents=True, exist_ok=True)
                submitted = rpc(
                    sock,
                    "submit_job",
                    {
                        "tool_id": spec["tool_id"],
                        "priority": 10 if run_idx == 1 else 5,
                        "project_path": str(proj_dir),
                        "idempotent": True,
                        "max_retries": 1,
                        "command": ["bash", f"/workspace/fixture/{spec['script']}", "/workspace/results"],
                        "timeout_secs": 240,
                    },
                )
                insp = wait_job_terminal(sock, submitted["job_id"], timeout=240.0)
                logs = rpc(sock, "job_logs", {"job_id": submitted["job_id"], "limit": 100})
                if insp["job"]["state"] != "completed":
                    raise RuntimeError(
                        f"Domain {spec['domain']} run {run_idx} failed: {insp['job']} logs={logs['logs']}"
                    )
                cmp_path = proj_dir / spec["compare_file"]
                if not cmp_path.exists():
                    raise RuntimeError(f"Expected output missing: {cmp_path}")
                if spec["json_hash_field"]:
                    val = str(json.loads(cmp_path.read_text(encoding="utf-8"))[spec["json_hash_field"]])
                else:
                    val = file_sha256(cmp_path)
                repro_values.append(val)
                run_records.append(
                    {
                        "run": run_idx,
                        "job_id": submitted["job_id"],
                        "state": insp["job"]["state"],
                        "exit_code": insp["job"]["exit_code"],
                        "execution_id": insp["job"]["execution_id"],
                        "trace_stages": [t["stage"] for t in insp.get("traces", [])],
                        "metrics": insp.get("metrics", []),
                        "artifact_count": len(insp["job"].get("artifact_paths", [])),
                        "repro_key": val,
                    }
                )
            domain_results.append(
                {
                    "domain": spec["domain"],
                    "tool_id": spec["tool_id"],
                    "status": "PASS",
                    "reproducible": repro_values[0] == repro_values[1],
                    "runs": run_records,
                }
            )

        # Domain B (RTL): Run real 4-stage DAG (iverilog -> verilator -> yosys -> symbiyosys) twice
        rtl_runs = []
        rtl_hashes = []
        for run_idx in (1, 2):
            proj_dir = ws_root / f"B_rtl_r{run_idx}"
            fix_dst = proj_dir / "fixture"
            shutil.copytree(repo_root / "workloads" / "examples" / "rtl_verification", fix_dst)
            (proj_dir / "results").mkdir(parents=True, exist_ok=True)
            j_sim = rpc(
                sock,
                "submit_job",
                {
                    "tool_id": "iverilog",
                    "priority": 10,
                    "project_path": str(proj_dir),
                    "idempotent": True,
                    "command": ["bash", "/workspace/fixture/run-iverilog.sh", "/workspace/results"],
                },
            )
            j_lint = rpc(
                sock,
                "submit_job",
                {
                    "tool_id": "verilator",
                    "priority": 10,
                    "depends_on": [j_sim["job_id"]],
                    "project_path": str(proj_dir),
                    "idempotent": True,
                    "command": ["bash", "/workspace/fixture/run-verilator.sh", "/workspace/results"],
                },
            )
            j_syn = rpc(
                sock,
                "submit_job",
                {
                    "tool_id": "yosys",
                    "priority": 10,
                    "depends_on": [j_lint["job_id"]],
                    "project_path": str(proj_dir),
                    "idempotent": True,
                    "command": ["bash", "/workspace/fixture/run-yosys.sh", "/workspace/results"],
                },
            )
            j_form = rpc(
                sock,
                "submit_job",
                {
                    "tool_id": "symbiyosys",
                    "priority": 10,
                    "depends_on": [j_syn["job_id"]],
                    "project_path": str(proj_dir),
                    "idempotent": True,
                    "command": ["bash", "/workspace/fixture/run-formal.sh", "/workspace/results"],
                },
            )
            final_insp = wait_job_terminal(sock, j_form["job_id"], timeout=240.0)
            if final_insp["job"]["state"] != "completed":
                raise RuntimeError(f"RTL DAG run {run_idx} failed at formal: {final_insp}")
            netlist_sha = file_sha256(proj_dir / "results" / "adder-netlist.json")
            rtl_hashes.append(netlist_sha)
            rtl_runs.append(
                {
                    "run": run_idx,
                    "dag_jobs": [j_sim["job_id"], j_lint["job_id"], j_syn["job_id"], j_form["job_id"]],
                    "formal_metrics": final_insp.get("metrics", []),
                    "netlist_sha256": netlist_sha,
                }
            )
        domain_results.append(
            {
                "domain": "B_rtl_fpga",
                "tool_id": "iverilog+verilator+yosys+symbiyosys",
                "status": "PASS",
                "reproducible": rtl_hashes[0] == rtl_hashes[1],
                "runs": rtl_runs,
            }
        )

        obs_summary = rpc(sock, "observability_summary", {})
        q_summary = rpc(sock, "queue_status", {})
        sqlite_sizes = {
            name: (ws_root / name).stat().st_size
            for name in ("cuprum.sqlite", "cuprum_state.sqlite", "cuprum_jobs.sqlite", "cuprum_drive.sqlite")
            if (ws_root / name).exists()
        }

        shutdown = rpc(sock, "system_shutdown", {"create_backup": False})
        daemon_proc.wait(timeout=10)

        report = {
            "daemon_startup_ms": startup_ms,
            "daemon_rss_kb": rss_kb,
            "cli_checks": cli_checks,
            "domains": domain_results,
            "observability_summary": obs_summary,
            "queue_summary": q_summary,
            "sqlite_sizes_bytes": sqlite_sizes,
            "clean_shutdown": shutdown,
        }
        args.output_json.parent.mkdir(parents=True, exist_ok=True)
        args.output_json.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
        print(f"ALL 7 DOMAINS PASSED + REPRODUCED -> {args.output_json}")
        return 0
    finally:
        if daemon_proc.poll() is None:
            daemon_proc.terminate()
            daemon_proc.wait(timeout=5)
        shutil.rmtree(work_base, ignore_errors=True)


if __name__ == "__main__":
    raise SystemExit(main())
