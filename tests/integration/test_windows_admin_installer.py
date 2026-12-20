"""Integration and verification tests for the Cuprum Windows Administrator installer,
centralized dependency manifests, PEP 668 isolated container venvs, and Rust doctor/preflight.
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
from pathlib import Path

import pytest
import yaml

ROOT_DIR = Path(__file__).resolve().parents[2]
WIN_INSTALLER_DIR = ROOT_DIR / "installer" / "windows"
DEPS_DIR = ROOT_DIR / "dependencies"
AUDIT_DIR = ROOT_DIR / "reports" / "dependency-audit"


def _find_rust_bin(name: str) -> Path | None:
    exe = f"{name}.exe" if os.name == "nt" else name
    if os.name != "nt":
        candidates = [
            Path("/usr/local/bin") / name,
            Path("/mnt/d/Electronics/cache/rust-target-linux/release") / name,
            Path("/mnt/d/Electronics/cache/rust-target-linux/debug") / name,
            ROOT_DIR / "core" / "rust" / "target" / "release" / exe,
            ROOT_DIR / "core" / "rust" / "target" / "debug" / exe,
        ]
    else:
        candidates = [
            ROOT_DIR / "core" / "rust" / "target" / "debug" / exe,
            ROOT_DIR / "core" / "rust" / "target" / "release" / exe,
        ]
    for cand in candidates:
        if cand.exists() and cand.is_file():
            return cand
    found = shutil.which(exe)
    return Path(found) if found else None


def _run_ps(script: str, timeout: int = 60) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        ["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", script],
        capture_output=True,
        text=True,
        timeout=timeout,
        check=False,
    )


def test_windows_admin_installer_modules_and_pep668_isolation() -> None:
    expected_ps1 = [
        "Install-Cuprum.ps1",
        "Elevation.ps1",
        "WslProvisioner.ps1",
        "DependencyResolver.ps1",
        "PackageInstaller.ps1",
        "Preflight.ps1",
        "InstallationLogger.ps1",
        "Recovery.ps1",
    ]
    for name in expected_ps1:
        p = WIN_INSTALLER_DIR / name
        assert p.exists(), f"Missing Windows installer module: {p}"

    # Verify PEP 668 compliance: zero --break-system-packages in installers or Containerfiles
    for cf in ROOT_DIR.glob("environments/**/Containerfile*"):
        text = cf.read_text(encoding="utf-8")
        assert "--break-system-packages" not in text, f"PEP 668 violation in {cf}"
        if "pip install" in text:
            assert (
                "VIRTUAL_ENV=/opt/cuprum/venv" in text
                or "/opt/cuprum/venv/bin/pip" in text
                or "/opt/cuprum/venvs/" in text
            ), f"Expected isolated /opt/cuprum/venv or /opt/cuprum/venvs/<cat>-<tool> in {cf}"

    prov_sh = (ROOT_DIR / "installer" / "provision-debian13.sh").read_text(encoding="utf-8")
    assert "--break-system-packages" not in prov_sh
    assert "/opt/cuprum/venv" in prov_sh

    if os.name == "nt":
        for name in expected_ps1:
            script_path = WIN_INSTALLER_DIR / name
            cmd = (
                "$errs = $null; "
                f"[void][System.Management.Automation.Language.Parser]::ParseFile('{script_path}', [ref]$null, [ref]$errs); "
                "if ($errs -and $errs.Count -gt 0) { $errs | ForEach-Object { Write-Error $_ }; exit 1 }"
            )
            res = _run_ps(cmd)
            assert res.returncode == 0, f"PowerShell syntax error in {script_path}: {res.stderr}"


def test_centralized_dependency_manifests_and_audit_reports() -> None:
    expected_deps = [
        "common-packages.yaml",
        "language-runtimes.yaml",
        "system-packages.yaml",
        "python-requirements.lock",
        "tool-dependencies.yaml",
        "dependency-conflicts.yaml",
    ]
    for fname in expected_deps:
        assert (DEPS_DIR / fname).exists(), f"Missing dependency manifest: {fname}"

    expected_reports = [
        "tool-dependency-matrix.csv",
        "tool-dependency-matrix.json",
        "common-dependency-report.md",
        "conflict-report.md",
        "unverified-tools.md",
    ]
    for fname in expected_reports:
        assert (AUDIT_DIR / fname).exists(), f"Missing dependency audit report: {fname}"

    common = yaml.safe_load((DEPS_DIR / "common-packages.yaml").read_text(encoding="utf-8"))
    common_apts = {item["package"] for item in common["common_debian_apt_packages"]}
    assert {
        "podman",
        "buildah",
        "skopeo",
        "uidmap",
        "python3-venv",
        "python3-pip",
    }.issubset(common_apts)
    # Build-time compilers must not be mandatory in the common foundation
    assert "gcc" not in common_apts
    assert "golang-go" not in common_apts
    assert common["common_python_venv"]["venv_path"] == "/opt/cuprum/venv"

    conflicts = yaml.safe_load((DEPS_DIR / "dependency-conflicts.yaml").read_text(encoding="utf-8"))
    conflict_ids = {c["id"] for c in conflicts["conflicts"]}
    assert {"CONFLICT-01", "CONFLICT-02", "CONFLICT-03", "CONFLICT-04", "CONFLICT-05", "CONFLICT-07"}.issubset(
        conflict_ids
    )

    matrix = json.loads((AUDIT_DIR / "tool-dependency-matrix.json").read_text(encoding="utf-8"))
    reg = json.loads((ROOT_DIR / "registry" / "data" / "electronics-tools.json").read_text(encoding="utf-8"))
    reg_ids = {t["tool_id"] for cat in reg["categories"] for t in cat["tools"]}
    matrix_by_id = {row["tool_id"]: row for row in matrix["tools"]}
    assert set(matrix_by_id.keys()) == reg_ids
    assert "vscode_server" not in matrix_by_id
    assert matrix_by_id["saleae_logic"]["verification_status"] == "LICENSE RESTRICTED"


@pytest.mark.skipif(os.name != "nt", reason="PowerShell bootstrapper tests require Windows")
def test_powershell_elevation_args_and_uac_cancel_semantics(tmp_path: Path) -> None:
    elev_ps1 = WIN_INSTALLER_DIR / "Elevation.ps1"
    install_ps1 = WIN_INSTALLER_DIR / "Install-Cuprum.ps1"
    ps_script = f"""
