"""End-to-end integration tests for Cuprum's inbuilt Tool Library, Version Discovery, and Update System."""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import time
import tomllib
import uuid
from pathlib import Path

import jsonschema
import pytest

ROOT_DIR = Path(__file__).resolve().parents[2]
SCHEMA_DIR = ROOT_DIR / "registry" / "schema"
CATALOG_DIR = ROOT_DIR / "registry" / "catalog"


def _find_rust_bin(name: str) -> Path | None:
    exe = f"{name}.exe" if os.name == "nt" else name
    candidates: list[Path] = []
    if env_target := os.environ.get("CARGO_TARGET_DIR"):
        candidates.extend([Path(env_target) / "debug" / exe, Path(env_target) / "release" / exe])
    candidates.extend([
        ROOT_DIR / "core" / "rust" / "target" / "debug" / exe,
        ROOT_DIR / "core" / "rust" / "target" / "release" / exe,
    ])
    if os.name != "nt":
        candidates.extend([
            Path("/mnt/d/Electronics/cache/rust-target-linux/debug") / name,
            Path("/mnt/d/Electronics/cache/rust-target-linux/release") / name,
            Path("/usr/local/bin") / name,
        ])
    existing = [cand for cand in candidates if cand.exists() and cand.is_file()]
    if existing:
        existing.sort(key=lambda p: p.stat().st_mtime, reverse=True)
        return existing[0]
    found = shutil.which(exe)
    return Path(found) if found else None


def test_catalog_schemas_deduplication_and_exclusions() -> None:
    tool_schema = json.loads((SCHEMA_DIR / "tool.schema.json").read_text(encoding="utf-8"))
    release_schema = json.loads((SCHEMA_DIR / "release.schema.json").read_text(encoding="utf-8"))
    install_schema = json.loads((SCHEMA_DIR / "installation.schema.json").read_text(encoding="utf-8"))

    tools_doc = json.loads((CATALOG_DIR / "tools.json").read_text(encoding="utf-8"))
    cats_doc = json.loads((CATALOG_DIR / "categories.json").read_text(encoding="utf-8"))

    tools = tools_doc["tools"]
    assert len(tools) == 137
    assert len(cats_doc["categories"]) == 11

    seen_ids = set()
    for tool in tools:
        assert tool["id"] not in seen_ids, f"Duplicate canonical tool id: {tool['id']}"
        seen_ids.add(tool["id"])
        jsonschema.validate(tool, tool_schema)

    assert "ansys" not in seen_ids
    assert "comsol" not in seen_ids
    assert "vscode_server" not in seen_ids

    by_id = {t["id"]: t for t in tools}
    assert set(by_id["verilator"]["categories"]) >= {"ic_design", "fpga_rtl"}
    assert set(by_id["iverilog"]["categories"]) >= {"ic_design", "fpga_rtl"}
    assert set(by_id["git"]["categories"]) >= {"programming_build", "infrastructure_devops"}

    # Stage 0.01 Layer C per-tool OCI base & libc separation assertions
    for tid in ("typst", "k3s", "mermaid_cli"):
        pr = by_id[tid]["platform_requirements"]
        assert pr["container_base_distro"] == "alpine"
        assert pr["required_libc"] == "musl"
        assert pr["supported_host_distros"] == ["*"]
    for tid in ("openroad", "openroad_flow_scripts", "esp_idf", "zephyr_rtos"):
        pr = by_id[tid]["platform_requirements"]
        assert pr["container_base_distro"] == "ubuntu"
        assert pr["required_libc"] == "glibc"
    assert by_id["yosys"]["platform_requirements"]["container_base_distro"] == "debian"
    assert by_id["yosys"]["platform_requirements"]["required_libc"] == "glibc"

    # Validate representative release & installation schema samples
    jsonschema.validate(
        {
            "tool_id": "yosys",
            "latest_available_version": "0.53",
            "last_verified_upstream_version": "0.53",
            "discovery_status": "new_version_found",
            "last_checked_at": "2026-12-13T10:00:00Z",
            "last_successful_check_at": "2026-12-13T10:00:00Z",
            "update_available": True,
            "prerelease_allowed": False,
        },
        release_schema,
    )
    jsonschema.validate(
        {
            "tool_id": "yosys",
            "installed_version": "0.52",
            "install_state": "installed",
            "container_image": "localhost/cuprum-fpga",
            "container_digest": "sha256:abc",
            "updated_at": "2026-12-13T10:00:00Z",
        },
        install_schema,
    )


def test_version_discovery_crate_has_no_container_or_install_dependencies() -> None:
    manifest = tomllib.loads(
        (
            ROOT_DIR / "core" / "rust" / "crates" / "version-discovery-engine" / "Cargo.toml"
        ).read_text(encoding="utf-8")
    )
    deps = set(manifest.get("dependencies", {}).keys()) | set(
        manifest.get("dev-dependencies", {}).keys()
    )
    for forbidden in ("container-manager", "scheduler-engine", "execution-policy"):
        assert forbidden not in deps, (
            f"version-discovery-engine must not depend on {forbidden} (strict metadata-only rule)"
        )


