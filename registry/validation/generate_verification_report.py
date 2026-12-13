"""Generates machine-readable registry/reports/verification-report.json."""

from __future__ import annotations

import json
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

ROOT_DIR = Path(__file__).resolve().parents[2]
MANIFEST_PATH = ROOT_DIR / "registry" / "data" / "electronics-tools.json"
REPORT_PATH = ROOT_DIR / "registry" / "reports" / "verification-report.json"

CATEGORY_IMAGE_DIRS = {
    "cuprum-tcad": "tcad",
    "cuprum-icdesign": "icdesign",
    "cuprum-fpga": "fpga",
    "cuprum-pcb": "pcb",
    "cuprum-embedded": "embedded",
    "cuprum-toolchain": "programming_build",
    "cuprum-instrumentation": "instrumentation",
    "cuprum-rf-dsp": "rf-dsp",
    "cuprum-aiml": "aiml",
    "cuprum-infra": "infrastructure_devops",
    "cuprum-docs": "documentation",
}

INVESTIGATED_20_TOOLS = {
    "moose": ("optional_source_recipe_pending_live_build", "Requires dedicated libMesh/PETSc MPI environment."),
    "gpaw": ("optional_layer_defined", "Defined in environments/tcad/Containerfile.optional; requires live Buildah check."),
    "openvaf": ("optional_layer_defined", "Defined in environments/icdesign/Containerfile.optional; requires Rust+LLVM build."),
    "netgen": ("optional_layer_defined", "Defined in environments/icdesign/Containerfile.optional; source build pending."),
    "openroad": ("optional_layer_defined", "Requires OpenROAD build/release package; pending live container verification."),
    "opensta": ("optional_layer_defined", "Requires CMake source build; pending live container verification."),
    "surelog": ("optional_layer_defined", "Requires CMake source build; pending live container verification."),
    "verible": ("optional_layer_defined", "Requires upstream release tarball extraction; pending live verification."),
    "symbiyosys": ("optional_layer_defined", "Requires YosysHQ/sby source install; pending live verification."),
    "prjxray": ("optional_layer_defined", "Requires f4pga/prjxray source/database setup; pending live verification."),
    "openems": ("optional_layer_defined", "Defined in environments/pcb/Containerfile.optional; source build pending."),
    "qucs_s": ("optional_layer_defined", "Defined in environments/pcb/Containerfile.optional; upstream deb/release pending."),
    "librepcb": ("optional_layer_defined", "Defined in environments/pcb/Containerfile.optional; upstream binary pending."),
    "flatcam": ("requires_validation", "Upstream Python GUI dependency compatibility requires validation on Debian 13."),
    "sky130_pdk": ("external_pdk_data_layer", "Data-only PDK stored outside base image in /mnt/d/Electronics/pdks via ciel/open_pdks."),
    "gf180mcu_pdk": ("external_pdk_data_layer", "Data-only PDK stored outside base image in /mnt/d/Electronics/pdks via ciel/open_pdks."),
    "asap7_pdk": ("external_pdk_data_layer", "Data-only PDK fetched via git outside executable container base image."),
    "renode": ("optional_binary_release", "Requires Antmicro release deb/tarball; pending live Debian 13 verification."),
    "apache_tvm": ("optional_layer_defined", "Defined in environments/aiml/Containerfile.optional; C++ LLVM source build pending."),
    "llama_cpp": ("optional_layer_defined", "Defined in environments/aiml/Containerfile.optional; CMake build pending."),
}


