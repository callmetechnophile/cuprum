from __future__ import annotations

import subprocess
from pathlib import Path

import pytest

REPO_ROOT = Path(__file__).resolve().parent.parent


@pytest.mark.parametrize("bin_name", ["cuprum_controller", "cuprum_agent"])
def test_h5_controller_and_agent_binaries_respond_to_help_and_version(bin_name: str) -> None:
    candidates = [
        Path(f"/mnt/d/Packages/target-linux/debug/{bin_name}"),
        REPO_ROOT / "core" / "rust" / "target" / "debug" / bin_name,
    ]
    binary = next((p for p in candidates if p.exists()), None)
    if binary is None:
        pytest.skip(f"Built {bin_name} binary not found at default target path")

    help_proc = subprocess.run([str(binary), "--help"], capture_output=True, text=True, check=True)
    assert bin_name in help_proc.stdout

    ver_proc = subprocess.run([str(binary), "--version"], capture_output=True, text=True, check=True)
    assert bin_name in ver_proc.stdout