def test_systemd_timer_and_provisioning_configured_for_14_days() -> None:
    timer_txt = (ROOT_DIR / "installer" / "systemd" / "cuprum-version-check.timer").read_text(
        encoding="utf-8"
    )
    service_txt = (ROOT_DIR / "installer" / "systemd" / "cuprum-version-check.service").read_text(
        encoding="utf-8"
    )
    prov_txt = (ROOT_DIR / "installer" / "provision-debian13.sh").read_text(encoding="utf-8")

    assert "OnUnitActiveSec=14d" in timer_txt
    assert "Persistent=true" in timer_txt
    assert "cuprum update check" in service_txt
    assert "cuprum-version-check.timer" in prov_txt


def test_real_rust_cli_and_daemon_tool_library_end_to_end(tmp_path: Path) -> None:
    cuprumd = _find_rust_bin("cuprumd")
    cuprum = _find_rust_bin("cuprum")
    if cuprumd is None or cuprum is None:
        pytest.skip("Compiled cuprumd/cuprum Rust binaries not present in target/debug or target/release")

    env = os.environ.copy()
    env["CUPRUM_HOME"] = str(ROOT_DIR)
    env["CUPRUM_REGISTRY_PATH"] = str(ROOT_DIR / "registry" / "data" / "electronics-tools.json")
    env["CUPRUM_SQLITE_PATH"] = str(tmp_path / "cuprum.sqlite")
    env["CUPRUM_WORKSPACE_ROOT"] = str(tmp_path / "ws")
    env["CUPRUM_SHOW_STARTUP_BANNER"] = "0"

    if os.name == "nt":
        pipe_name = rf"\\.\pipe\cuprum-lib-test-{uuid.uuid4().hex}"
        env["CUPRUM_WINDOWS_PIPE"] = pipe_name
        endpoint_args = ["--pipe", pipe_name]
    else:
        sock_path = tmp_path / "cuprum.sock"
        env["CUPRUM_SOCKET_PATH"] = str(sock_path)
        endpoint_args = ["--socket", str(sock_path)]

    proc = subprocess.Popen(
        [str(cuprumd)],
        cwd=str(ROOT_DIR),
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )
    try:
        assert proc.stdout is not None
        ready_line = proc.stdout.readline()
        assert "listening on" in ready_line, f"cuprumd failed: {ready_line!r}"
        if os.name != "nt":
            # Wait briefly for socket accept readiness
            deadline = time.time() + 3.0
            while time.time() < deadline and not (tmp_path / "cuprum.sock").exists():
                time.sleep(0.05)

        def run_cuprum(*args: str) -> dict:
            out = subprocess.check_output(
                [str(cuprum), *endpoint_args, *args],
                cwd=str(ROOT_DIR),
                env=env,
                text=True,
            )
            return json.loads(out)

        health = run_cuprum("health")
        assert health["status"] == "ok"
        assert health["schema_version"] >= 8
        assert "architecture" in health
        health_arch = health["architecture"]

        arch_rep = run_cuprum("architecture")
        assert arch_rep["host"]["os"] in {"windows", "linux", "debian", "macos"}
        assert arch_rep["host"]["architecture"] in {"amd64", "arm64", "386", "armhf", "armel"}
        assert arch_rep["host"]["process_architecture"] in {"amd64", "arm64", "386", "armhf", "armel"}
        assert arch_rep["linux_execution_available"] == health_arch["linux_execution_available"]
        assert arch_rep["linux_execution_status"] == health_arch["linux_execution_status"]
        assert arch_rep["canonical_target"] == health_arch["canonical_target"]
        assert arch_rep["linux_execution_status"] in {"available", "unavailable", "unsupported"}
        if arch_rep["linux_execution_available"]:
            assert arch_rep["canonical_target"] in {"amd64", "arm64", "386", "armhf", "armel"}
            assert arch_rep["execution"]["available"] is True
        else:
            assert arch_rep["canonical_target"] in {"undetected", "unknown"}
            assert arch_rep["execution"]["available"] is False
            assert arch_rep["architecture_consistent"] is False
        assert "execution" in arch_rep
        assert "container" in arch_rep

        doctor_rep = run_cuprum("doctor")
        assert any(chk["name"] == "architecture_preflight" for chk in doctor_rep["checks"])

        cats = run_cuprum("library", "categories")
        assert cats["total"] == 11

        lib = run_cuprum("library", "list")
        assert lib["total"] == 137

        search = run_cuprum("library", "search", "verilator")
        assert any(t["id"] == "verilator" for t in search["tools"])

        insp = run_cuprum("library", "inspect", "yosys")
        assert insp["tool"]["id"] == "yosys"
        assert "fpga_rtl" in insp["tool"]["categories"]

        plan_install = run_cuprum("tool", "install", "yosys")
        assert plan_install["tool_id"] == "yosys"
        assert run_cuprum("tool", "list")["total"] == 0  # not installed without --execute

        sched = run_cuprum("update", "schedule")
        assert sched["interval_hours"] == 336
        assert sched["metadata_only_enforced"] is True

        upd_all_preview = run_cuprum("update", "all")
        assert upd_all_preview["executed"] is False
        assert upd_all_preview["plan"]["confirmation_required"] is True

        notif = run_cuprum("notifications")
        assert notif["no_tools_modified"] is True
        assert notif["never_checked"] is True

        # vscode_server must not resolve as a catalog tool
        res_vs = subprocess.run(
            [str(cuprum), *endpoint_args, "library", "inspect", "vscode_server"],
            env=env,
            capture_output=True,
            text=True,
            timeout=20,
            check=False,
        )
        assert res_vs.returncode != 0

        # OVITO catalog metadata exposes Pro edition sales/FAQ URLs
        ovito_insp = run_cuprum("library", "inspect", "ovito")
        pro_ed = next(e for e in ovito_insp["tool"]["editions"] if e["id"] == "pro")
        assert pro_ed["sales_url"] == "https://www.ovito.org/sales/"
        assert pro_ed["faq_url"] == "https://www.ovito.org/faqs/"

        # OVITO Pro fails closed: either LicenseRequired (on compatible amd64 host) or LIBRARY_INCOMPATIBLE (on incompatible/WSL2-less host)
        res_ovito_denied = subprocess.run(
            [str(cuprum), *endpoint_args, "tool", "install", "ovito", "--edition", "pro", "--execute"],
            env=env,
            capture_output=True,
            text=True,
            timeout=20,
            check=False,
        )
        assert res_ovito_denied.returncode != 0
        combined_ovito = res_ovito_denied.stdout + "\n" + res_ovito_denied.stderr
        if ovito_insp["compatibility_ok"]:
            assert "https://www.ovito.org/sales/" in combined_ovito
            assert "https://www.ovito.org/faqs/" in combined_ovito
        else:
            assert "LIBRARY_INCOMPATIBLE" in combined_ovito

        # Authorized batch run completes cleanly without modifying proprietary vendor tools
        upd_all_yes = run_cuprum("update", "all", "--yes")
        assert upd_all_yes["executed"] is True
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            proc.kill()


