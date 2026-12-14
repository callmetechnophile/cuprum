"""End-to-end integration test exercising Rust CLI/IPC core alongside Python external Drive adapter."""

from __future__ import annotations

import json
import os
import subprocess
import sys
import uuid
from pathlib import Path
from typing import Any

ROOT_DIR = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT_DIR))
sys.path.insert(0, str(ROOT_DIR / "interfaces" / "python"))

from cuprum_api import DriveAdapter, FileCredentialStore, OAuthTokenBundle  # noqa: E402
from cuprum_api.ipc import UnixSocketTransport, WindowsNamedPipeTransport  # noqa: E402
from interfaces.python.tests.test_drive_sync import MockDriveBackend  # noqa: E402


def _locate_bin(name: str) -> Path:
    if os.name == "nt":
        return ROOT_DIR / "core" / "rust" / "target" / "debug" / f"{name}.exe"
    for cand in (
        Path("/mnt/d/Electronics/cache/rust-target-linux/release") / name,
        Path("/usr/local/bin") / name,
        ROOT_DIR / "core" / "rust" / "target" / "debug" / name,
    ):
        if cand.exists():
            return cand
    raise FileNotFoundError(name)


def test_all_eleven_category_containerfiles_and_verification_report() -> None:
    expected_dirs = [
        "tcad",
        "icdesign",
        "fpga",
        "pcb",
        "embedded",
        "programming_build",
        "rf-dsp",
        "aiml",
        "instrumentation",
        "infrastructure_devops",
        "documentation",
    ]
    for name in expected_dirs:
        cf = ROOT_DIR / "environments" / name / "Containerfile"
        assert cf.exists(), f"Missing Containerfile for {name}"
        text = cf.read_text(encoding="utf-8")
        assert "debian:trixie-slim" in text
        assert "ansys" not in text.lower()
        assert "comsol" not in text.lower()

    report_path = ROOT_DIR / "registry" / "reports" / "verification-report.json"
    assert report_path.exists(), "Missing registry verification report"
    report = json.loads(report_path.read_text(encoding="utf-8"))
    assert report["total_tools"] == 137
    assert report["container_recipe_coverage"]["all_11_categories_have_containerfile"] is True


def test_end_to_end_staged_workflow_and_drive_backup(tmp_path: Path) -> None:
    cuprumd_bin = _locate_bin("cuprumd")
    cuprum_bin = _locate_bin("cuprum")
    env = os.environ.copy()
    env["CUPRUM_REGISTRY_PATH"] = str(ROOT_DIR / "registry" / "data" / "electronics-tools.json")
    env["CUPRUM_SQLITE_PATH"] = str(tmp_path / "cuprum_e2e.sqlite")

    if os.name == "nt":
        endpoint = rf"\\.\pipe\cuprum-e2e-{uuid.uuid4().hex}"
        env["CUPRUM_WINDOWS_PIPE"] = endpoint
        flags = ["--pipe", endpoint]
        transport: Any = WindowsNamedPipeTransport(endpoint)
    else:
        endpoint = str(tmp_path / "cuprum_e2e.sock")
        env["CUPRUM_SOCKET_PATH"] = endpoint
        flags = ["--socket", endpoint]
        transport = UnixSocketTransport(endpoint)

    proc = subprocess.Popen(
        [str(cuprumd_bin)], cwd=str(ROOT_DIR), env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True
    )
    assert proc.stdout is not None and "listening on" in proc.stdout.readline()

    try:
        # Rust provision status verifies rendered storage.conf cleanly
        prov_res = subprocess.run([str(cuprum_bin), *flags, "provision"], capture_output=True, text=True, check=False)
        assert prov_res.returncode == 0, prov_res.stderr
        prov_json = json.loads(prov_res.stdout)
        assert 'driver = "overlay"' in prov_json["storage_conf_preview"]

        # Rust workload analyzer + route confirmation
        an = subprocess.run(
            [str(cuprum_bin), *flags, "analyze", "devsim", "--input-mb", "20", "--mesh-elements", "1000000"],
            capture_output=True,
            text=True,
            check=False,
        )
        assert an.returncode == 0, an.stderr
        an_json = json.loads(an.stdout)
        assert an_json["footprint"]["runtime_ram_mb"]["value"] == 2400
        assert an_json["footprint"]["temporary_storage_mb"]["value"] == 30.0

        routed = subprocess.run(
            [str(cuprum_bin), *flags, "route", "devsim", "--input-mb", "20", "--select", "local"],
            capture_output=True,
            text=True,
            check=False,
        )
        assert routed.returncode == 0, routed.stderr
        assert json.loads(routed.stdout)["scheduled_job"]["state"] == "queued"

        # Export registry via Rust & upload via external Python Drive adapter
        reg_json = transport.call("export_registry_json", {})["registry_json"]
        export_file = tmp_path / "electronics-tools.json"
        export_file.write_text(reg_json, encoding="utf-8")

        cred_store = FileCredentialStore(tmp_path / "creds")
        cred_store.save_token("default", OAuthTokenBundle(access_token="e2e-token"))
        adapter = DriveAdapter(
            backend=MockDriveBackend(),
            credential_store=cred_store,
            state_path=tmp_path / "drive_state.json",
        )
        up = adapter.upload_registry(export_file, version="1.0.0", explicit_permission=True)
        assert up["name"] == "electronics-tools.json"
    finally:
        proc.terminate()
        proc.wait(timeout=5)
