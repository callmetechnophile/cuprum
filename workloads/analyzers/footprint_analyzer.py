"""Tool-specific simulation footprint analyzer separating RAM, disk, transfer, and measured metrics."""

from __future__ import annotations

import uuid
from dataclasses import asdict, dataclass, field
from pathlib import Path
from typing import Any

import yaml

DEFAULT_PROFILES_PATH = Path(__file__).resolve().parents[1] / "profiles" / "tool_profiles.yaml"


@dataclass(slots=True)
class MetricEstimate:
    value: float | int | None
    unit: str
    confidence: str
    estimation_method: str
    measured: bool = False


@dataclass(slots=True)
class WorkloadInputs:
    tool_id: str
    simulation_type: str | None = None
    project_path: Path | None = None
    project_size_mb: float | None = None
    input_file_size_mb: float | None = None
    mesh_elements: int | None = None
    mesh_nodes: int | None = None
    timesteps: int | None = None
    solver_type: str | None = None
    numerical_precision: str | None = None
    iterations: int | None = None
    parallel_workers: int | None = None
    gpu_requested: bool = False


@dataclass(slots=True)
class MeasuredFootprint:
    peak_ram_mb: float | None = None
    peak_gpu_vram_mb: float | None = None
    elapsed_seconds: float | None = None
    actual_temp_storage_mb: float | None = None
    actual_output_size_mb: float | None = None
    measured: bool = True


@dataclass(slots=True)
class FootprintReport:
    job_id: str
    tool_id: str
    static_installation_mb: MetricEstimate
    container_overhead_mb: MetricEstimate
    dependency_overhead_mb: MetricEstimate
    runtime_ram_mb: MetricEstimate
    estimated_cpu_cores: MetricEstimate
    estimated_gpu_vram_mb: MetricEstimate
    estimated_runtime_seconds: MetricEstimate
    temporary_storage_mb: MetricEstimate
    input_size_mb: MetricEstimate
    output_size_mb: MetricEstimate
    transfer_size_mb: MetricEstimate
    total_expected_storage_mb: MetricEstimate
    measured_footprint: MeasuredFootprint | None = None
    notes: list[str] = field(default_factory=list)

    def to_dict(self) -> dict[str, Any]:
        return asdict(self)


def load_tool_profiles(profiles_path: Path = DEFAULT_PROFILES_PATH) -> dict[str, dict[str, Any]]:
    raw = yaml.safe_load(profiles_path.read_text(encoding="utf-8"))
    return dict(raw.get("profiles", {}))


def measure_directory_mb(path: Path) -> float | None:
    if not path.exists():
        return None
    total_bytes = sum(f.stat().st_size for f in path.rglob("*") if f.is_file())
    return round(total_bytes / (1024 * 1024), 4)


