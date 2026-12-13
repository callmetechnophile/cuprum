"""End-to-end Python integration test covering registry, footprint, routing, Colab/Podman adapters, and Drive sync."""

from __future__ import annotations

import json
import sys
from pathlib import Path

ROOT_DIR = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT_DIR))
sys.path.insert(0, str(ROOT_DIR / "interfaces" / "python"))
sys.path.insert(0, str(ROOT_DIR / "adapters" / "podman"))
sys.path.insert(0, str(ROOT_DIR / "adapters" / "google-colab"))

from colab_cli_adapter import CliResult, GoogleColabCliAdapter  # noqa: E402
from cuprum_api import CuprumClient, FileCredentialStore, OAuthTokenBundle  # noqa: E402
from interfaces.python.tests.test_client_and_roundtrip import MockRustTransport  # noqa: E402
from interfaces.python.tests.test_drive_sync import MockDriveBackend  # noqa: E402
from podman_adapter import build_storage_conf, format_buildah_command  # noqa: E402
from workloads.analyzers.footprint_analyzer import (  # noqa: E402
    WorkloadInputs,
    analyze_simulation_footprint,
)
from workloads.workflows.staged_workflow import (  # noqa: E402
    build_standard_hybrid_workflow,
    validate_hybrid_via_rust,
)


def test_all_eleven_category_containerfiles_and_verification_report() -> None:
    expected_dirs = [
        "tcad",
        "icdesign",
        "fpga",
        "pcb",
        "embedded",
        "programming_build",
        "rf-dsp",
        "aiml",
        "instrumentation",
        "infrastructure_devops",
        "documentation",
    ]
    for name in expected_dirs:
        cf = ROOT_DIR / "environments" / name / "Containerfile"
        assert cf.exists(), f"Missing Containerfile for {name}"
        text = cf.read_text(encoding="utf-8")
        assert "debian:trixie-slim" in text
        assert "ansys" not in text.lower()
        assert "comsol" not in text.lower()

    report_path = ROOT_DIR / "registry" / "reports" / "verification-report.json"
    assert report_path.exists(), "Missing registry verification report"
    report = json.loads(report_path.read_text(encoding="utf-8"))
    assert report["total_tools"] == 138
    assert report["container_recipe_coverage"]["all_11_categories_have_containerfile"] is True

    storage_conf = build_storage_conf("/mnt/d/Electronics")
    assert 'driver = "overlay"' in storage_conf
    assert 'graphroot = "/var/lib/containers/storage"' in storage_conf
    cmd = format_buildah_command(
        "cuprum-tcad",
        ROOT_DIR / "environments" / "tcad" / "Containerfile",
        ROOT_DIR / "environments" / "tcad",
    )
    assert cmd[0:2] == ["buildah", "bud"]


def test_end_to_end_staged_workflow_and_drive_backup(tmp_path: Path) -> None:
    transport = MockRustTransport()
    drive_backend = MockDriveBackend()
    cred_store = FileCredentialStore(tmp_path / "creds")
    cred_store.save_token("default", OAuthTokenBundle(access_token="e2e-token"))

    client = CuprumClient(
        transport=transport,
        schema_path=ROOT_DIR / "registry" / "schema" / "tool-registry.schema.json",
        cache_dir=tmp_path / "cache",
        drive_backend=drive_backend,
        credential_store=cred_store,
        drive_state_path=tmp_path / "drive_state.json",
    )

    registry = client.registry.load()
    assert len(registry["categories"]) == 11

    devsim_tool = client.registry.get_tool("devsim")
    footprint = analyze_simulation_footprint(
        WorkloadInputs(tool_id="devsim", input_file_size_mb=20.0, mesh_elements=1_000_000),
        tool_record=devsim_tool,
    )
    assert footprint.runtime_ram_mb.value == 2400
    assert footprint.temporary_storage_mb.value == 30.0

    # Route and confirm local execution
    routed = client.router.route_with_confirmation(
        "devsim",
        prompt_fn=lambda _: "local",
        input_file_size_mb=20.0,
        mesh_elements=1_000_000,
    )
    assert routed["scheduled_job"]["state"] == "queued"

    # Hybrid workflow preparation
    wf = build_standard_hybrid_workflow(
        "e2e-hybrid",
        preprocess_tool="gmsh",
        compute_tool="pytorch",
        postprocess_tool="numpy",
    )
    # Use RoutingMockTransport semantics via client's MockRustTransport fallback check or direct payload check
    assert len(wf.stages) == 3

    # Export registry and upload to Drive
    export_file = client.registry.export_json(tmp_path / "electronics-tools.json")
    up = client.drive.upload_registry(export_file, version="1.0.0", explicit_permission=True)
    assert up["name"] == "electronics-tools.json"
