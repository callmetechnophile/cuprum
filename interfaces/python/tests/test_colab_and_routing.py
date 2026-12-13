"""Tests for ComputeRouterClient, mocked Google Colab CLI adapter, and hybrid workflows."""

from __future__ import annotations

import json
import sys
from pathlib import Path
from typing import Any

import pytest

ROOT_DIR = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT_DIR))
sys.path.insert(0, str(ROOT_DIR / "adapters" / "google-colab"))

from colab_cli_adapter import (  # noqa: E402
    CliResult,
    ColabAdapterError,
    GoogleColabCliAdapter,
)
from cuprum_api import (  # noqa: E402
    CuprumClient,
    IpcTransportError,
    RoutingAbortedError,
    format_routing_prompt,
)
from workloads.workflows.staged_workflow import (  # noqa: E402
    StagedHybridWorkflow,
    WorkflowStageSpec,
    build_standard_hybrid_workflow,
    validate_hybrid_via_rust,
)


class RoutingMockTransport:
    def __init__(self) -> None:
        self.confirmed_jobs: list[dict[str, Any]] = []
        self.validated_workflows: list[dict[str, Any]] = []

    def call(self, operation: str, payload: dict[str, Any] | None = None) -> Any:
        payload = payload or {}
        if operation == "analyze_workload":
            return {
                "footprint": {"job_id": "22222222-2222-4222-8222-222222222222", "tool_id": payload["tool_id"]},
                "routing": {
                    "job_id": "22222222-2222-4222-8222-222222222222",
                    "prompt": "Where do you want to run this simulation?",
                    "recommended_environment": "colab_gpu",
                    "recommendation_reason": "Estimated local GPU memory is insufficient.",
                    "options": [
                        {"environment": "local", "compatible": False, "reason": "Insufficient local VRAM."},
                        {"environment": "colab_cpu", "compatible": True, "reason": "CPU supported."},
                        {"environment": "colab_gpu", "compatible": True, "reason": "Compatible GPU detected."},
                    ],
                    "user_confirmation_required": True,
                    "execution_started": False,
                },
            }
        if operation == "confirm_execution":
            if payload["selected_environment"] == "local":
                raise IpcTransportError("POLICY_REJECTED", "Incompatible local environment")
            self.confirmed_jobs.append(payload)
            return {"job_id": payload["job_id"], "state": "queued", "environment": payload["selected_environment"]}
        if operation == "validate_hybrid_workflow":
            stages = payload.get("stages", [])
            if not stages or any(not s.get("output_files") for s in stages):
                raise IpcTransportError("SCHEDULER_ERROR", "Unpartitionable workflow")
            self.validated_workflows.append(payload)
            return {"valid": True, "workflow_id": payload["workflow_id"], "stage_count": len(stages)}
        raise IpcTransportError("UNKNOWN_OPERATION", operation)


class MockColabCliRunner:
    def __init__(self) -> None:
        self.invocations: list[list[str]] = []

    def run(self, args: list[str], timeout: float = 60.0) -> CliResult:
        self.invocations.append(args)
        if args[1:3] == ["auth", "status"]:
            return CliResult(0, json.dumps({"authenticated": True}), "")
        if args[1:3] == ["runtime", "list"]:
            return CliResult(
                0,
                json.dumps(
                    {
                        "runtimes": [
                            {
                                "runtime_id": "rt-t4-01",
                                "accelerator": "gpu",
                                "gpu_model": "Tesla T4",
                                "vram_mb": 15360,
                                "ram_mb": 12800,
                                "connected": True,
                            }
                        ]
                    }
                ),
                "",
            )
        if args[1:3] == ["runtime", "create"]:
            return CliResult(
                0,
                json.dumps({"runtime_id": "rt-created", "accelerator": "gpu", "vram_mb": 15360}),
                "",
            )
        if args[1] == "cp":
            dest = Path(args[3])
            if ":" not in args[3]:
                dest.parent.mkdir(parents=True, exist_ok=True)
                dest.write_text("artifact-data", encoding="utf-8")
            return CliResult(0, "copied", "")
        if args[1] == "exec":
            return CliResult(0, "simulation finished", "")
        if args[1:3] == ["runtime", "delete"]:
            return CliResult(0, "deleted", "")
        return CliResult(1, "", f"unexpected command: {args}")


