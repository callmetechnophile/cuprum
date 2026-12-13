"""Unit tests for the Phase 4 Simulation Footprint Analyzer."""

from __future__ import annotations

import sys
from pathlib import Path

ROOT_DIR = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT_DIR))

from workloads.analyzers.footprint_analyzer import (  # noqa: E402
    MeasuredFootprint,
    WorkloadInputs,
    analyze_simulation_footprint,
    attach_measured_footprint,
)


def test_devsim_mesh_scaling_and_ram_disk_separation() -> None:
    report = analyze_simulation_footprint(
        WorkloadInputs(
            tool_id="devsim",
            simulation_type="2d_drift_diffusion",
            input_file_size_mb=40.0,
            mesh_elements=2_000_000,
            timesteps=500,
            numerical_precision="float64",
            parallel_workers=4,
            gpu_requested=False,
        )
    )
    assert report.runtime_ram_mb.value == 4800
    assert report.runtime_ram_mb.confidence == "medium"
    assert report.temporary_storage_mb.value == 60.0
    assert report.output_size_mb.value == 20.0
    assert report.transfer_size_mb.value == 60.0
    # RAM (4800 MB) must NOT be merged into disk total (40 + 60 + 20 = 120 MB)
    assert report.total_expected_storage_mb.value == 120.0
    # Never invent runtime seconds without historical benchmarks
    assert report.estimated_runtime_seconds.value is None
    assert report.estimated_runtime_seconds.confidence == "unknown"


def test_missing_parameters_yield_explicit_unknown_and_measured_stays_separate(tmp_path: Path) -> None:
    proj = tmp_path / "sim_proj"
    proj.mkdir()
    (proj / "netlist.cir").write_bytes(b"*" * (1024 * 1024))

    report = analyze_simulation_footprint(
        WorkloadInputs(
            tool_id="unknown_custom_tool",
            project_path=proj,
        )
    )
    assert report.runtime_ram_mb.value is None
    assert report.runtime_ram_mb.confidence == "unknown"
    assert report.input_size_mb.measured is True
    assert report.input_size_mb.value == 1.0

    attach_measured_footprint(
        report,
        MeasuredFootprint(peak_ram_mb=720.0, elapsed_seconds=14.2, actual_output_size_mb=3.5),
    )
    assert report.measured_footprint is not None
    assert report.measured_footprint.peak_ram_mb == 720.0
    # Pre-run prediction remains unchanged
    assert report.runtime_ram_mb.value is None
