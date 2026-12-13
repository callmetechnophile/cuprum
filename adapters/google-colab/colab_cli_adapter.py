"""Isolated Google Colab CLI adapter using official CLI/supported runtime workflows.

Does not reverse-engineer undocumented Colab endpoints and never assumes
nested Podman execution inside standard Colab runtimes.
"""

from __future__ import annotations

import json
import subprocess
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, Protocol


class ColabAdapterError(RuntimeError):
    """Raised when Colab CLI discovery, auth, bootstrap, or execution fails."""


@dataclass(slots=True)
class CliResult:
    returncode: int
    stdout: str
    stderr: str


class CliRunner(Protocol):
    def run(self, args: list[str], timeout: float = 60.0) -> CliResult: ...


class SubprocessCliRunner:
    def run(self, args: list[str], timeout: float = 60.0) -> CliResult:
        proc = subprocess.run(args, capture_output=True, text=True, timeout=timeout, check=False)
        return CliResult(returncode=proc.returncode, stdout=proc.stdout, stderr=proc.stderr)


@dataclass(slots=True)
class ColabRuntimeSpec:
    runtime_id: str
    accelerator: str  # "cpu" | "gpu" | "tpu"
    gpu_model: str | None = None
    vram_mb: int | None = None
    ram_mb: int | None = None
    connected: bool = False


@dataclass(slots=True)
class ColabJobResult:
    runtime_id: str
    exit_code: int
    stdout: str
    stderr: str
    retrieved_artifacts: list[str] = field(default_factory=list)
    checkpoints: list[str] = field(default_factory=list)


