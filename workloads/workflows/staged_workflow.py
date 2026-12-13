"""Staged hybrid workflow definition and Rust-validated execution state tracking."""

from __future__ import annotations

from dataclasses import asdict, dataclass, field
from typing import Any

from cuprum_api.ipc import IpcTransport


@dataclass(slots=True)
class WorkflowStageSpec:
    stage_id: str
    tool_id: str
    environment: str  # "local" | "colab_cpu" | "colab_gpu" | "colab_tpu"
    input_files: list[str]
    output_files: list[str]
    dependencies: list[str]
    estimated_transfer_mb: float
    checkpoint_enabled: bool = True
    depends_on_stages: list[str] = field(default_factory=list)
    failure_recovery: str = "resume_from_checkpoint"


@dataclass(slots=True)
class StagedHybridWorkflow:
    workflow_id: str
    stages: list[WorkflowStageSpec]

    def to_payload(self) -> dict[str, Any]:
        return {
            "workflow_id": self.workflow_id,
            "stages": [
                {
                    "stage_id": s.stage_id,
                    "tool_id": s.tool_id,
                    "environment": s.environment,
                    "input_files": s.input_files,
                    "output_files": s.output_files,
                    "dependencies": s.dependencies,
                    "estimated_transfer_mb": s.estimated_transfer_mb,
                    "checkpoint_enabled": s.checkpoint_enabled,
                    "depends_on_stages": s.depends_on_stages,
                }
                for s in self.stages
            ],
        }


def build_standard_hybrid_workflow(
    workflow_id: str,
    *,
    preprocess_tool: str,
    compute_tool: str,
    postprocess_tool: str,
    colab_runtime: str = "colab_gpu",
    raw_input: str = "input.geo",
    staged_input: str = "mesh.msh",
    compute_output: str = "checkpoint_result.pt",
    final_output: str = "summary_report.csv",
    transfer_mb: float = 50.0,
) -> StagedHybridWorkflow:
    """Creates a canonical Local -> Colab -> Local staged workflow."""
    return StagedHybridWorkflow(
        workflow_id=workflow_id,
        stages=[
            WorkflowStageSpec(
                stage_id="local_preprocess",
                tool_id=preprocess_tool,
                environment="local",
                input_files=[raw_input],
                output_files=[staged_input],
                dependencies=[preprocess_tool],
                estimated_transfer_mb=0.0,
                checkpoint_enabled=True,
                depends_on_stages=[],
            ),
            WorkflowStageSpec(
                stage_id="colab_compute",
                tool_id=compute_tool,
                environment=colab_runtime,
                input_files=[staged_input],
                output_files=[compute_output],
                dependencies=[compute_tool],
                estimated_transfer_mb=transfer_mb,
                checkpoint_enabled=True,
                depends_on_stages=["local_preprocess"],
            ),
            WorkflowStageSpec(
                stage_id="local_postprocess",
                tool_id=postprocess_tool,
                environment="local",
                input_files=[compute_output],
                output_files=[final_output],
                dependencies=[postprocess_tool],
                estimated_transfer_mb=round(transfer_mb * 0.25, 2),
                checkpoint_enabled=False,
                depends_on_stages=["colab_compute"],
            ),
        ],
    )


def validate_hybrid_via_rust(transport: IpcTransport, workflow: StagedHybridWorkflow) -> dict[str, Any]:
    """Routes hybrid workflow partitioning validation strictly through the Rust core."""
    return transport.call("validate_hybrid_workflow", workflow.to_payload())
