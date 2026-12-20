"""Phase B tests for the repaired version-aware Google Colab CLI adapter."""

from __future__ import annotations

import json
import sys
from pathlib import Path

import pytest

ROOT_DIR = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT_DIR / "adapters" / "google-colab"))

from colab_cli_adapter import (  # noqa: E402
    CliResult,
    ColabAuthenticationError,
    ColabSessionInterruptedError,
    ColabTimeoutError,
    GoogleColabCliAdapter,
    UnsupportedColabCapabilityError,
    UnsupportedColabCliVersionError,
)


class OfficialColabMockRunner:
    def __init__(
        self,
        *,
        version_text: str = "colab 0.2.1",
        help_text: str = "Commands:\n  auth\n  new\n  run\n  exec\n  sessions\n  upload\n  download\n  log\n  stop\n",
        fail_mode: str | None = None,
    ) -> None:
        self.version_text = version_text
        self.help_text = help_text
        self.fail_mode = fail_mode
        self.calls: list[list[str]] = []

    def run(self, args: list[str], timeout: float = 60.0) -> CliResult:
        self.calls.append(args)
        if args[1:] in (["version"], ["--version"]):
            return CliResult(0, self.version_text, "")
        if args[1:] == ["--help"]:
            return CliResult(0, self.help_text, "")
        if self.fail_mode == "auth":
            return CliResult(1, "", "401 unauthenticated: login required Bearer ya29.secret")
        if self.fail_mode == "timeout":
            raise ColabTimeoutError("timed out")
        if self.fail_mode == "interrupted":
            return CliResult(1, "", "session closed / interrupted")
        if args[1] == "sessions":
            return CliResult(0, json.dumps({"sessions": [{"name": "t4-sim", "accelerator": "gpu", "gpu": "T4"}]}), "")
        if args[1] == "download":
            Path(args[-1]).write_text("result-bytes", encoding="utf-8")
            return CliResult(0, "downloaded", "")
        if args[1] == "log":
            Path(args[-1]).write_text('{"cells": []}', encoding="utf-8")
            return CliResult(0, "saved", "")
        return CliResult(0, "ok", "")


def test_version_detection_and_invalid_version_rejection() -> None:
    adapter = GoogleColabCliAdapter(runner=OfficialColabMockRunner(version_text="colab 0.3.0"))
    assert adapter.get_cli_version() == (0, 3, 0)

    bad_ver = GoogleColabCliAdapter(runner=OfficialColabMockRunner(version_text="colab 0.0.1"))
    with pytest.raises(UnsupportedColabCliVersionError):
        bad_ver.get_cli_version()

    unparseable = GoogleColabCliAdapter(runner=OfficialColabMockRunner(version_text="unknown"))
    with pytest.raises(UnsupportedColabCliVersionError):
        unparseable.get_cli_version()


def test_official_command_construction_and_unsupported_capability_error(tmp_path: Path) -> None:
    runner = OfficialColabMockRunner()
    adapter = GoogleColabCliAdapter(runner=runner)

    sessions = adapter.list_sessions()
    assert sessions[0].session_name == "t4-sim"

    rt = adapter.create_session(session="t4-sim", gpu="T4", high_mem=True)
    assert rt.accelerator == "gpu"
    assert ["colab", "new", "-s", "t4-sim", "--gpu", "T4", "--high-mem"] in runner.calls

    script = tmp_path / "sim.py"
    script.write_text("print(42)\n", encoding="utf-8")
    adapter.upload_file(script, "/content/sim.py", session="t4-sim", user_authorized=True)
    assert ["colab", "upload", "-s", "t4-sim", str(script), "/content/sim.py"] in runner.calls

    exec_res = adapter.execute_script(script, session="t4-sim")
    assert exec_res.exit_code == 0
    assert ["colab", "exec", "-s", "t4-sim", "-f", str(script)] in runner.calls

    nb = tmp_path / "run.ipynb"
    nb.write_text('{"cells":[]}', encoding="utf-8")
    adapter.execute_notebook(nb, session="t4-sim")
    assert ["colab", "exec", "-s", "t4-sim", "-f", str(nb)] in runner.calls

    dl_path = adapter.download_file("/content/out.csv", tmp_path / "out.csv", session="t4-sim")
    assert dl_path.read_text(encoding="utf-8") == "result-bytes"

    log_path = adapter.get_job_logs(tmp_path / "run.ipynb", session="t4-sim")
    assert log_path.exists()

    adapter.stop_session(session="t4-sim")
    assert ["colab", "stop", "-s", "t4-sim"] in runner.calls

    # `ls` is NOT in help_text above -> must raise explicit unsupported error, not substitute
    with pytest.raises(UnsupportedColabCapabilityError):
        adapter.list_remote_files("/content", session="t4-sim")


