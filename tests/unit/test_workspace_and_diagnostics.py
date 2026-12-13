"""Tests for Phase A workspace recovery and read-only host diagnostics."""

from __future__ import annotations

import os
from pathlib import Path

import pytest

from cuprum_api.diagnostics import (
    discover_host_diagnostics,
    discover_python_interpreters,
    inspect_uv_configuration,
)
from cuprum_api.workspace import (
    WorkspaceNotFoundError,
    WorkspaceValidationError,
    discover_workspace,
)

ROOT_DIR = Path(__file__).resolve().parents[2]


def test_workspace_discovers_git_root_and_cuprum_home(monkeypatch: pytest.MonkeyPatch, tmp_path: Path) -> None:
    monkeypatch.delenv("CUPRUM_HOME", raising=False)
    ws = discover_workspace(start_dir=ROOT_DIR / "interfaces" / "python")
    assert ws.root.resolve() == ROOT_DIR.resolve()
    assert ws.source == "git_root"
    assert ws.resolve("registry/data/electronics-tools.json").exists()

    with pytest.raises(WorkspaceValidationError):
        ws.resolve("../outside_repo")

    missing = tmp_path / "nonexistent_repo"
    monkeypatch.setenv("CUPRUM_HOME", str(missing))
    with pytest.raises(WorkspaceNotFoundError):
        discover_workspace()
    assert not missing.exists()  # Never auto-create missing repo


def test_diagnostics_detects_invalid_uv_toml_and_broken_python(tmp_path: Path) -> None:
    bad_uv = tmp_path / "uv.toml"
    bad_uv.write_text('python-install-dir = "D:\\\\Packages\\\\uv-python"\n', encoding="utf-8")
    uv_diag = inspect_uv_configuration(bad_uv)
    assert uv_diag.config_valid is False
    assert "python-install-dir" in (uv_diag.config_error or "")

    good_uv = tmp_path / "good_uv.toml"
    good_uv.write_text('cache-dir = "D:\\\\Packages\\\\uv"\n', encoding="utf-8")
    assert inspect_uv_configuration(good_uv).config_valid is True

    fake_py = str(tmp_path / "missing_python.exe")
    alias_py = r"C:\Users\example\AppData\Local\Microsoft\WindowsApps\python.exe"
    py_reports = discover_python_interpreters(extra_candidates=[fake_py, alias_py])
    assert any(r.path == fake_py and not r.executable_works for r in py_reports)

    host = discover_host_diagnostics(ROOT_DIR)
    assert host.disk_total_bytes > 0
    assert host.git_available is True
