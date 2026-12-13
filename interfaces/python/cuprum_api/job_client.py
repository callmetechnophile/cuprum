"""Workload submission, confirmation gating, lifecycle, and provenance client."""

from __future__ import annotations

import shutil
from pathlib import Path
from typing import Any

from .ipc import IpcTransport


class JobClient:
    """Routes all workload analysis, confirmation, and lifecycle calls through Rust."""

    def __init__(self, transport: IpcTransport) -> None:
        self._transport = transport

    def analyze_workload(
        self,
        tool_id: str,
        *,
        simulation_type: str | None = None,
        project_size_mb: float | None = None,
        input_file_size_mb: float | None = None,
        mesh_elements: int | None = None,
        mesh_nodes: int | None = None,
        timesteps: int | None = None,
        iterations: int | None = None,
        solver_type: str | None = None,
        numerical_precision: str | None = None,
        parallel_workers: int | None = None,
        gpu_requested: bool = False,
        hybrid_supported: bool = False,
    ) -> dict[str, Any]:
        payload = {
            "tool_id": tool_id,
            "simulation_type": simulation_type,
            "project_size_mb": project_size_mb,
            "input_file_size_mb": input_file_size_mb,
            "mesh_elements": mesh_elements,
            "mesh_nodes": mesh_nodes,
            "timesteps": timesteps,
            "iterations": iterations,
            "solver_type": solver_type,
            "numerical_precision": numerical_precision,
            "parallel_workers": parallel_workers,
            "gpu_requested": gpu_requested,
            "hybrid_supported": hybrid_supported,
        }
        return self._transport.call("analyze_workload", payload)

    def get_execution_options(self, job_id: str) -> dict[str, Any]:
        return self._transport.call("get_execution_options", {"job_id": job_id})

    def confirm_execution(
        self,
        job_id: str,
        selected_environment: str,
        *,
        confirmed_by_user: bool,
    ) -> dict[str, Any]:
        return self._transport.call(
            "confirm_execution",
            {
                "job_id": job_id,
                "selected_environment": selected_environment,
                "confirmed_by_user": confirmed_by_user,
                "allow_fallback": False,
            },
        )

    def start_job(self, job_id: str) -> dict[str, Any]:
        return self._transport.call("start_job", {"job_id": job_id})

    def complete_job(self, job_id: str, *, exit_code: int = 0) -> dict[str, Any]:
        return self._transport.call("complete_job", {"job_id": job_id, "exit_code": exit_code})

    def record_provenance(self, job_id: str, provenance: dict[str, Any]) -> dict[str, Any]:
        return self._transport.call("record_provenance", {"job_id": job_id, "provenance": provenance})

    def collect_results(self, job_id: str) -> dict[str, Any]:
        return self._transport.call("collect_results", {"job_id": job_id})

    def update_colab_capabilities(self, caps: dict[str, Any]) -> dict[str, Any]:
        return self._transport.call("update_colab_capabilities", caps)

    def get_status(self, job_id: str) -> dict[str, Any]:
        return self._transport.call("get_job_status", {"job_id": job_id})

    def cancel(self, job_id: str) -> dict[str, Any]:
        return self._transport.call("cancel_job", {"job_id": job_id})

    def download_results(self, source_dir: str | Path, destination: str | Path) -> list[Path]:
        src = Path(source_dir)
        dst = Path(destination)
        if not src.exists():
            raise FileNotFoundError(f"Result source directory does not exist: {src}")
        dst.mkdir(parents=True, exist_ok=True)
        copied: list[Path] = []
        for item in src.rglob("*"):
            if item.is_file():
                rel = item.relative_to(src)
                target = dst / rel
                target.parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(item, target)
                copied.append(target)
        return copied