def test_registry_docs_and_containers_zero_pip_npm() -> None:
    import sys

    val_dir = str(ROOT_DIR / "registry" / "validation")
    if val_dir not in sys.path:
        sys.path.insert(0, val_dir)
    import validate_registry  # type: ignore

    errors = validate_registry.validate_registry()
    assert errors == [], f"Registry/doc/Containerfile validation errors: {errors}"


def test_special_entries_ovito_and_saleae_contract() -> None:
    manifest = json.loads((ROOT_DIR / "registry" / "data" / "electronics-tools.json").read_text(encoding="utf-8"))
    by_id = {
        t["tool_id"]: t
        for c in manifest["categories"]
        for t in c["tools"]
    }
    assert len(by_id) == 137
    assert "vscode_server" not in by_id

    ovito = by_id["ovito"]
    assert ovito["container"]["installation_method"] == "conda"
    assert "conda.ovito.org" in ovito["sources"]["package_source"]
    editions = {e["id"]: e for e in ovito["editions"]}
    assert editions["basic"]["is_default"] is True
    assert editions["basic"]["requires_license"] is False
    assert editions["pro"]["requires_license"] is True
    assert editions["pro"]["sales_url"] == "https://www.ovito.org/sales/"
    assert editions["pro"]["faq_url"] == "https://www.ovito.org/faqs/"

    saleae = by_id["saleae_logic"]
    assert saleae["name"] == "Saleae Logic 2"
    assert saleae["container"]["installation_method"] == "vendor_installer"
    assert saleae["sources"]["package_source"] == "https://www.saleae.com/downloads"
    assert saleae["proprietary_restrictions"]["is_proprietary"] is True
    assert saleae["proprietary_restrictions"]["redistribution_allowed"] is False
    assert saleae["verification"]["status"] == "requires_validation"


def test_cuprum_platform_cli_reports_linux_capabilities() -> None:
    bin_path = _find_rust_bin("cuprum")
    if bin_path is None:
        pytest.skip("BLOCKED: compiled cuprum CLI binary not found")
    res = subprocess.run([str(bin_path), "platform", "--offline"], capture_output=True, text=True, check=False)
    assert res.returncode == 0, f"cuprum platform failed: {res.stderr}\n{res.stdout}"
    data = json.loads(res.stdout)
    assert "os_release" in data and "family" in data
    assert "libc" in data and "kernel" in data
    assert "package_manager" in data and "tier" in data