def test_auth_failure_timeout_and_interrupted_session(tmp_path: Path) -> None:
    auth_adapter = GoogleColabCliAdapter(runner=OfficialColabMockRunner(fail_mode="auth"))
    with pytest.raises(ColabAuthenticationError) as exc_info:
        auth_adapter.authenticate()
    assert "ya29.secret" not in str(exc_info.value)

    timeout_adapter = GoogleColabCliAdapter(runner=OfficialColabMockRunner(fail_mode="timeout"))
    with pytest.raises(ColabTimeoutError):
        timeout_adapter.execute_script(tmp_path / "s.py", timeout=1.0)

    int_adapter = GoogleColabCliAdapter(runner=OfficialColabMockRunner(fail_mode="interrupted"))
    with pytest.raises(ColabSessionInterruptedError):
        int_adapter.execute_script(tmp_path / "s.py")


def test_colab_081_auth_flag_and_rich_table_parsing() -> None:
    help_081 = (
        "Usage: colab [OPTIONS] COMMAND [ARGS]...\n"
        "│ --auth  <oauth2|adc>  Authentication strategy\n"
        "│ sessions   List all active sessions\n"
        "│ new        Create a new session\n"
        "│ exec       Execute code in a session\n"
    )

    class Rich081Runner:
        def __init__(self) -> None:
            self.calls: list[list[str]] = []

        def run(self, args: list[str], timeout: float = 60.0) -> CliResult:
            self.calls.append(args)
            if args[1:] == ["--help"]:
                return CliResult(0, help_081, "")
            if args[1] == "sessions":
                table = (
                    "╭──────────┬───────────╮\n"
                    "│ Session  │ GPU       │\n"
                    "├──────────┼───────────┤\n"
                    "│ rt-alpha │ T4        │\n"
                    "╰──────────┴───────────╯\n"
                )
                return CliResult(0, table, "")
            return CliResult(0, "ok", "")

    runner = Rich081Runner()
    adapter = GoogleColabCliAdapter(runner=runner)
    caps = adapter.discover_capabilities()
    assert "auth" not in caps
    assert adapter.authenticate(auth_mode="oauth2") is True
    assert ["colab", "--auth", "oauth2", "sessions"] in runner.calls
    sessions = adapter.list_sessions()
    assert [s.session_name for s in sessions] == ["rt-alpha"]


def test_colab_081_adc_missing_creds_exit_zero_fails_closed() -> None:
    help_081 = (
        "Usage: colab [OPTIONS] COMMAND [ARGS]...\n"
        "│ --auth  <oauth2|adc>  Authentication strategy\n"
        "│ sessions   List all active sessions\n"
    )

    class AdcExitZeroNoCredsRunner:
        def run(self, args: list[str], timeout: float = 60.0) -> CliResult:
            if args[1:] == ["--help"]:
                return CliResult(0, help_081, "")
            return CliResult(
                0,
                "[colab] No active sessions found on server.\n",
                "No valid default credentials found. To authenticate, run: gcloud auth application-default login\n",
            )

    adapter = GoogleColabCliAdapter(runner=AdcExitZeroNoCredsRunner())
    with pytest.raises(ColabAuthenticationError):
        adapter.authenticate(auth_mode="adc")
