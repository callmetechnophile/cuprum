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
import time
from pathlib import Path

import pytest

ROOT_DIR = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT_DIR))
sys.path.insert(0, str(ROOT_DIR / "interfaces" / "python"))
sys.path.insert(0, str(ROOT_DIR / "adapters" / "google-colab"))

import json


def _has_debian13_wsl() -> bool:
    if os.name != "nt":
        return False
    cuprum_exe = ROOT_DIR / "core" / "rust" / "target" / "debug" / "cuprum.exe"
    if not cuprum_exe.exists():
        return False
    res = subprocess.run([str(cuprum_exe), "doctor"], capture_output=True, text=True, check=False)
    if res.returncode != 0:
        return False
    wsl = json.loads(res.stdout).get("host", {}).get("wsl", {})
    return wsl.get("state") == "ready" and wsl.get("debian_status") == "compatible"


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
            [buildah, "bud", "-f", str(cf), "-t", "localhost/cuprum-live-smoke:test", str(tmp_path)],
            capture_output=True,
            text=True,
            check=False,
        )
        if build_res.returncode != 0 and (Path("/.dockerenv").exists() or os.environ.get("GITHUB_ACTIONS") == "true"):
            pytest.skip(
                f"BLOCKED_CI_CONTAINER: nested buildah bud unavailable inside unprivileged Docker CI runner: {build_res.stderr.strip()}"
            )
        assert build_res.returncode == 0, build_res.stderr
        run_res = subprocess.run(
            [podman, "run", "--rm", "localhost/cuprum-live-smoke:test", "echo", "ok"],
            capture_output=True,
            text=True,
            check=False,
        )
        assert run_res.returncode == 0 and "ok" in run_res.stdout
    else:
        script = "\n".join(
            [
                "set -euo pipefail",
                "podman --version",
                "buildah --version",
                "mkdir -p /tmp/cuprum_pytest_podman",
                'printf "FROM docker.io/library/debian:trixie-slim\\nRUN echo cuprum-live-ok\\n" > /tmp/cuprum_pytest_podman/Containerfile',
                "buildah bud -f /tmp/cuprum_pytest_podman/Containerfile -t localhost/cuprum-live-smoke:test /tmp/cuprum_pytest_podman",
                "podman run --rm localhost/cuprum-live-smoke:test echo podman-live-ok",
                "rm -rf /tmp/cuprum_pytest_podman",
            ]
        )
        res = subprocess.run(
            ["wsl.exe", "-d", "Debian", "--", "bash", "-s"],
            input=script.encode("utf-8"),
            capture_output=True,
            check=False,
        )
        stdout = res.stdout.decode("utf-8", errors="replace")
        stderr = res.stderr.decode("utf-8", errors="replace")
        if res.returncode == 127 and "not found" in stderr:
            pytest.skip("BLOCKED: Debian 13 WSL2 exists, but Podman/Buildah are not provisioned inside it.")
        assert res.returncode == 0, f"stdout={stdout}\nstderr={stderr}"
        assert "podman-live-ok" in stdout


def test_live_google_drive_integration() -> None:
    access_token = os.environ.get("CUPRUM_TEST_DRIVE_ACCESS_TOKEN")
    folder_url = os.environ.get("CUPRUM_TEST_DRIVE_FOLDER")
    if not access_token or not folder_url:
        pytest.skip(
            "BLOCKED_EXTERNAL: Live Google Drive test requires CUPRUM_TEST_DRIVE_ACCESS_TOKEN "
            "and CUPRUM_TEST_DRIVE_FOLDER environment variables."
        )
    sys.path.insert(0, str(ROOT_DIR / "adapters" / "google-drive"))
    from cuprum_api.authentication import OAuthTokenBundle  # noqa: E402
    from cuprum_api.drive_adapter import parse_drive_folder_url  # noqa: E402
    from google_drive_v3 import GoogleDriveV3Backend  # noqa: E402

    folder_id = parse_drive_folder_url(folder_url)
    bundle = OAuthTokenBundle(
        access_token=access_token,
        refresh_token=None,
        expires_at_epoch=time.time() + 3600,
        account_email=os.environ.get("CUPRUM_TEST_DRIVE_EMAIL", "live-test@example.com"),
    )
    backend = GoogleDriveV3Backend()
    meta = backend.get_folder_metadata(bundle, folder_id)
    assert meta.folder_id == folder_id
    assert not meta.trashed
    files = backend.list_files_in_folder(bundle, folder_id)
    assert isinstance(files, list)