$ErrorActionPreference = 'Stop'
. '{elev_ps1}'
$argsStr = Build-CuprumElevatedArguments -ScriptPath '{install_ps1}' -BoundParameters @{{
    InstallRoot = 'D:\\Electronics'
    Pod = 'cuprum-fpga'
    Tools = @('yosys', 'verilator')
    DryRun = $true
}} -RemainingArgs @('-NoLaunch')
if ($argsStr -notmatch '-InstallRoot D:\\\\Electronics') {{ throw "Missing InstallRoot in: $argsStr" }}
if ($argsStr -notmatch '-Pod cuprum-fpga') {{ throw "Missing Pod in: $argsStr" }}
if ($argsStr -notmatch '-Tools yosys,verilator') {{ throw "Missing comma-separated array -Tools in: $argsStr" }}
if ($argsStr -notmatch '-DryRun') {{ throw "Missing DryRun in: $argsStr" }}

# Mock UAC cancellation (Win32 ERROR_CANCELLED = 1223) via Start-Process override
function Start-Process {{
    throw [System.ComponentModel.Win32Exception]::new(1223)
}}
$res = Invoke-CuprumElevatedSelf -ScriptPath '{install_ps1}' -BoundParameters @{{ DryRun = $true }}
if ($res.ExitCode -eq 0) {{ throw "UAC cancel must not return 0" }}
if (-not $res.Cancelled) {{ throw "Expected Cancelled=$true for Win32 1223" }}
Write-Output ($res | ConvertTo-Json -Compress)
"""
    res = _run_ps(ps_script)
    assert res.returncode == 0, f"stderr: {res.stderr}\nstdout: {res.stdout}"
    payload = json.loads(res.stdout.strip().splitlines()[-1])
    assert payload["Cancelled"] is True
    assert payload["ExitCode"] == 5


@pytest.mark.skipif(os.name != "nt", reason="PowerShell recovery tests require Windows")
def test_powershell_checkpoint_and_uninstall_preserves_user_data(tmp_path: Path) -> None:
    rec_ps1 = WIN_INSTALLER_DIR / "Recovery.ps1"
    ws = tmp_path / "cuprum_ws"
    for d in ("projects/my_asic", "results/run1", "backups", "registry", "bin", "cache"):
        (ws / d).mkdir(parents=True, exist_ok=True)
    (ws / "projects/my_asic/top.v").write_text("module top; endmodule\n", encoding="utf-8")
    (ws / "results/run1/metrics.json").write_text("{}\n", encoding="utf-8")
    (ws / "backups/snap.tar.gz").write_bytes(b"tar")
    (ws / "registry/cuprum.sqlite").write_bytes(b"sqlite")
    (ws / "bin/cuprum").write_text("bin", encoding="utf-8")

    ps_script = f"""