def analyze_simulation_footprint(
    inputs: WorkloadInputs,
    tool_record: dict[str, Any] | None = None,
    profiles_path: Path = DEFAULT_PROFILES_PATH,
) -> FootprintReport:
    profiles = load_tool_profiles(profiles_path)
    profile = profiles.get(inputs.tool_id, {})
    notes: list[str] = []

    measured_project_mb = (
        measure_directory_mb(inputs.project_path) if inputs.project_path is not None else None
    )
    effective_project_mb = (
        inputs.project_size_mb if inputs.project_size_mb is not None else measured_project_mb
    )
    input_mb = inputs.input_file_size_mb if inputs.input_file_size_mb is not None else effective_project_mb

    precision_factor = 1.0
    if inputs.numerical_precision:
        prec = inputs.numerical_precision.lower()
        if prec in {"fp16", "bf16", "float16"}:
            precision_factor = 0.5
        elif prec in {"float128", "quad"}:
            precision_factor = 2.0

    # Runtime RAM calculation (strictly distinct from disk storage)
    baseline_ram = profile.get("baseline_ram_mb")
    ram_per_m = profile.get("ram_mb_per_million_elements")
    element_count = inputs.mesh_elements or inputs.mesh_nodes

    if element_count is not None and ram_per_m is not None:
        scaled_ram = (element_count / 1_000_000.0) * float(ram_per_m) * precision_factor
        ram_val = int(max(float(baseline_ram or 512), round(scaled_ram)))
        ram_est = MetricEstimate(
            value=ram_val,
            unit="MB",
            confidence="medium",
            estimation_method=f"adapter:{profile.get('adapter', 'generic')}_mesh_scaling",
            measured=False,
        )
    elif baseline_ram is not None:
        ram_est = MetricEstimate(
            value=int(baseline_ram),
            unit="MB",
            confidence="low",
            estimation_method=f"profile_baseline:{profile.get('adapter', 'generic')}",
            measured=False,
        )
    else:
        ram_est = MetricEstimate(
            value=None,
            unit="MB",
            confidence="unknown",
            estimation_method="insufficient_tool_profile_or_mesh_parameters",
            measured=False,
        )

    # CPU cores
    min_cpu = None
    if tool_record is not None:
        min_cpu = tool_record.get("hardware_requirements", {}).get("minimum_cpu_cores")
    cpu_cores = inputs.parallel_workers or min_cpu
    cpu_est = MetricEstimate(
        value=cpu_cores,
        unit="cores",
        confidence="medium" if inputs.parallel_workers else ("low" if min_cpu else "unknown"),
        estimation_method="requested_workers_or_registry_minimum",
        measured=False,
    )

    # GPU VRAM (only when requested or required by evidence)
    gpu_req = inputs.gpu_requested or bool(
        tool_record and tool_record.get("hardware_requirements", {}).get("gpu_required")
    )
    if gpu_req and profile.get("gpu_supported", False):
        vram_val = int(max(2048, (input_mb or 512.0) * 4.0 * precision_factor))
        gpu_est = MetricEstimate(
            value=vram_val,
            unit="MB",
            confidence="low",
            estimation_method="gpu_model_and_precision_heuristic",
            measured=False,
        )
    elif gpu_req:
        notes.append("GPU requested, but tool profile has no verified GPU acceleration adapter.")
        gpu_est = MetricEstimate(
            value=None,
            unit="MB",
            confidence="unknown",
            estimation_method="unverified_gpu_acceleration",
            measured=False,
        )
    else:
        gpu_est = MetricEstimate(
            value=None,
            unit="MB",
            confidence="unknown",
            estimation_method="gpu_not_requested",
            measured=False,
        )

    # Runtime seconds: never invent precise predictions without historical benchmarks
    runtime_est = MetricEstimate(
        value=None,
        unit="seconds",
        confidence="unknown",
        estimation_method="no_historical_benchmark_data",
        measured=False,
    )

    # Disk footprints (input, temp scratch, output, transfer, static install)
    input_est = MetricEstimate(
        value=input_mb,
        unit="MB",
        confidence="high" if measured_project_mb is not None or inputs.input_file_size_mb is not None else "unknown",
        estimation_method="filesystem_measurement" if measured_project_mb is not None else "user_supplied_size",
        measured=measured_project_mb is not None,
    )

    temp_mult = profile.get("temp_storage_multiplier", 1.5)
    out_mult = profile.get("output_multiplier", 0.5)
    timestep_factor = 1.0
    if inputs.timesteps and inputs.timesteps > 1000:
        timestep_factor = min(4.0, 1.0 + (inputs.timesteps - 1000) / 5000.0)

    temp_mb = round(input_mb * float(temp_mult) * timestep_factor, 3) if input_mb is not None else None
    out_mb = round(input_mb * float(out_mult) * timestep_factor, 3) if input_mb is not None else None
    transfer_mb = round(input_mb + out_mb, 3) if (input_mb is not None and out_mb is not None) else input_mb

    size_info = tool_record.get("size", {}) if tool_record else {}
    static_mb = size_info.get("installed_mb")
    container_mb = size_info.get("container_image_mb")
    dep_mb = size_info.get("dependency_overhead_mb")

    static_est = MetricEstimate(
        value=static_mb,
        unit="MB",
        confidence="medium" if static_mb is not None else "unknown",
        estimation_method="registry_size_installed_mb",
        measured=False,
    )
    container_est = MetricEstimate(
        value=container_mb,
        unit="MB",
        confidence="medium" if container_mb is not None else "unknown",
        estimation_method="registry_size_container_image_mb",
        measured=False,
    )
    dep_est = MetricEstimate(
        value=dep_mb,
        unit="MB",
        confidence="medium" if dep_mb is not None else "unknown",
        estimation_method="registry_size_dependency_overhead_mb",
        measured=False,
    )
    temp_est = MetricEstimate(
        value=temp_mb,
        unit="MB",
        confidence="low" if temp_mb is not None else "unknown",
        estimation_method="profile_temp_storage_multiplier",
        measured=False,
    )
    out_est = MetricEstimate(
        value=out_mb,
        unit="MB",
        confidence="low" if out_mb is not None else "unknown",
        estimation_method="profile_output_multiplier",
        measured=False,
    )
    transfer_est = MetricEstimate(
        value=transfer_mb,
        unit="MB",
        confidence="low" if transfer_mb is not None else "unknown",
        estimation_method="input_plus_estimated_output",
        measured=False,
    )

    known_disk_parts = [v for v in (static_mb, container_mb, dep_mb, input_mb, temp_mb, out_mb) if v is not None]
    total_disk_mb = round(sum(known_disk_parts), 3) if (temp_mb is not None and out_mb is not None) else None
    total_storage_est = MetricEstimate(
        value=total_disk_mb,
        unit="MB",
        confidence="low" if total_disk_mb is not None else "unknown",
        estimation_method="sum_disk_footprints_excluding_ram",
        measured=False,
    )

    return FootprintReport(
        job_id=str(uuid.uuid4()),
        tool_id=inputs.tool_id,
        static_installation_mb=static_est,
        container_overhead_mb=container_est,
        dependency_overhead_mb=dep_est,
        runtime_ram_mb=ram_est,
        estimated_cpu_cores=cpu_est,
        estimated_gpu_vram_mb=gpu_est,
        estimated_runtime_seconds=runtime_est,
        temporary_storage_mb=temp_est,
        input_size_mb=input_est,
        output_size_mb=out_est,
        transfer_size_mb=transfer_est,
        total_expected_storage_mb=total_storage_est,
        measured_footprint=None,
        notes=notes,
    )


def attach_measured_footprint(report: FootprintReport, measured: MeasuredFootprint) -> FootprintReport:
    """Attaches actual post-run measurements without mutating pre-run predictions."""
    report.measured_footprint = measured
    return report
