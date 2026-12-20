"""Version-aware Google Colab CLI adapter mapped to official google-colab-cli commands.

Verified official commands (google-colab-cli):
  colab --version, colab --help, colab auth, colab new, colab run,
  colab exec, colab sessions, colab upload, colab download, colab log, colab stop
(plus `colab ls` when advertised by the installed CLI `--help` output).

Never invents unsupported subcommands, never substitutes unrelated commands,
never assumes nested Podman inside Colab, and never logs credentials.
"""

from __future__ import annotations

import hashlib
import inspect
import json
import os
import re
import shutil
import subprocess
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, Protocol

from cuprum_api.authentication import redact_sensitive_text

_SEMVER_RE = re.compile(r"(\d+)\.(\d+)\.(\d+)")
MIN_SUPPORTED_COLAB_CLI = (0, 1, 0)


class ColabAdapterError(RuntimeError):
    """Base error for Google Colab CLI operations."""


class ColabCliNotFoundError(ColabAdapterError):
    """Raised when the official `colab` CLI binary is not installed."""


class UnsupportedColabCliVersionError(ColabAdapterError):
    """Raised when the installed `colab` CLI version is unsupported or invalid."""


class UnsupportedColabCapabilityError(ColabAdapterError):
    """Raised when the installed CLI does not advertise a requested subcommand."""


class ColabAuthenticationError(ColabAdapterError):
    """Raised when Colab CLI authentication fails or is unauthenticated."""


class ColabTimeoutError(ColabAdapterError):
    """Raised when a Colab CLI operation exceeds its timeout."""


class ColabSessionInterruptedError(ColabAdapterError):
    """Raised when an active Colab session is interrupted or disconnected."""


@dataclass(slots=True)
class CliResult:
    returncode: int
    stdout: str
    stderr: str


class CliRunner(Protocol):
    def run(self, args: list[str], timeout: float = 60.0) -> CliResult: ...


class SubprocessCliRunner:
    def run(
        self,
        args: list[str],
        timeout: float = 60.0,
        env_overrides: dict[str, str] | None = None,
    ) -> CliResult:
        try:
            proc_env = None
            if env_overrides:
                proc_env = os.environ.copy()
                proc_env.update(env_overrides)
            proc = subprocess.run(
                args,
                capture_output=True,
                text=True,
                timeout=timeout,
                env=proc_env,
                check=False,
            )
            return CliResult(returncode=proc.returncode, stdout=proc.stdout, stderr=proc.stderr)
        except subprocess.TimeoutExpired as exc:
            raise ColabTimeoutError(
                f"Colab CLI command timed out after {timeout}s: {' '.join(args[:3])}"
            ) from exc
        except OSError as exc:
            raise ColabCliNotFoundError(f"Failed to execute Colab CLI: {exc}") from exc


@dataclass(slots=True)
class ColabRuntimeSpec:
    session_name: str
    accelerator: str = "cpu"
    gpu_model: str | None = None
    gpu_vram_mb: int | None = None
    tpu_type: str | None = None
    high_mem: bool = False
    connected: bool = False


@dataclass(slots=True)
class ColabJobResult:
    session_name: str
    exit_code: int
    stdout: str
    stderr: str
    retrieved_artifacts: list[str] = field(default_factory=list)