def generate_report() -> dict[str, Any]:
    manifest = json.loads(MANIFEST_PATH.read_text(encoding="utf-8"))
    all_tools = [tool for cat in manifest["categories"] for tool in cat["tools"]]

    status_counts: dict[str, int] = {
        "verified": 0,
        "partially_verified": 0,
        "requires_validation": 0,
        "unverified": 0,
        "unsupported": 0,
        "deprecated": 0,
    }
    missing_repositories: list[str] = []
    missing_versions: list[str] = []
    missing_size_estimates: list[str] = []
    missing_licenses: list[str] = []

    container_recipes: dict[str, str] = {}
    for img, folder in CATEGORY_IMAGE_DIRS.items():
        cf = ROOT_DIR / "environments" / folder / "Containerfile"
        container_recipes[img] = cf.read_text(encoding="utf-8").lower() if cf.exists() else ""

    covered_in_base = 0
    covered_by_optional_or_pdk = 0
    externally_managed_or_manual = 0
    tool_recipe_status: dict[str, dict[str, Any]] = {}

    for tool in all_tools:
        tid = tool["tool_id"]
        st = tool["verification"]["status"]
        status_counts[st] = status_counts.get(st, 0) + 1

        if not tool["sources"]["repository"]:
            missing_repositories.append(tid)
        if tool["version"]["latest_stable"] is None:
            missing_versions.append(tid)
        if (
            tool["size"]["download_mb"] is None
            and tool["size"]["installed_mb"] is None
            and tool["size"]["container_image_mb"] is None
        ):
            missing_size_estimates.append(tid)
        if not tool["license"]:
            missing_licenses.append(tid)

        img = tool["container"]["category_image"]
        cf_text = container_recipes.get(img, "")
        pkg_hint = (tool["sources"]["package_source"] or "").split("/")[0].replace("apt:", "").replace("pypi:", "").strip().lower()
        in_base = bool(
            (pkg_hint and pkg_hint in cf_text)
            or tid.replace("_", "-") in cf_text
            or tool["name"].lower() in cf_text
        )

        if tool["proprietary_restrictions"]["is_proprietary"]:
            strategy = "externally_managed_proprietary"
            externally_managed_or_manual += 1
        elif in_base:
            strategy = "category_containerfile_base"
            covered_in_base += 1
        elif tid in INVESTIGATED_20_TOOLS:
            strategy = INVESTIGATED_20_TOOLS[tid][0]
            covered_by_optional_or_pdk += 1
        else:
            strategy = "optional_feature_layer_needed"
            covered_by_optional_or_pdk += 1

        tool_recipe_status[tid] = {
            "category_image": img,
            "container_strategy": strategy,
            "live_build_tested": False,
        }

    category_containerfiles_present = {
        img: (ROOT_DIR / "environments" / folder / "Containerfile").exists()
        for img, folder in CATEGORY_IMAGE_DIRS.items()
    }

    report = {
        "generated_at": datetime.now(timezone.utc).isoformat(),
        "registry_version": manifest["registry_version"],
        "excluded_externally_managed": manifest.get("excluded_externally_managed", []),
        "total_tools": len(all_tools),
        "verified_tools": status_counts["verified"],
        "partially_verified_tools": status_counts["partially_verified"],
        "requires_validation_tools": status_counts["requires_validation"],
        "unverified_tools": status_counts["unverified"],
        "unsupported_tools": status_counts["unsupported"],
        "deprecated_tools": status_counts["deprecated"],
        "missing_repositories_count": len(missing_repositories),
        "missing_repositories": missing_repositories,
        "missing_versions_count": len(missing_versions),
        "missing_versions": missing_versions,
        "missing_size_estimates_count": len(missing_size_estimates),
        "missing_size_estimates": missing_size_estimates,
        "missing_licenses_count": len(missing_licenses),
        "missing_licenses": missing_licenses,
        "container_recipe_coverage": {
            "category_containerfiles_present": category_containerfiles_present,
            "all_11_categories_have_containerfile": all(category_containerfiles_present.values()),
            "tools_in_base_containerfiles": covered_in_base,
            "tools_in_optional_or_pdk_layers": covered_by_optional_or_pdk,
            "tools_externally_managed_proprietary": externally_managed_or_manual,
            "live_build_verified": False,
            "investigated_20_tools": {
                k: {"strategy": v[0], "notes": v[1]} for k, v in INVESTIGATED_20_TOOLS.items()
            },
            "per_tool_strategy": tool_recipe_status,
        },
        "notes": (
            "Repositories and licenses were verified via web lookup, while latest_stable versions, "
            "size estimates, and live Containerfile builds remain null/unverified until executed "
            "inside a live Debian 13 WSL2 Buildah/Podman runtime."
        ),
    }
    REPORT_PATH.parent.mkdir(parents=True, exist_ok=True)
    REPORT_PATH.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    return report


if __name__ == "__main__":
    rep = generate_report()
    print(
        f"Generated verification-report.json: total={rep['total_tools']}, "
        f"all_11_containerfiles={rep['container_recipe_coverage']['all_11_categories_have_containerfile']}, "
        f"in_base={rep['container_recipe_coverage']['tools_in_base_containerfiles']}"
    )