$ErrorActionPreference = 'Stop'
. '{rec_ps1}'
Save-CuprumInstallCheckpoint -WorkspaceRoot '{ws}' -Stage 'common_verified' -DistroName 'Debian' -SelectedPod 'cuprum-fpga'
$cp = Get-CuprumInstallCheckpoint -WorkspaceRoot '{ws}'
if ($cp.stage -ne 'common_verified') {{ throw "Unexpected stage: $($cp.stage)" }}
$un = Uninstall-CuprumWorkstation -WorkspaceRoot '{ws}' -Confirm:$false
Write-Output ($un | ConvertTo-Json -Compress)
"""
    res = _run_ps(ps_script)
    assert res.returncode == 0, f"stderr: {res.stderr}\nstdout: {res.stdout}"
    # User data must survive default uninstall; runtime bin/cache are removed
    assert (ws / "projects/my_asic/top.v").exists()
    assert (ws / "results/run1/metrics.json").exists()
    assert (ws / "backups/snap.tar.gz").exists()
    assert (ws / "registry/cuprum.sqlite").exists()
    assert not (ws / "bin").exists()
    assert not (ws / "cache").exists()


@pytest.mark.skipif(os.name != "nt", reason="PowerShell resolver tests require Windows")
def test_powershell_dependency_resolver_and_dryrun_installer(tmp_path: Path) -> None:
    res_ps1 = WIN_INSTALLER_DIR / "DependencyResolver.ps1"
    ps_script = f"""