class GoogleColabCliAdapter:
    """Version-aware adapter around official `google-colab-cli` with per-account config isolation."""

    def __init__(
        self,
        runner: CliRunner | None = None,
        cli_bin: str = "colab",
        *,
        account_id: str | None = None,
        config_root: Path | None = None,
        auth_mode: str | None = None,
    ) -> None:
        self._runner: CliRunner = runner or SubprocessCliRunner()
        self._cli_bin = cli_bin
        self._account_id = account_id
        self._config_root = config_root
        self._auth_mode = auth_mode
        self._cached_capabilities: set[str] | None = None
        self._cached_subcommand_flags: dict[str, set[str]] = {}

    def _account_config_dir(self) -> Path | None:
        if not self._account_id:
            return None
        acct_hash = hashlib.sha256(self._account_id.strip().lower().encode("utf-8")).hexdigest()[:16]
        base = self._config_root or (
            Path(os.environ.get("XDG_CONFIG_HOME", str(Path.home() / ".config")))
            / "cuprum"
            / "colab_accounts"
        )
        acct_cfg = base / acct_hash
        acct_cfg.mkdir(parents=True, exist_ok=True)
        if os.name != "nt":
            os.chmod(acct_cfg, 0o700)
        return acct_cfg

    def _isolated_env(self) -> dict[str, str] | None:
        acct_cfg = self._account_config_dir()
        if acct_cfg is None:
            return None
        return {"XDG_CONFIG_HOME": str(acct_cfg), "COLAB_CONFIG_DIR": str(acct_cfg)}

    def _effective_auth_mode(self) -> str | None:
        if self._auth_mode in {"oauth2", "adc"}:
            return self._auth_mode
        acct_cfg = self._account_config_dir()
        if acct_cfg is not None:
            mode_file = acct_cfg / "cuprum_auth_mode.json"
            if mode_file.is_file():
                try:
                    raw = json.loads(mode_file.read_text(encoding="utf-8")).get("auth_mode")
                    if raw in {"oauth2", "adc"}:
                        return str(raw)
                except (OSError, json.JSONDecodeError):
                    pass
        return None

    def _persist_auth_mode(self, auth_mode: str) -> None:
        self._auth_mode = auth_mode
        acct_cfg = self._account_config_dir()
        if acct_cfg is not None:
            mode_file = acct_cfg / "cuprum_auth_mode.json"
            mode_file.write_text(json.dumps({"auth_mode": auth_mode}) + "\n", encoding="utf-8")
            if os.name != "nt":
                os.chmod(mode_file, 0o600)

    def _cmd(self, subcommand: str) -> list[str]:
        mode = self._effective_auth_mode()
        if mode == "adc":
            return [self._cli_bin, "--auth", "adc", subcommand]
        return [self._cli_bin, subcommand]

    def _exec_runner(self, args: list[str], *, timeout: float) -> CliResult:
        iso_env = self._isolated_env()
        if iso_env is not None:
            try:
                sig = inspect.signature(self._runner.run)
                if "env_overrides" in sig.parameters:
                    return self._runner.run(args, timeout=timeout, env_overrides=iso_env)  # type: ignore[call-arg]
            except (TypeError, ValueError):
                pass
        return self._runner.run(args, timeout=timeout)

    def detect_cli(self) -> str | None:
        if isinstance(self._runner, SubprocessCliRunner):
            found = shutil.which(self._cli_bin)
            if found:
                return found
            if self._cli_bin == "colab":
                fallback = Path("/opt/cuprum/venv/bin/colab")
                if fallback.is_file() and os.access(fallback, os.X_OK):
                    self._cli_bin = str(fallback)
                    return self._cli_bin
            return None
        return self._cli_bin

    def get_cli_version(self) -> tuple[int, int, int]:
        res = self._exec_runner([self._cli_bin, "version"], timeout=10.0)
        if res.returncode != 0:
            res = self._exec_runner([self._cli_bin, "--version"], timeout=10.0)
        if res.returncode != 0:
            raise UnsupportedColabCliVersionError(
                redact_sensitive_text(f"Failed to query Colab CLI version: {res.stderr or res.stdout}")
            )
        text = (res.stdout + " " + res.stderr).strip()
        match = _SEMVER_RE.search(text)
        if not match:
            raise UnsupportedColabCliVersionError(
                redact_sensitive_text(f"Could not parse semantic version from `colab version`: {text!r}")
            )
        ver = (int(match.group(1)), int(match.group(2)), int(match.group(3)))
        if ver < MIN_SUPPORTED_COLAB_CLI:
            raise UnsupportedColabCliVersionError(
                f"Colab CLI version {ver} is older than minimum {MIN_SUPPORTED_COLAB_CLI}."
            )
        return ver

    def discover_capabilities(self, *, force_refresh: bool = False) -> set[str]:
        if self._cached_capabilities is not None and not force_refresh:
            return set(self._cached_capabilities)
        res = self._exec_runner([self._cli_bin, "--help"], timeout=10.0)
        if res.returncode != 0:
            raise ColabAdapterError(
                redact_sensitive_text(f"Failed inspecting `colab --help`: {res.stderr}")
            )
        # Extract candidate subcommand tokens from help output
        known = {
            "auth",
            "new",
            "run",
            "exec",
            "sessions",
            "upload",
            "download",
            "ls",
            "log",
            "stop",
            "install",
            "version",
            "usage",
            "status",
            "logout",
        }
        # Strip CLI flag tokens (`--auth`, `-c`, etc.) before word-boundary subcommand detection
        cleaned_help = re.sub(r"(?<![A-Za-z0-9])--?[A-Za-z0-9][A-Za-z0-9_-]*", " ", res.stdout.lower())
        found = {cmd for cmd in known if re.search(rf"\b{re.escape(cmd)}\b", cleaned_help)}
        self._cached_capabilities = found
        return set(found)

    def _require_subcommand(self, subcommand: str) -> None:
        caps = self.discover_capabilities()
        if subcommand not in caps:
            raise UnsupportedColabCapabilityError(
                f"Installed Colab CLI does not advertise `{subcommand}` in `colab --help`."
            )

    def _discover_subcommand_flags(self, subcommand: str) -> set[str]:
        if subcommand in self._cached_subcommand_flags:
            return set(self._cached_subcommand_flags[subcommand])
        res = self._exec_runner([self._cli_bin, subcommand, "--help"], timeout=10.0)
        if res.returncode != 0:
            self._cached_subcommand_flags[subcommand] = set()
            return set()
        flags = set(re.findall(r"(?<!\w)(--?[A-Za-z0-9][A-Za-z0-9_-]*)", f"{res.stdout}\n{res.stderr}"))
        self._cached_subcommand_flags[subcommand] = flags
        return set(flags)

    def _run_checked(self, args: list[str], *, timeout: float = 60.0) -> CliResult:
        res = self._exec_runner(args, timeout=timeout)
        combined = f"{res.stdout}\n{res.stderr}".lower()
        if "no valid default credentials found" in combined or "could not automatically determine credentials" in combined:
            raise ColabAuthenticationError(
                redact_sensitive_text(res.stderr or res.stdout or "Colab ADC credentials not found.")
            )
        if res.returncode != 0:
            if any(
                k in combined
                for k in ("unauthenticated", "unauthorized", "invalid_grant", "login required", "401")
            ) or re.search(r"\bauth(?:entication|orization)\b", combined):
                raise ColabAuthenticationError(
                    redact_sensitive_text(res.stderr or res.stdout or "Colab authentication failed.")
                )
            if any(k in combined for k in ("interrupted", "disconnected", "session closed", "terminated")):
                raise ColabSessionInterruptedError(
                    redact_sensitive_text(res.stderr or res.stdout or "Colab session was interrupted.")
                )
        return res

    def authenticate(
        self,
        *,
        session: str | None = None,
        auth_mode: str = "oauth2",
        client_oauth_config: Path | None = None,
    ) -> bool:
        if auth_mode not in {"oauth2", "adc"}:
            raise ColabAuthenticationError(f"Unsupported auth_mode `{auth_mode}`; expected 'oauth2' or 'adc'.")
        caps = self.discover_capabilities()
        if "auth" in caps:
            cmd = [self._cli_bin, "auth", "--auth", auth_mode]
            if session:
                cmd.extend(["-s", session])
            if client_oauth_config is not None:
                cmd.extend(["-c", str(client_oauth_config)])
            res = self._run_checked(cmd, timeout=60.0)
            if res.returncode == 0:
                self._persist_auth_mode(auth_mode)
            return res.returncode == 0
        if "sessions" in caps:
            cmd = [self._cli_bin, "--auth", auth_mode]
            if client_oauth_config is not None:
                cmd.extend(["-c", str(client_oauth_config)])
            cmd.append("sessions")
            res = self._run_checked(cmd, timeout=60.0)
            if res.returncode == 0:
                self._persist_auth_mode(auth_mode)
            return res.returncode == 0
        raise UnsupportedColabCapabilityError("Installed Colab CLI exposes neither `auth` nor `sessions` verification.")

    def list_sessions(self) -> list[ColabRuntimeSpec]:
        self._require_subcommand("sessions")
        res = self._run_checked(self._cmd("sessions"), timeout=20.0)
        if res.returncode != 0:
            raise ColabAdapterError(redact_sensitive_text(f"Failed listing sessions: {res.stderr}"))

        raw = res.stdout.strip()
        if not raw:
            return []
        try:
            parsed = json.loads(raw)
            items = parsed if isinstance(parsed, list) else parsed.get("sessions", [])
            return [
                ColabRuntimeSpec(
                    session_name=str(item.get("name") or item.get("session") or item),
                    accelerator=str(item.get("accelerator", "cpu")).lower(),
                    gpu_model=item.get("gpu"),
                    gpu_vram_mb=(
                        int(item["gpu_vram_mb"])
                        if item.get("gpu_vram_mb") is not None
                        else None
                    ),
                    connected=bool(item.get("connected", True)),
                )
                for item in items
            ]
        except json.JSONDecodeError:
            sessions: list[ColabRuntimeSpec] = []
            for line in raw.splitlines():
                cleaned = line.strip()
                if not cleaned or cleaned[0] in {"╭", "╰", "├", "─", "═"}:
                    continue
                if cleaned.lower().startswith("[colab]"):
                    continue
                m_sess = re.match(
                    r"^\[([A-Za-z0-9_.-]+)\]\s+\S+(?:\s*\|\s*(.*))?$",
                    cleaned,
                )
                if m_sess:
                    sname = m_sess.group(1)
                    meta = m_sess.group(2) or ""
                    hw_match = re.search(r"Hardware:\s*([A-Za-z0-9_.-]+)", meta, re.IGNORECASE)
                    hw = hw_match.group(1) if hw_match else "CPU"
                    hw_up = hw.upper()
                    if hw_up == "CPU":
                        accel, gpu_m, tpu_t = "cpu", None, None
                    elif hw_up.startswith("V") and any(c.isdigit() for c in hw_up):
                        accel, gpu_m, tpu_t = "tpu", None, hw_up
                    else:
                        accel, gpu_m, tpu_t = "gpu", hw_up, None
                    sessions.append(
                        ColabRuntimeSpec(
                            session_name=sname,
                            accelerator=accel,
                            gpu_model=gpu_m,
                            tpu_type=tpu_t,
                            connected=True,
                        )
                    )
                    continue
                cleaned = cleaned.strip("│┃|").strip()
                tok = cleaned.split()
                if not tok:
                    continue
                first = tok[0].lower()
                if first in {"session", "sessions", "name", "id", "---", "────"} or set(first) <= {"─", "-", "="}:
                    continue
                sessions.append(ColabRuntimeSpec(session_name=tok[0], connected=True))
            return sessions

    def create_session(
        self,
        *,
        session: str | None = None,
        gpu: str | None = None,
        tpu: str | None = None,
        high_mem: bool = False,
    ) -> ColabRuntimeSpec:
        self._require_subcommand("new")
        if gpu and tpu:
            raise ColabAdapterError("Cannot request both GPU and TPU in a single Colab session.")
        cmd = self._cmd("new")
        if session:
            cmd.extend(["-s", session])
        if gpu:
            cmd.extend(["--gpu", gpu])
        if tpu:
            cmd.extend(["--tpu", tpu])
        if high_mem:
            cmd.append("--high-mem")

        res = self._run_checked(cmd, timeout=90.0)
        if res.returncode != 0:
            raise ColabAdapterError(redact_sensitive_text(f"Failed creating Colab session: {res.stderr}"))

        accel = "gpu" if gpu else ("tpu" if tpu else "cpu")
        resolved_name = session
        if not resolved_name:
            m = re.search(
                r"Creating session\s+'([A-Za-z0-9_.-]+)'|(?:session|id)\s*[:=]\s*([A-Za-z0-9_.-]+)",
                f"{res.stdout}\n{res.stderr}",
                re.IGNORECASE,
            )
            if m:
                resolved_name = m.group(1) or m.group(2)
        return ColabRuntimeSpec(
            session_name=resolved_name or "default",
            accelerator=accel,
            gpu_model=gpu,
            tpu_type=tpu,
            high_mem=high_mem,
            connected=True,
        )

    def build_bootstrap_script(self, tool_record: dict[str, Any]) -> str:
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

    def execute_script(
        self,
        script_path: Path,
        *,
        session: str | None = None,
        output_image: Path | None = None,
        env: dict[str, str] | None = None,
        timeout: float = 300.0,
    ) -> ColabJobResult:
        self._require_subcommand("exec")
        flags = self._discover_subcommand_flags("exec")
        cmd = self._cmd("exec")
        if session:
            cmd.extend(["-s", session])
        cmd.extend(["-f", str(script_path)])
        if output_image is not None:
            cmd.extend(["--output-image", str(output_image)])
        if env:
            if flags and "--env" not in flags:
                raise UnsupportedColabCapabilityError("Installed Colab CLI does not support `colab exec --env`.")
            for k, v in env.items():
                cmd.extend(["--env", f"{k}={v}"])
        if timeout != 300.0 and int(timeout) > 0 and (not flags or "--timeout" in flags):
            cmd.extend(["--timeout", str(int(timeout))])

        res = self._run_checked(cmd, timeout=timeout)
        return ColabJobResult(
            session_name=session or "default",
            exit_code=res.returncode,
            stdout=redact_sensitive_text(res.stdout),
            stderr=redact_sensitive_text(res.stderr),
        )

    def execute_notebook(
        self,
        notebook_path: Path,
        *,
        session: str | None = None,
        timeout: float = 300.0,
    ) -> ColabJobResult:
        if notebook_path.suffix.lower() != ".ipynb":
            raise ColabAdapterError(f"Expected .ipynb notebook file, got `{notebook_path.name}`.")
        return self.execute_script(notebook_path, session=session, timeout=timeout)

    def upload_file(
        self,
        local_path: Path,
        remote_path: str,
        *,
        session: str | None = None,
        user_authorized: bool = False,
    ) -> dict[str, Any]:
        if not user_authorized:
            raise PermissionError("Explicit user authorization required before transferring files to Colab.")
        self._require_subcommand("upload")
        cmd = self._cmd("upload")
        if session:
            cmd.extend(["-s", session])
        cmd.extend([str(local_path), remote_path])
        res = self._run_checked(cmd, timeout=120.0)
        if res.returncode != 0:
            raise ColabAdapterError(redact_sensitive_text(f"Colab upload failed: {res.stderr}"))
        return {
            "session": session or "default",
            "local_path": str(local_path),
            "remote_path": remote_path,
            "size_bytes": local_path.stat().st_size if local_path.exists() else 0,
        }

    def download_file(
        self,
        remote_path: str,
        local_path: Path,
        *,
        session: str | None = None,
    ) -> Path:
        self._require_subcommand("download")
        local_path.parent.mkdir(parents=True, exist_ok=True)
        cmd = self._cmd("download")
        if session:
            cmd.extend(["-s", session])
        cmd.extend([remote_path, str(local_path)])
        res = self._run_checked(cmd, timeout=120.0)
        if res.returncode != 0:
            raise ColabAdapterError(redact_sensitive_text(f"Colab download failed: {res.stderr}"))
        return local_path

    def list_remote_files(self, remote_dir: str = "/content", *, session: str | None = None) -> list[str]:
        self._require_subcommand("ls")
        cmd = self._cmd("ls")
        if session:
            cmd.extend(["-s", session])
        cmd.append(remote_dir)
        res = self._run_checked(cmd, timeout=30.0)
        if res.returncode != 0:
            raise ColabAdapterError(redact_sensitive_text(f"Colab ls failed: {res.stderr}"))
        return [line.strip() for line in res.stdout.splitlines() if line.strip()]

    def get_job_logs(
        self,
        output_path: Path,
        *,
        session: str | None = None,
        lines: int | None = None,
        log_type: str | None = None,
    ) -> Path:
        self._require_subcommand("log")
        output_path.parent.mkdir(parents=True, exist_ok=True)
        cmd = self._cmd("log")
        if session:
            cmd.extend(["-s", session])
        if lines is not None and lines > 0:
            cmd.extend(["--lines", str(int(lines))])
        if log_type:
            cmd.extend(["--type", str(log_type)])
        cmd.extend(["--output", str(output_path)])
        res = self._run_checked(cmd, timeout=30.0)
        if res.returncode != 0:
            raise ColabAdapterError(redact_sensitive_text(f"Colab log export failed: {res.stderr}"))
        return output_path

    def stop_session(self, *, session: str | None = None, stop_all: bool = False) -> None:
        self._require_subcommand("stop")
        cmd = self._cmd("stop")
        if stop_all:
            cmd.append("--all")
        elif session:
            cmd.extend(["-s", session])
        res = self._run_checked(cmd, timeout=30.0)
        if res.returncode != 0:
            raise ColabAdapterError(redact_sensitive_text(f"Colab stop failed: {res.stderr}"))

    def ensure_workspace_folder(
        self,
        remote_dir: str = "/content/CUPRUM",
        *,
        session: str | None = None,
    ) -> dict[str, Any]:
        """Idempotently creates `/content/CUPRUM` and standard subdirectories inside a Colab runtime."""
        import tempfile

        clean_dir = remote_dir.strip() or "/content/CUPRUM"
        if not re.fullmatch(r"/content/[A-Za-z0-9_.-]+(?:/[A-Za-z0-9_.-]+)*", clean_dir):
            raise ColabAdapterError(
                f"Unsafe Colab workspace path `{clean_dir}`; must stay directly under `/content/`."
            )
        subfolders = [
            f"{clean_dir}/projects",
            f"{clean_dir}/manifests",
            f"{clean_dir}/results",
        ]
        script_body = "\n".join(
            [
                "from pathlib import Path",
                f"root = Path({json.dumps(clean_dir)})",
                "for sub in ('projects', 'manifests', 'results'):",
                "    (root / sub).mkdir(parents=True, exist_ok=True)",
                "print(f'CUPRUM_COLAB_WORKSPACE_OK:{root}')",
                "",
            ]
        )
        with tempfile.NamedTemporaryFile(
            mode="w", suffix=".py", prefix="cuprum_colab_ws_", encoding="utf-8", delete=False
        ) as tf:
            tf.write(script_body)
            tmp_script = Path(tf.name)
        try:
            job = self.execute_script(tmp_script, session=session, timeout=60.0)
        finally:
            try:
                tmp_script.unlink(missing_ok=True)
            except OSError:
                pass
        if job.exit_code != 0:
            raise ColabAdapterError(
                redact_sensitive_text(
                    f"Failed creating Colab workspace `{clean_dir}` (exit={job.exit_code}): {job.stderr or job.stdout}"
                )
            )
        return {
            "created": True,
            "session": session or "default",
            "workspace_dir": clean_dir,
            "subfolders": subfolders,
        }
