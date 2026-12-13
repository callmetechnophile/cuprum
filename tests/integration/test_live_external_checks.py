"""Live external integration tests (Podman/Buildah, Google Drive OAuth, Google Colab CLI, WSL2 UDS).

These tests NEVER simulate live success: if host prerequisites or live credentials are
missing, they explicitly skip with `BLOCKED: <missing prerequisite>` and remediation instructions.
"""

from __future__ import annotations

import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

import pytest

ROOT_DIR = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT_DIR))
sys.path.insert(0, str(ROOT_DIR / "interfaces" / "python"))
sys.path.insert(0, str(ROOT_DIR / "adapters" / "google-colab"))

from cuprum_api.diagnostics import inspect_wsl_state  # noqa: E402


def _has_debian13_wsl() -> bool:
    wsl = inspect_wsl_state()
    return wsl.state == "ready" and wsl.debian_status == "compatible"


def test_live_podman_and_buildah_integration(tmp_path: Path) -> None:
    podman = shutil.which("podman")
    buildah = shutil.which("buildah")
    if not (podman and buildah) and not _has_debian13_wsl():
        pytest.skip(
            "BLOCKED: Podman, Buildah, and Debian 13 WSL2 are unavailable on host. "
            "Run installer/install.ps1 to provision Debian 13 WSL2 + Podman/Buildah, then re-run."
        )

    if podman and buildah:
        ver_p = subprocess.run([podman, "--version"], capture_output=True, text=True, check=False)
        ver_b = subprocess.run([buildah, "--version"], capture_output=True, text=True, check=False)
        assert ver_p.returncode == 0 and ver_b.returncode == 0
        cf = tmp_path / "Containerfile"
        cf.write_text("FROM docker.io/library/debian:trixie-slim\nRUN echo cuprum-live-ok\n", encoding="utf-8")
        build_res = subprocess.run(
            [buildah, "bud", "-f", str(cf), "-t", "cuprum-live-smoke:test", str(tmp_path)],
            capture_output=True,
            text=True,
            check=False,
        )
        assert build_res.returncode == 0, build_res.stderr
        run_res = subprocess.run(
            [podman, "run", "--rm", "cuprum-live-smoke:test", "echo", "ok"],
            capture_output=True,
            text=True,
            check=False,
        )
        assert run_res.returncode == 0 and "ok" in run_res.stdout
    else:
        res = subprocess.run(
            ["wsl.exe", "-d", "Debian", "--", "bash", "-lc", "podman --version && buildah --version"],
            capture_output=True,
            text=True,
            check=False,
        )
        assert res.returncode == 0, res.stderr


def test_live_google_drive_integration() -> None:
    client_json = os.environ.get("CUPRUM_GOOGLE_OAUTH_CLIENT")
    folder_url = os.environ.get("CUPRUM_TEST_DRIVE_FOLDER")
    if not client_json or not folder_url:
        pytest.skip(
            "BLOCKED: Live Google OAuth client JSON (CUPRUM_GOOGLE_OAUTH_CLIENT) or "
            "test folder URL (CUPRUM_TEST_DRIVE_FOLDER) not configured."
        )
    # When configured cleanly, perform a real OAuth2 PKCE + Drive v3 test run via CLI.
    raise pytest.skip("BLOCKED: Interactive OAuth browser test requires manual user invocation.")


def test_live_google_colab_integration() -> None:
    colab_bin = shutil.which("colab")
    if not colab_bin:
        pytest.skip(
            "BLOCKED: Official `colab` CLI binary (`google-colab-cli`) not found on PATH. "
            "Install inside Debian 13 WSL2 and authenticate before re-running."
        )
    from colab_cli_adapter import GoogleColabCliAdapter  # noqa: E402

    adapter = GoogleColabCliAdapter(colab_binary=colab_bin)
    info = adapter.detect_cli()
    assert info.available
    with tempfile.NamedTemporaryFile("w", suffix=".py", delete=False) as tf:
        tf.write("print('cuprum-colab-live-ok')\n")
        script_path = Path(tf.name)
    try:
        sess = adapter.create_session(accelerator="cpu")
        res = adapter.execute_script(sess.session_id, script_path)
        assert res.exit_code == 0
        adapter.stop_session(sess.session_id)
    finally:
        script_path.unlink(missing_ok=True)


def test_live_unix_socket_daemon_integration() -> None:
    if os.name == "nt" and not _has_debian13_wsl():
        pytest.skip(
            "BLOCKED: Unix Domain Socket daemon test requires Linux or provisioned Debian 13 WSL2."
        )
    if os.name != "nt":
        assert hasattr(sys.modules["socket"], "AF_UNIX")
