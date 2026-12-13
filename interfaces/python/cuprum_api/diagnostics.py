"""Read-only host environment diagnostics for Windows 11, WSL2, Python, uv, and containers."""

from __future__ import annotations

import os
import platform
import shutil
import subprocess
import sys
import tomllib
from dataclasses import asdict, dataclass, field
from pathlib import Path
from typing import Any


@dataclass(slots=True)
class PythonCandidateReport:
    path: str
    is_windows_store_alias: bool
    executable_works: bool
    version: str | None = None
    error: str | None = None


@dataclass(slots=True)
class UvDiagnostics:
    uv_available: bool
    uv_version: str | None
    config_path: str | None
    config_valid: bool | None
    config_error: str | None


@dataclass(slots=True)
class WslDiagnostics:
    wsl_exe_present: bool
    state: str  # "not_installed" | "installed_uninitialized" | "ready" | "error"
    wsl_version_output: str | None
    registered_distros: list[dict[str, Any]] = field(default_factory=list)
    debian_status: str = "missing"  # "missing" | "incompatible" | "compatible"
    detail: str = ""


@dataclass(slots=True)
class HostDiagnosticsReport:
    os_platform: str
    windows_version: str
    architecture: str
    disk_total_bytes: int
    disk_free_bytes: int
    git_available: bool
    git_version: str | None
    powershell_version: str | None
    podman_available: bool
    buildah_available: bool
    python_interpreters: list[PythonCandidateReport]
    uv: UvDiagnostics
    wsl: WslDiagnostics

    def to_dict(self) -> dict[str, Any]:
        return asdict(self)


def _run_quick(cmd: list[str], timeout: float = 5.0) -> tuple[int, str, str]:
    try:
        proc = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout, check=False)
        return proc.returncode, proc.stdout.strip(), proc.stderr.strip()
    except OSError as exc:
        return -1, "", str(exc)


def _probe_python_executable(path: str) -> PythonCandidateReport:
    is_alias = "Microsoft\\WindowsApps" in path or "Microsoft/WindowsApps" in path
    if not Path(path).exists():
        return PythonCandidateReport(
            path=path,
            is_windows_store_alias=is_alias,
            executable_works=False,
            error="Executable path does not exist on disk",
        )
    rc, out, err = _run_quick([path, "--version"])
    if rc == 0 and out:
        return PythonCandidateReport(
            path=path,
            is_windows_store_alias=is_alias,
            executable_works=not is_alias,
            version=out,
            error="Windows Store alias skipped" if is_alias else None,
        )
    return PythonCandidateReport(
        path=path,
        is_windows_store_alias=is_alias,
        executable_works=False,
        error=err or f"Exited with code {rc}",
    )


def discover_python_interpreters(extra_candidates: list[str] | None = None) -> list[PythonCandidateReport]:
    candidates: list[str] = []
    if explicit := os.environ.get("CUPRUM_PYTHON"):
        candidates.append(explicit)
    candidates.append(sys.executable)
    for name in ("python", "python3"):
        found = shutil.which(name)
        if found:
            candidates.append(found)
    for item in extra_candidates or []:
        candidates.append(item)

    seen: set[str] = set()
    reports: list[PythonCandidateReport] = []
    for cand in candidates:
        norm = str(Path(cand))
        if norm in seen:
            continue
        seen.add(norm)
        reports.append(_probe_python_executable(norm))
    return reports


def inspect_uv_configuration(uv_config_path: Path | None = None) -> UvDiagnostics:
    uv_bin = shutil.which("uv")
    uv_ver: str | None = None
    if uv_bin:
        rc, out, _ = _run_quick([uv_bin, "--version"])
        if rc == 0:
            uv_ver = out

    cfg_path = uv_config_path or (
        Path(os.environ.get("APPDATA", "")) / "uv" / "uv.toml"
        if os.name == "nt" and os.environ.get("APPDATA")
        else Path.home() / ".config" / "uv" / "uv.toml"
    )
    if not cfg_path.exists():
        return UvDiagnostics(
            uv_available=uv_bin is not None,
            uv_version=uv_ver,
            config_path=None,
            config_valid=None,
            config_error=None,
        )

    try:
        parsed = tomllib.loads(cfg_path.read_text(encoding="utf-8"))
        # uv rejects python-install-dir in uv.toml (must use UV_PYTHON_INSTALL_DIR env var)
        if "python-install-dir" in parsed:
            return UvDiagnostics(
                uv_available=uv_bin is not None,
                uv_version=uv_ver,
                config_path=str(cfg_path),
                config_valid=False,
                config_error="Unsupported key `python-install-dir` in uv.toml (use UV_PYTHON_INSTALL_DIR).",
            )
        return UvDiagnostics(
            uv_available=uv_bin is not None,
            uv_version=uv_ver,
            config_path=str(cfg_path),
            config_valid=True,
            config_error=None,
        )
    except tomllib.TOMLDecodeError as exc:
        return UvDiagnostics(
            uv_available=uv_bin is not None,
            uv_version=uv_ver,
            config_path=str(cfg_path),
            config_valid=False,
            config_error=f"TOML parse error: {exc}",
        )