$ErrorActionPreference = 'Stop'
. '{res_ps1}'
$common = Resolve-CuprumCommonDependencies -RepoRoot '{ROOT_DIR}'
$fpga = Resolve-CuprumPodDependencies -RepoRoot '{ROOT_DIR}' -PodOrCategory 'cuprum-fpga'
$pcb = Resolve-CuprumPodDependencies -RepoRoot '{ROOT_DIR}' -PodOrCategory 'cuprum-pcb'
$customTools = Resolve-CuprumPodDependencies -RepoRoot '{ROOT_DIR}' -PodOrCategory 'custom' -RequestedTools @('cocotb')
Write-Output (@{{ common = $common; fpga = $fpga; pcb = $pcb; customTools = $customTools }} | ConvertTo-Json -Depth 6 -Compress)
"""
    res = _run_ps(ps_script)
    assert res.returncode == 0, f"stderr: {res.stderr}\nstdout: {res.stdout}"
    parsed = json.loads(res.stdout.strip().splitlines()[-1])
    assert "podman" in parsed["common"]["AptPackages"]
    assert "python3-venv" in parsed["common"]["AptPackages"]
    assert "yosys" in parsed["fpga"]["TransitiveToolClosure"]
    assert any(req.startswith("cocotb==") for req in parsed["fpga"]["PythonLockSpecs"])
    assert any(req.startswith("cocotb==") for req in parsed["customTools"]["PythonLockSpecs"])
    assert "openems" in parsed["pcb"]["SourceBuildTools"]

    dry_ws = tmp_path / "cuprum-dryrun"
    dry_res = subprocess.run(
        [
            "powershell",
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
            str(WIN_INSTALLER_DIR / "Install-Cuprum.ps1"),
            "-DryRun",
            "-InstallRoot",
            str(dry_ws),
            "-Pod",
            "cuprum-fpga",
            "-AuthorizeDebianInstall",
        ],
        capture_output=True,
        text=True,
        timeout=90,
        check=False,
    )
    assert dry_res.returncode == 0, f"stderr: {dry_res.stderr}\nstdout: {dry_res.stdout}"
    logs = list((dry_ws / "logs").glob("cuprum-install-*.log"))
    assert logs, f"Expected install log inside {dry_ws / 'logs'}"


def test_rust_cli_doctor_and_preflight_outputs() -> None:
    cuprum_bin = _find_rust_bin("cuprum")
    if cuprum_bin is None:
        pytest.skip("Compiled cuprum binary unavailable in current environment")

    doc_res = subprocess.run(
        [str(cuprum_bin), "doctor"],
        capture_output=True,
        text=True,
        timeout=30,
        check=False,
    )
    assert doc_res.returncode == 0, doc_res.stderr
    doc_json = json.loads(doc_res.stdout)
    assert "checks" in doc_json
    assert isinstance(doc_json["checks"], list)

    pre_res = subprocess.run(
        [str(cuprum_bin), "preflight", "cuprum-fpga"],
        capture_output=True,
        text=True,
        timeout=30,
        check=False,
    )
    assert pre_res.returncode == 0, pre_res.stderr
    pre_json = json.loads(pre_res.stdout)
    assert pre_json.get("overall_status") in {"PASS", "WARNING", "FAIL"}


@pytest.mark.skipif(os.name == "nt", reason="Rootless Podman execution test runs inside Debian 13 Linux")
def test_debian_rootless_podman_buildah_skopeo_and_isolated_venv() -> None:
    assert Path("/opt/cuprum/venv/bin/python").exists(), "Missing /opt/cuprum/venv/bin/python"
    for tool in ("podman", "buildah", "skopeo"):
        assert shutil.which(tool), f"Missing required container tool `{tool}`"

    in_docker_ci = Path("/.dockerenv").exists() or (hasattr(os, "geteuid") and os.geteuid() == 0)
    unshare = subprocess.run(["podman", "unshare", "id"], capture_output=True, text=True, check=False)
    if unshare.returncode != 0 and in_docker_ci:
        pytest.skip(
            f"BLOCKED_CI_CONTAINER: rootless podman unshare requires non-root WSL2/Debian host (uid={getattr(os, 'geteuid', lambda: -1)()}): {unshare.stderr.strip()}"
        )
    assert unshare.returncode == 0, f"podman unshare failed: {unshare.stderr}"

    # Verify FPGA pod image if built locally runs yosys + isolated cocotb venv
    img_check = subprocess.run(
        ["podman", "image", "exists", "localhost/cuprum-fpga:latest"],
        capture_output=True,
        check=False,
    )
    if img_check.returncode == 0:
        run_res = subprocess.run(
            [
                "podman",
                "run",
                "--rm",
                "localhost/cuprum-fpga:latest",
                "sh",
                "-lc",
                "yosys -V",
            ],
            capture_output=True,
            text=True,
            timeout=30,
            check=False,
        )
        assert run_res.returncode == 0, run_res.stderr
        assert "Yosys" in run_res.stdout