def test_live_google_colab_integration() -> None:
    colab_bin = shutil.which("colab")
    if not colab_bin and os.name != "nt":
        opt_colab = Path("/opt/cuprum/venv/bin/colab")
        if opt_colab.is_file() and os.access(opt_colab, os.X_OK):
            colab_bin = str(opt_colab)
    if not colab_bin and not _has_debian13_wsl():
        pytest.skip(
            "BLOCKED: Official `colab` CLI binary (`google-colab-cli`) not found on PATH. "
            "Install inside Debian 13 WSL2 and authenticate before re-running."
        )

    from colab_cli_adapter import ColabAuthenticationError, GoogleColabCliAdapter  # noqa: E402

    if not colab_bin:
        # Verify real CLI installation and version inside Debian WSL2; report auth block honestly.
        probe = subprocess.run(
            ["wsl.exe", "-d", "Debian", "--", "colab", "version"],
            capture_output=True,
            text=True,
            check=False,
        )
        if probe.returncode != 0:
            pytest.skip("BLOCKED: Official `colab` CLI not installed inside Debian 13 WSL2.")
        assert "0." in probe.stdout
        pytest.skip(
            f"BLOCKED: Official google-colab-cli ({probe.stdout.strip()}) is installed inside Debian WSL2, "
            "but live Colab execution requires an authenticated user account (`colab new` / browser OAuth)."
        )

    adc_path = os.environ.get("GOOGLE_APPLICATION_CREDENTIALS")
    has_adc = bool(adc_path and Path(adc_path).is_file()) or (
        Path.home() / ".config" / "gcloud" / "application_default_credentials.json"
    ).is_file()
    token_file = Path.home() / ".config" / "colab-cli"
    auth_mode = "adc" if has_adc else "oauth2"

    adapter = GoogleColabCliAdapter(cli_bin=colab_bin, auth_mode=auth_mode)
    assert adapter.detect_cli() is not None
    ver = adapter.get_cli_version()
    assert ver >= (0, 8, 0)
    caps = adapter.discover_capabilities()
    assert {"new", "run", "exec", "sessions", "upload", "download", "ls", "log", "stop"} <= caps

    if not has_adc and (not token_file.exists() or not any(token_file.iterdir())):
        pytest.skip(
            f"BLOCKED: Official google-colab-cli {'.'.join(map(str, ver))} verified, "
            "but no live Colab OAuth credentials are configured on host."
        )

    with tempfile.NamedTemporaryFile("w", suffix=".py", delete=False) as tf:
        tf.write("print('cuprum-colab-live-ok')\n")
        script_path = Path(tf.name)
    try:
        sess = adapter.create_session()
        res = adapter.execute_script(script_path, session=sess.session_name)
        assert res.exit_code == 0
        adapter.stop_session(session=sess.session_name)
    except ColabAuthenticationError:
        pytest.skip(
            f"BLOCKED_EXTERNAL: Official google-colab-cli {'.'.join(map(str, ver))} verified, "
            "but live Colab runtime execution requires interactive browser OAuth login (`colab new`)."
        )
    finally:
        script_path.unlink(missing_ok=True)


def test_live_unix_socket_daemon_integration(tmp_path: Path) -> None:
    if os.name == "nt":
        if not _has_debian13_wsl():
            pytest.skip(
                "BLOCKED: Unix Domain Socket daemon test requires Linux or provisioned Debian 13 WSL2."
            )
        res = subprocess.run(
            [
                "wsl.exe",
                "-d",
                "Debian",
                "--",
                "/opt/cuprum/venv/bin/python",
                "-c",
                "from cuprum_api.ipc import UnixSocketTransport; "
                "print(UnixSocketTransport('/run/cuprum/cuprum.sock').call('health_check', {}))",
            ],
            capture_output=True,
            text=True,
            check=False,
        )
        assert res.returncode == 0, res.stderr
        assert "'status': 'ok'" in res.stdout or '"status": "ok"' in res.stdout
    else:
        import socket
        import time as _t

        assert hasattr(socket, "AF_UNIX")
        from cuprum_api.ipc import UnixSocketTransport  # noqa: E402

        if Path("/run/cuprum/cuprum.sock").exists():
            resp = UnixSocketTransport("/run/cuprum/cuprum.sock").call("health_check", {})
            assert resp["status"] == "ok"
            return

        cuprumd = None
        candidates: list[Path] = []
        if os.environ.get("CUPRUM_DAEMON_BIN"):
            candidates.append(Path(os.environ["CUPRUM_DAEMON_BIN"]))
        if os.environ.get("CARGO_TARGET_DIR"):
            for sub in ("debug", "release"):
                candidates.append(Path(os.environ["CARGO_TARGET_DIR"]) / sub / "cuprumd")
        for sub in ("debug", "release"):
            candidates.append(ROOT_DIR / "core" / "rust" / "target" / sub / "cuprumd")
        which_daemon = shutil.which("cuprumd")
        if which_daemon:
            candidates.append(Path(which_daemon))
        for cand in candidates:
            if cand.exists():
                cuprumd = cand
                break
        if cuprumd is None:
            pytest.skip("No /run/cuprum/cuprum.sock and no compiled cuprumd binary found.")

        sock = tmp_path / "cuprum.sock"
        env = os.environ.copy()
        env["CUPRUM_HOME"] = str(ROOT_DIR)
        env["CUPRUM_WORKSPACE_ROOT"] = str(tmp_path / "ws")
        env["CUPRUM_SQLITE_PATH"] = str(tmp_path / "cuprum.sqlite")
        env["CUPRUM_SOCKET_PATH"] = str(sock)
        log_file = tmp_path / "cuprumd.log"
        proc = subprocess.Popen(
            [str(cuprumd)],
            cwd=str(ROOT_DIR),
            env=env,
            stdout=log_file.open("wb"),
            stderr=subprocess.STDOUT,
        )
        try:
            deadline = _t.time() + 45.0
            while _t.time() < deadline and not sock.exists():
                if proc.poll() is not None:
                    raise RuntimeError(
                        f"cuprumd exited prematurely ({proc.returncode}): "
                        f"{log_file.read_text(encoding='utf-8', errors='replace')}"
                    )
                _t.sleep(0.1)
            resp = UnixSocketTransport(str(sock)).call("health_check", {})
            assert resp["status"] == "ok"
        finally:
            if sock.exists() and proc.poll() is None:
                try:
                    UnixSocketTransport(str(sock)).call(
                        "system_shutdown", {"create_backup": False}
                    )
                except Exception:
                    pass
            if proc.poll() is None:
                proc.terminate()
                proc.wait(timeout=10)