def inspect_wsl_state() -> WslDiagnostics:
    if os.name != "nt":
        return WslDiagnostics(
            wsl_exe_present=False,
            state="not_applicable",
            wsl_version_output=None,
            debian_status="compatible" if Path("/etc/debian_version").exists() else "missing",
            detail="Running directly inside Linux environment.",
        )

    wsl_exe = shutil.which("wsl.exe") or (
        r"C:\Windows\System32\wsl.exe" if Path(r"C:\Windows\System32\wsl.exe").exists() else None
    )
    if not wsl_exe:
        return WslDiagnostics(
            wsl_exe_present=False,
            state="not_installed",
            wsl_version_output=None,
            debian_status="missing",
            detail="wsl.exe not found on host.",
        )

    distros: list[dict[str, Any]] = []
    try:
        import winreg

        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Lxss") as key:
            count = winreg.QueryInfoKey(key)[0]
            for i in range(count):
                sub_name = winreg.EnumKey(key, i)
                with winreg.OpenKey(key, sub_name) as sub:
                    name, _ = winreg.QueryValueEx(sub, "DistributionName")
                    ver, _ = winreg.QueryValueEx(sub, "Version")
                    base, _ = winreg.QueryValueEx(sub, "BasePath")
                    distros.append({"name": name, "version": ver, "base_path": base})
    except OSError:
        pass

    rc, out, err = _run_quick([wsl_exe, "-l", "-v"])
    clean_out = out.replace("\x00", "").strip()
    clean_err = err.replace("\x00", "").strip()

    debian_distros = [d for d in distros if str(d["name"]).lower().startswith("debian")]
    if not debian_distros:
        debian_status = "missing"
    elif any(d.get("version") == 2 for d in debian_distros):
        debian_status = "compatible"
    else:
        debian_status = "incompatible"

    if rc != 0:
        state = "installed_uninitialized" if "cannot find the path" in (clean_out + clean_err).lower() else "error"
        return WslDiagnostics(
            wsl_exe_present=True,
            state=state,
            wsl_version_output=clean_out or clean_err,
            registered_distros=distros,
            debian_status=debian_status,
            detail=clean_out or clean_err,
        )

    return WslDiagnostics(
        wsl_exe_present=True,
        state="ready",
        wsl_version_output=clean_out,
        registered_distros=distros,
        debian_status=debian_status,
        detail="WSL command responded normally.",
    )


def discover_host_diagnostics(target_drive_path: Path | None = None) -> HostDiagnosticsReport:
    anchor = target_drive_path if target_drive_path and target_drive_path.exists() else Path.cwd()
    usage = shutil.disk_usage(anchor)

    git_bin = shutil.which("git")
    git_ver = None
    if git_bin:
        rc, out, _ = _run_quick([git_bin, "--version"])
        if rc == 0:
            git_ver = out

    ps_ver = None
    ps_bin = shutil.which("pwsh") or shutil.which("powershell")
    if ps_bin:
        rc, out, _ = _run_quick([ps_bin, "-NoProfile", "-Command", "$PSVersionTable.PSVersion.ToString()"])
        if rc == 0:
            ps_ver = out

    win_ver = platform.platform()
    if os.name == "nt":
        v = sys.getwindowsversion()  # type: ignore[attr-defined]
        win_ver = f"Windows {v.major}.{v.minor} (build {v.build})"

    return HostDiagnosticsReport(
        os_platform=platform.system(),
        windows_version=win_ver,
        architecture=platform.machine(),
        disk_total_bytes=usage.total,
        disk_free_bytes=usage.free,
        git_available=git_ver is not None,
        git_version=git_ver,
        powershell_version=ps_ver,
        podman_available=shutil.which("podman") is not None,
        buildah_available=shutil.which("buildah") is not None,
        python_interpreters=discover_python_interpreters(),
        uv=inspect_uv_configuration(),
        wsl=inspect_wsl_state(),
    )