class GoogleColabCliAdapter:
    """Manages official Google Colab CLI runtime lifecycle isolated from Rust core policy."""

    def __init__(self, runner: CliRunner | None = None, cli_bin: str = "colab") -> None:
        self._runner: CliRunner = runner or SubprocessCliRunner()
        self._cli_bin = cli_bin

    def check_authentication(self) -> bool:
        res = self._runner.run([self._cli_bin, "auth", "status", "--format=json"], timeout=15.0)
        if res.returncode != 0:
            return False
        try:
            data = json.loads(res.stdout or "{}")
            return bool(data.get("authenticated", False))
        except json.JSONDecodeError:
            return False

    def discover_runtime(self) -> ColabRuntimeSpec | None:
        res = self._runner.run([self._cli_bin, "runtime", "list", "--format=json"], timeout=20.0)
        if res.returncode != 0:
            return None
        try:
            data = json.loads(res.stdout or "{}")
        except json.JSONDecodeError:
            return None
        runtimes = data.get("runtimes", [])
        if not runtimes:
            return None
        rt = runtimes[0]
        return ColabRuntimeSpec(
            runtime_id=str(rt["runtime_id"]),
            accelerator=str(rt.get("accelerator", "cpu")).lower(),
            gpu_model=rt.get("gpu_model"),
            vram_mb=rt.get("vram_mb"),
            ram_mb=rt.get("ram_mb"),
            connected=bool(rt.get("connected", False)),
        )

    def provision_runtime(self, accelerator: str = "cpu") -> ColabRuntimeSpec:
        if accelerator not in {"cpu", "gpu", "tpu"}:
            raise ColabAdapterError(f"Unsupported Colab accelerator: {accelerator}")
        res = self._runner.run(
            [self._cli_bin, "runtime", "create", "--accelerator", accelerator, "--format=json"],
            timeout=60.0,
        )
        if res.returncode != 0:
            raise ColabAdapterError(f"Failed provisioning Colab runtime ({accelerator}): {res.stderr}")
        data = json.loads(res.stdout)
        return ColabRuntimeSpec(
            runtime_id=str(data["runtime_id"]),
            accelerator=accelerator,
            gpu_model=data.get("gpu_model"),
            vram_mb=data.get("vram_mb"),
            ram_mb=data.get("ram_mb"),
            connected=True,
        )

    def build_bootstrap_script(self, tool_record: dict[str, Any]) -> str:
        """Generates a native Colab bootstrap script (never assuming nested Podman)."""
        if tool_record.get("execution", {}).get("colab_compatibility") == "unsupported":
            raise ColabAdapterError(
                f"Tool `{tool_record.get('tool_id')}` is marked unsupported in Google Colab."
            )
        install_cmd = tool_record.get("installation", {}).get("install_command")
        verify_cmd = tool_record.get("execution", {}).get("verification_command")
        lines = [
            "#!/usr/bin/env bash",
            "set -euo pipefail",
            f"# Cuprum Colab native bootstrap for {tool_record.get('tool_id')}",
        ]
        if install_cmd:
            lines.append(install_cmd)
        if verify_cmd:
            lines.append(verify_cmd)
        return "\n".join(lines) + "\n"

    def upload_inputs(
        self,
        runtime_id: str,
        files: list[Path],
        remote_dir: str,
        *,
        user_authorized: bool,
    ) -> dict[str, Any]:
        if not user_authorized:
            raise PermissionError("Explicit user authorization required before transferring files to Colab.")
        manifest = [
            {"path": str(f), "size_bytes": f.stat().st_size if f.exists() else 0}
            for f in files
        ]
        for f in files:
            res = self._runner.run(
                [self._cli_bin, "cp", str(f), f"{runtime_id}:{remote_dir}/{f.name}"],
                timeout=120.0,
            )
            if res.returncode != 0:
                raise ColabAdapterError(f"Failed uploading `{f.name}` to Colab: {res.stderr}")
        return {"runtime_id": runtime_id, "uploaded": manifest}

    def execute_script(
        self,
        runtime_id: str,
        script_path_remote: str,
        *,
        is_notebook: bool = False,
    ) -> ColabJobResult:
        subcmd = ["notebook", "run"] if is_notebook else ["exec"]
        res = self._runner.run(
            [self._cli_bin, *subcmd, "--runtime", runtime_id, script_path_remote],
            timeout=300.0,
        )
        return ColabJobResult(
            runtime_id=runtime_id,
            exit_code=res.returncode,
            stdout=res.stdout,
            stderr=res.stderr,
        )

    def retrieve_artifacts(
        self,
        runtime_id: str,
        remote_paths: list[str],
        local_dest: Path,
        *,
        checkpoint_paths: list[str] | None = None,
    ) -> ColabJobResult:
        local_dest.mkdir(parents=True, exist_ok=True)
        retrieved: list[str] = []
        checkpoints: list[str] = []

        for rpath in remote_paths:
            target = local_dest / Path(rpath).name
            res = self._runner.run(
                [self._cli_bin, "cp", f"{runtime_id}:{rpath}", str(target)],
                timeout=120.0,
            )
            if res.returncode != 0:
                raise ColabAdapterError(f"Failed retrieving artifact `{rpath}`: {res.stderr}")
            retrieved.append(str(target))

        for cpath in checkpoint_paths or []:
            target = local_dest / "checkpoints" / Path(cpath).name
            target.parent.mkdir(parents=True, exist_ok=True)
            res = self._runner.run(
                [self._cli_bin, "cp", f"{runtime_id}:{cpath}", str(target)],
                timeout=120.0,
            )
            if res.returncode != 0:
                raise ColabAdapterError(f"Failed retrieving checkpoint `{cpath}`: {res.stderr}")
            checkpoints.append(str(target))

        return ColabJobResult(
            runtime_id=runtime_id,
            exit_code=0,
            stdout="",
            stderr="",
            retrieved_artifacts=retrieved,
            checkpoints=checkpoints,
        )

    def cleanup_runtime(self, runtime_id: str) -> None:
        res = self._runner.run([self._cli_bin, "runtime", "delete", runtime_id], timeout=30.0)
        if res.returncode != 0:
            raise ColabAdapterError(f"Failed cleaning up runtime `{runtime_id}`: {res.stderr}")
