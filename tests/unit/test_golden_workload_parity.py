"""Golden test vectors verifying Python footprint analysis matches canonical profiles and Rust logic."""

from __future__ import annotations

import json
import sys
from pathlib import Path

ROOT_DIR = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT_DIR))

from workloads.analyzers.footprint_analyzer import (  # noqa: E402
    WorkloadInputs,
    analyze_simulation_footprint,
)


def _load_tool(tool_id: str) -> dict:
    registry = json.loads((ROOT_DIR / "registry" / "data" / "electronics-tools.json").read_text(encoding="utf-8"))
    for cat in registry["categories"]:
        for tool in cat["tools"]:
            if tool["tool_id"] == tool_id:
                return tool
    raise KeyError(tool_id)


def test_golden_vectors_match_canonical_profiles() -> None:
    profiles = json.loads((ROOT_DIR / "workloads" / "profiles" / "tool_profiles.json").read_text(encoding="utf-8"))[
        "profiles"
    ]
    assert set(profiles.keys()) >= {"devsim", "ngspice", "pytorch"}

    # Vector 1: DEVSIM mesh scaling (2M elements -> (2.0 * 2400) = 4800 MB RAM)
    devsim_fp = analyze_simulation_footprint(
        WorkloadInputs(
            tool_id="devsim",
            project_size_mb=100.0,
            mesh_elements=2_000_000,
            parallel_workers=4,
            gpu_requested=False,
        ),
        tool_record=_load_tool("devsim"),
    )
    assert devsim_fp.runtime_ram_mb.value == 4800
    assert devsim_fp.runtime_ram_mb.confidence == "medium"
    assert devsim_fp.temporary_storage_mb.value == 150.0
    assert devsim_fp.output_size_mb.value == 50.0
    assert devsim_fp.transfer_size_mb.value == 150.0
    assert devsim_fp.estimated_gpu_vram_mb.value is None

    # Vector 2: PyTorch GPU + fp16 scaling (1024 MB * 4.0 * 0.5 = 2048 MB VRAM)
    pytorch_fp = analyze_simulation_footprint(
        WorkloadInputs(
            tool_id="pytorch",
            input_file_size_mb=1024.0,
            numerical_precision="fp16",
            parallel_workers=8,
            gpu_requested=True,
        ),
        tool_record=_load_tool("pytorch"),
    )
    assert pytorch_fp.runtime_ram_mb.value == 4096
    assert pytorch_fp.estimated_gpu_vram_mb.value == 2048
    assert pytorch_fp.temporary_storage_mb.value == 1228.8
    assert pytorch_fp.output_size_mb.value == 512.0

    # Vector 3: ngspice with timesteps=6000 -> timestep_factor = 1 + (6000-1000)/5000 = 2.0
    ngspice_fp = analyze_simulation_footprint(
        WorkloadInputs(
            tool_id="ngspice",
            project_size_mb=50.0,
            timesteps=6000,
            parallel_workers=2,
        ),
        tool_record=_load_tool("ngspice"),
    )
    assert ngspice_fp.runtime_ram_mb.value == 256
    assert ngspice_fp.temporary_storage_mb.value == 120.0
    assert ngspice_fp.output_size_mb.value == 200.0
    assert ngspice_fp.transfer_size_mb.value == 250.0