def test_router_rejects_incompatible_choice_and_never_falls_back_silently() -> None:
    transport = RoutingMockTransport()
    client = CuprumClient(transport=transport)

    # First answer picks incompatible 'local'; router must re-prompt and accept 'colab_gpu'
    choices = iter(["local", "colab_gpu"])
    prompts_seen: list[str] = []

    def prompt_fn(decision: dict[str, Any]) -> str:
        prompts_seen.append(format_routing_prompt(decision))
        return next(choices)

    result = client.router.route_with_confirmation("pytorch", prompt_fn=prompt_fn, gpu_requested=True)
    assert len(prompts_seen) == 2
    assert "Where do you want to run this simulation?" in prompts_seen[0]
    assert "incompatible" in prompts_seen[1].lower()
    assert result["scheduled_job"]["environment"] == "colab_gpu"

    with pytest.raises(RoutingAbortedError):
        client.router.route_with_confirmation("pytorch", prompt_fn=lambda _: "cancel")


def test_mocked_colab_cli_lifecycle_and_bootstrap_rules(tmp_path: Path) -> None:
    runner = MockColabCliRunner()
    adapter = GoogleColabCliAdapter(runner=runner)

    assert adapter.check_authentication() is True
    rt = adapter.discover_runtime()
    assert rt is not None and rt.gpu_model == "Tesla T4"

    manifest_tools = json.loads((ROOT_DIR / "registry" / "data" / "electronics-tools.json").read_text(encoding="utf-8"))
    kicad = next(
        t for c in manifest_tools["categories"] for t in c["tools"] if t["tool_id"] == "kicad"
    )
    pytorch = next(
        t for c in manifest_tools["categories"] for t in c["tools"] if t["tool_id"] == "pytorch"
    )

    with pytest.raises(ColabAdapterError):
        adapter.build_bootstrap_script(kicad)

    bootstrap = adapter.build_bootstrap_script(pytorch)
    assert "podman" not in bootstrap.lower()
    assert "pip install torch" in bootstrap

    input_file = tmp_path / "train.py"
    input_file.write_text("print('ok')\n", encoding="utf-8")

    with pytest.raises(PermissionError):
        adapter.upload_inputs(rt.runtime_id, [input_file], "/content/work", user_authorized=False)

    upload_res = adapter.upload_inputs(rt.runtime_id, [input_file], "/content/work", user_authorized=True)
    assert upload_res["uploaded"][0]["size_bytes"] > 0

    exec_res = adapter.execute_script(rt.runtime_id, "/content/work/train.py")
    assert exec_res.exit_code == 0

    dl_res = adapter.retrieve_artifacts(
        rt.runtime_id,
        ["/content/work/model.pt"],
        tmp_path / "artifacts",
        checkpoint_paths=["/content/work/ckpt.pt"],
    )
    assert len(dl_res.retrieved_artifacts) == 1
    assert len(dl_res.checkpoints) == 1

    adapter.cleanup_runtime(rt.runtime_id)


def test_hybrid_workflow_validation_via_rust_ipc() -> None:
    transport = RoutingMockTransport()
    wf = build_standard_hybrid_workflow(
        "tcad-ml-hybrid",
        preprocess_tool="gmsh",
        compute_tool="pytorch",
        postprocess_tool="numpy",
    )
    res = validate_hybrid_via_rust(transport, wf)
    assert res["valid"] is True
    assert res["stage_count"] == 3

    bad_wf = StagedHybridWorkflow(
        workflow_id="bad",
        stages=[
            WorkflowStageSpec(
                stage_id="broken",
                tool_id="gmsh",
                environment="local",
                input_files=["a.geo"],
                output_files=[],
                dependencies=["gmsh"],
                estimated_transfer_mb=0.0,
            )
        ],
    )
    with pytest.raises(IpcTransportError):
        validate_hybrid_via_rust(transport, bad_wf)
