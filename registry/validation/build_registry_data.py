"""Deterministic generator for Cuprum registry JSON manifests.

All upstream URLs and licenses reflect verified public sources. Unverified
versions, sizes, and remote runtime compatibility remain null / requires_validation.
"""

from __future__ import annotations

import hashlib
import json
import re
from pathlib import Path
from typing import Any

import yaml

ROOT_DIR = Path(__file__).resolve().parents[2]
DATA_DIR = Path(__file__).resolve().parents[1] / "data"
MEASURED_PATH = DATA_DIR / "measured-metrics.json"
TOOL_DEPS_YAML_PATH = ROOT_DIR / "dependencies" / "tool-dependencies.yaml"

CATEGORY_ENV_FOLDERS: dict[str, str] = {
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

BLOCKED_TOOLS: dict[str, str] = {
    "openvaf": "OpenVAF-v23.5.0 requires llvm/Transforms/IPO/PassManagerBuilder.h (removed in LLVM 17; Debian 13 ships LLVM 19.1.7) and lacks an official Linux binary release.",
    "saleae_logic": "Proprietary closed-source vendor AppImage (redistribution forbidden); requires host GUI, /etc/udev/rules.d/99-SaleaeLogic.rules, and physical Saleae USB hardware.",
    "apache_tvm": "Requires full CMake/LLVM C++/Python source build Containerfile (no verified upstream package/wheel on Debian 13 Trixie).",
}
TIMESTAMP = "2026-12-13T01:35:00+05:30"
BASE_DEBIAN = "docker.io/library/debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0"
BASE_ALPINE = "docker.io/library/alpine:3.21@sha256:bc21487101ae47172509130ee1092cc273a831968d64b617776d1f69c81e42ab"
BASE_UBUNTU = "docker.io/library/ubuntu:24.04"
BASE_FEDORA = "docker.io/library/fedora:41"
BASE_ROCKY = "quay.io/rockylinux/rockylinux:9-minimal"

TOOL_CONTAINER_BASES: dict[str, tuple[str, str, str]] = {
    "typst": ("alpine", BASE_ALPINE, "musl"),
    "k3s": ("alpine", BASE_ALPINE, "musl"),
    "mermaid_cli": (
        "alpine",
        "ghcr.io/mermaid-js/mermaid-cli/mermaid-cli@sha256:18938e53497376d524e04b1fc0bf7b6d61a491ce9ff7032bb2855d57155acb10",
        "musl",
    ),
    "openroad": (
        "ubuntu",
        "docker.io/openroad/orfs@sha256:b4e9e4fcc2a7a995c4d69d8264de2ca6234aa369ccc97a56df55c30d7b8d001f",
        "glibc",
    ),
    "openroad_flow_scripts": (
        "ubuntu",
        "docker.io/openroad/orfs@sha256:b4e9e4fcc2a7a995c4d69d8264de2ca6234aa369ccc97a56df55c30d7b8d001f",
        "glibc",
    ),
    "esp_idf": (
        "ubuntu",
        "docker.io/espressif/idf@sha256:7a09f31a33e197944e2d4ea842340aaffded26bd7e093b0c4f811c7fbfabdd16",
        "glibc",
    ),
    "zephyr_rtos": (
        "ubuntu",
        "ghcr.io/zephyrproject-rtos/ci@sha256:8d1eb4e9d20d68f7c542260ab0ba198f17508a3667f46f63b2cca20d0785c189",
        "glibc",
    ),
}

# Architecture classifications:
# - AMD64-only: binary/vendor/Containerfile recipes currently verified strictly for amd64/x86_64
# - NOARCH: architecture-independent PDKs/kernel header trees (native deps still checked per target)
# - Default multi-arch (amd64 + arm64): official Debian 13 Trixie APT packages and multi-arch OCI images
AMD64_ONLY_TOOLS = {
    "ovito",
    "moose",
    "openvaf",
    "openroad",
    "openroad_flow_scripts",
    "surelog",
    "prjxray",
    "flatcam",
    "qucs_s",
    "librepcb",
    "pcb_tools",
    "renode",
    "saleae_logic",
    "cocotb",
    "skidl",
    "platformio_core",
    "west",
    "scikit_rf",
    "hf_transformers",
    "jax",
    "duckdb",
    "dvc",
    "devsim",
    "cace",
    "kikit",
    "gerbonara",
    "openhtf",
    "litert",
    "apache_tvm",
}

NOARCH_TOOLS = {
    "sky130_pdk",
    "gf180mcu_pdk",
    "asap7_pdk",
    "freertos",
}


def _default_architectures_for(tool_id: str) -> list[str]:
    if tool_id in NOARCH_TOOLS:
        return ["noarch"]
    if tool_id in AMD64_ONLY_TOOLS:
        return ["amd64"]
    return ["amd64", "arm64"]


def _build_arch_artifacts(
    tool_id: str,
    arches: list[str],
    pkg: str | None,
    repo: str | None,
    deps: list[str] | None,
    install_cmd: str | None,
    update_cmd: str | None,
    verify_cmd: str | None,
) -> dict[str, dict[str, Any]]:
    pkg_name = pkg.split(":", 1)[1].strip() if pkg and ":" in pkg else pkg
    artifact_url = pkg if (pkg and pkg.startswith("https://")) else repo
    oci_map = {
        "amd64": ["linux/amd64"],
        "arm64": ["linux/arm64"],
        "386": ["linux/386"],
        "armhf": ["linux/arm/v7"],
        "armel": ["linux/arm/v5"],
        "noarch": ["linux/amd64", "linux/arm64"],
        "all": ["linux/amd64", "linux/arm64"],
    }
    artifacts: dict[str, dict[str, Any]] = {}
    for arch in arches:
        artifacts[arch] = {
            "package_name": pkg_name,
            "artifact_url": artifact_url,
            "sha256": None,
            "asset_architecture": arch,
            "oci_platforms": oci_map.get(arch, [f"linux/{arch}"]),
            "dependencies": deps or [],
            "install_command": install_cmd,
            "update_command": update_cmd,
            "verification_command": verify_cmd,
        }
    return artifacts


def make_tool(
    tool_id: str,
    name: str,
    subcategory: str,
    purpose: str,
    category_image: str,
    *,
    website: str | None = None,
    repo: str | None = None,
    docs: str | None = None,
    pkg: str | None = None,
    official_upstream: bool = True,
    license_name: str | None = None,
    proprietary: bool = False,
    redistribution_allowed: bool = True,
    prop_notes: str | None = None,
    install_method: str | None = None,
    install_cmd: str | None = None,
    update_cmd: str | None = None,
    uninstall_cmd: str | None = None,
    entrypoint: str | None = None,
    verify_cmd: str | None = None,
    deps: list[str] | None = None,
    sys_libs: list[str] | None = None,
    gui: bool = False,
    privileged: bool = False,
    hw_access: list[str] | None = None,
    min_cpu: int | None = None,
    ram_mb: int | None = None,
    gpu_req: bool = False,
    gpu_backend: str | None = None,
    cuda_ver: str | None = None,
    colab_compat: str = "requires_validation",
    supported_modes: list[str] | None = None,
    verif_status: str = "partially_verified",
    verif_notes: str | None = None,
    editions: list[dict[str, Any]] | None = None,
    latest_stable: str | None = None,
    architectures: list[str] | None = None,
) -> dict[str, Any]:
    if supported_modes is None:
        supported_modes = ["local"]
    arches = architectures or _default_architectures_for(tool_id)
    base_distro, base_image, required_libc = TOOL_CONTAINER_BASES.get(
        tool_id,
        ("debian", BASE_DEBIAN, "any" if arches == ["noarch"] else "glibc"),
    )
    kernel_caps = ["user_namespaces"]
    if gpu_req or gpu_backend:
        kernel_caps.append("gpu")
    if gui:
        kernel_caps.append("gui")
    if hw_access:
        kernel_caps.append("usb")
    record: dict[str, Any] = {
        "tool_id": tool_id,
        "name": name,
        "subcategory": subcategory,
        "purpose": purpose,
        "sources": {
            "official_website": website,
            "repository": repo,
            "documentation": docs,
            "package_source": pkg,
            "is_official_upstream": official_upstream,
        },
        "version": {
            "latest_stable": latest_stable,
            "pinned_version": None,
            "verification_status": "verified" if (verif_status == "verified" and latest_stable) else "requires_validation",
        },
        "size": {
            "download_mb": None,
            "installed_mb": None,
            "container_image_mb": None,
            "dependency_overhead_mb": None,
            "estimate_confidence": "unknown",
            "measurement_source": None,
        },
        "dependencies": deps or [],
        "system_libraries": sys_libs or [],
        "container": {
            "category_image": category_image,
            "base_image": base_image,
            "installation_method": install_method,
            "run_command": entrypoint,
            "volumes": ["/workspace:/workspace"],
            "environment_variables": [],
            "privileged": privileged,
            "gui_required": gui,
            "hardware_access": hw_access or [],
        },
        "hardware_requirements": {
            "minimum_cpu_cores": min_cpu,
            "recommended_ram_mb": ram_mb,
            "gpu_required": gpu_req,
            "gpu_backend": gpu_backend,
            "cuda_version": cuda_ver,
            "required_os": ["linux"],
            "architecture": arches,
            "architecture_artifacts": _build_arch_artifacts(
                tool_id,
                arches,
                pkg,
                repo,
                deps,
                install_cmd,
                update_cmd,
                verify_cmd,
            ),
        },
        "execution": {
            "supported_modes": supported_modes,
            "colab_compatibility": colab_compat,
            "entrypoint": entrypoint,
            "verification_command": verify_cmd,
        },
        "license": license_name,
        "proprietary_restrictions": {
            "is_proprietary": proprietary,
            "redistribution_allowed": redistribution_allowed,
            "notes": prop_notes,
        },
        "installation": {
            "install_command": install_cmd,
            "update_command": update_cmd,
            "uninstall_command": uninstall_cmd,
        },
        "verification": {
            "status": verif_status,
            "last_checked": TIMESTAMP,
            "notes": verif_notes or "Repository and license verified via web lookup; version tag and binary sizes require container runtime validation.",
        },
        "platform_requirements": {
            "container_base_distro": base_distro,
            "container_base_image": base_image,
            "required_libc": required_libc,
            "supported_host_distros": ["*"],
            "required_kernel_capabilities": kernel_caps,
        },
    }
    if editions is not None:
        record["editions"] = editions
    return record


def build_categories() -> tuple[list[dict[str, Any]], dict[str, list[str]]]:
    t = make_tool
    cat_a = {
        "category_id": "semiconductor_tcad",
        "category_name": "Semiconductor Engineering and TCAD",
        "description": "Semiconductor simulation, device modelling, finite element analysis, and atomistic materials computation.",
        "tools": [
            t("devsim", "DEVSIM", "Device Simulation", "TCAD finite-volume semiconductor device simulator with Python scripting.", "cuprum-tcad",
              website="https://devsim.org", repo="https://github.com/devsim/devsim", docs="https://devsim.org",
              pkg="venv:semiconductor_tcad-devsim (devsim==2.13.1)", license_name="Apache-2.0", install_method="venv",
              install_cmd="buildah bud --network=host -f environments/tcad/tools/devsim.Containerfile -t localhost/cuprum-tool-devsim:latest environments/tcad/tools",
              update_cmd="buildah bud --network=host --build-arg TOOL_VERSION=${TOOL_VERSION} -f environments/tcad/tools/devsim.Containerfile -t localhost/cuprum-tool-devsim:latest environments/tcad/tools",
              uninstall_cmd="podman rmi localhost/cuprum-tool-devsim:latest",
              entrypoint="python3 -c 'import devsim'", verify_cmd="python3 -c 'import devsim; print(devsim.__file__)'",
              deps=["python", "numpy"], sys_libs=["libopenblas-dev", "libstdc++6", "libgomp1"], min_cpu=2, ram_mb=4096,
              verif_status="verified", latest_stable="2.13.1",
              verif_notes="Live verified in Debian 13 rootless Podman & local D:\\Packages\\venvs\\semiconductor_tcad-devsim via isolated venv /opt/cuprum/venvs/semiconductor_tcad-devsim (devsim==2.13.1 + libopenblas-dev)."),
            t("gmsh", "Gmsh", "Meshing", "3D finite element mesh generator with built-in CAD engine and post-processor.", "cuprum-tcad",
              website="https://gmsh.info", repo="https://gitlab.onelab.info/gmsh/gmsh", docs="https://gmsh.info/doc/texinfo/gmsh.html",
              pkg="apt:gmsh", license_name="GPL-2.0-or-later", install_method="apt",
              install_cmd="apt-get install -y gmsh", update_cmd="apt-get install -y --only-upgrade gmsh", uninstall_cmd="apt-get remove -y gmsh",
              entrypoint="gmsh", verify_cmd="gmsh --version", sys_libs=["libglu1-mesa", "libxrender1"], min_cpu=2, ram_mb=2048,
              verif_status="verified", latest_stable="4.13.1+ds1-6"),
            t("meshio", "meshio", "Mesh I/O", "Input/output conversion across finite element mesh formats.", "cuprum-tcad",
              repo="https://github.com/nschloe/meshio", pkg="apt:python3-meshio", license_name="MIT", install_method="apt",
              install_cmd="apt-get install -y python3-meshio", update_cmd="apt-get install -y --only-upgrade python3-meshio", uninstall_cmd="apt-get remove -y python3-meshio",
              entrypoint="meshio", verify_cmd="meshio --version", deps=["python", "numpy"],
              verif_status="verified", latest_stable="7.0.0-really-5.3.5-6+deb13u1"),
            t("elmer_fem", "Elmer FEM", "Multiphysics FEM", "Open-source multiphysics finite element solver suite.", "cuprum-tcad",
              website="https://www.elmerfem.org", repo="https://github.com/ElmerCSC/elmerfem", pkg="source:ElmerCSC/elmerfem",
              license_name="LGPL-2.1 / GPL-2.0-or-later", install_method="source",
              install_cmd="buildah bud --network=host -f environments/tcad/tools/elmer_fem.Containerfile -t localhost/cuprum-tool-elmer_fem:latest environments/tcad/tools",
              update_cmd="buildah bud --network=host --build-arg TOOL_VERSION=${TOOL_VERSION} -f environments/tcad/tools/elmer_fem.Containerfile -t localhost/cuprum-tool-elmer_fem:latest environments/tcad/tools",
              uninstall_cmd="podman rmi localhost/cuprum-tool-elmer_fem:latest",
              entrypoint="ElmerSolver", verify_cmd="ElmerSolver --version", deps=["cmake", "gcc", "gfortran"], min_cpu=4, ram_mb=4096,
              verif_status="verified", latest_stable="release-26.2.1",
              verif_notes="Live verified in Debian 13 rootless Podman via ElmerCSC/elmerfem release-26.2.1 (ELMER SOLVER v 26.2)."),
            t("moose", "MOOSE", "Multiphysics Framework", "Multiphysics Object-Oriented Simulation Environment built on libMesh and PETSc.", "cuprum-tcad",
              website="https://mooseframework.inl.gov", repo="https://github.com/idaholab/moose", docs="https://mooseframework.inl.gov",
              pkg="conda:conda.software.inl.gov/public (moose)", license_name="LGPL-2.1", install_method="conda",
              install_cmd="micromamba install -y -n moose -c https://conda.software.inl.gov/public -c conda-forge moose=2026.11.27",
              update_cmd="micromamba update -y -n moose -c https://conda.software.inl.gov/public -c conda-forge moose",
              uninstall_cmd="micromamba remove -y -n moose moose",
              entrypoint="moose-opt", verify_cmd="moose-opt --help", deps=["petsc", "gcc", "cmake"], min_cpu=4, ram_mb=8192,
              colab_compat="unsupported", verif_status="verified", latest_stable="2026.11.27",
              verif_notes="Live verified in Debian 13 rootless Podman via official INL channel https://conda.software.inl.gov/public (moose=2026.11.27)."),
            t("petsc", "PETSc", "Numerical Solvers", "Portable, Extensible Toolkit for Scientific Computation for parallel PDEs.", "cuprum-tcad",
              website="https://petsc.org", repo="https://gitlab.com/petsc/petsc", docs="https://petsc.org/release/docs/",
              pkg="apt:petsc-dev", license_name="BSD-2-Clause", install_method="apt",
              install_cmd="apt-get install -y petsc-dev", update_cmd="apt-get install -y --only-upgrade petsc-dev", uninstall_cmd="apt-get remove -y petsc-dev",
              entrypoint=None, verify_cmd="pkg-config --modversion PETSc", deps=["gcc", "gfortran", "make"], min_cpu=2, ram_mb=4096,
              verif_status="verified", latest_stable="3.22.5+dfsg1-2",
              verif_notes="Live verified in Debian 13 rootless Podman via APT petsc-dev=3.22.5+dfsg1-2 (`pkg-config --modversion PETSc` -> 3.22.5)."),
            t("sundials", "SUNDIALS", "ODE/DAE Solvers", "Suite of Nonlinear and Differential/Algebraic Equation Solvers.", "cuprum-tcad",
              website="https://computing.llnl.gov/projects/sundials", repo="https://github.com/llnl/sundials",
              pkg="apt:libsundials-dev", license_name="BSD-3-Clause", install_method="apt",
              install_cmd="apt-get install -y libsundials-dev", update_cmd="apt-get install -y --only-upgrade libsundials-dev", uninstall_cmd="apt-get remove -y libsundials-dev",
              entrypoint=None, verify_cmd="dpkg -s libsundials-dev", deps=["cmake", "gcc"],
              verif_status="verified", latest_stable="7.1.1+dfsg1-10",
              verif_notes="Live verified in Debian 13 rootless Podman via APT libsundials-dev=7.1.1+dfsg1-10."),
            t("lammps", "LAMMPS", "Molecular Dynamics", "Large-scale Atomic/Molecular Massively Parallel Simulator.", "cuprum-tcad",
              website="https://www.lammps.org", repo="https://github.com/lammps/lammps", docs="https://docs.lammps.org",
              pkg="apt:lammps", license_name="GPL-2.0-only", install_method="apt",
              install_cmd="apt-get install -y lammps", update_cmd="apt-get install -y --only-upgrade lammps", uninstall_cmd="apt-get remove -y lammps",
              entrypoint="lmp", verify_cmd="lmp -h", min_cpu=4, ram_mb=4096, supported_modes=["local", "colab_cpu", "colab_gpu"],
              verif_status="verified", latest_stable="20250204+dfsg.1-2",
              verif_notes="Live verified in Debian 13 rootless Podman via APT lammps=20250204+dfsg.1-2 (`lmp -h`)."),
            t("ase", "ASE", "Atomistic Simulation", "Atomic Simulation Environment for setting up, running, and analyzing atomistic simulations.", "cuprum-tcad",
              website="https://wiki.fysik.dtu.dk/ase/", repo="https://github.com/Atomic-Simulation-Environment/ase",
              pkg="apt:python3-ase", license_name="LGPL-2.1-or-later", install_method="apt",
              install_cmd="apt-get install -y python3-ase", update_cmd="apt-get install -y --only-upgrade python3-ase", uninstall_cmd="apt-get remove -y python3-ase",
              entrypoint="ase", verify_cmd="ase info", deps=["python", "numpy", "scipy"], supported_modes=["local", "colab_cpu"],
              verif_status="verified", latest_stable="3.24.0-1"),
            t("ovito", "OVITO", "Atomistic Visualization", "Scientific visualization and analysis for atomistic simulation data.", "cuprum-tcad",
              website="https://www.ovito.org", repo="https://github.com/ovito-org/ovito", docs="https://www.ovito.org/docs/current/",
              pkg="conda:conda.ovito.org (ovito-basic | ovito-pro)", license_name="MIT (OVITO Basic & Python) / Commercial Proprietary (OVITO Pro)",
              proprietary=False, redistribution_allowed=True,
              prop_notes="OVITO Basic (default) and the ovito Python module are MIT-licensed via https://conda.ovito.org (no pip required); OVITO Pro requires an active commercial user license (https://www.ovito.org/sales/).",
              install_method="conda", install_cmd="micromamba install -y -n ovito -c https://conda.ovito.org -c conda-forge ovito-basic",
              update_cmd="micromamba update -y -n ovito -c https://conda.ovito.org -c conda-forge ovito-basic",
              uninstall_cmd="micromamba remove -y -n ovito ovito-basic",
              entrypoint="ovitos", verify_cmd="ovitos --version",
              deps=["python", "numpy"], sys_libs=["libgl1", "libegl1", "libxkbcommon0", "libdbus-1-3"],
              gui=True, colab_compat="requires_validation",
              verif_status="verified", latest_stable="3.18.0",
              verif_notes="Live verified in Debian 13 rootless Podman via official Conda channel https://conda.ovito.org (OVITO Basic 3.18.0 MIT default; OVITO Pro commercial edition gated by user license). Zero pip.",
              editions=[
                  {
                      "id": "basic",
                      "label": "OVITO Basic",
                      "description": "Free open-source (MIT) edition installed from https://conda.ovito.org without pip.",
                      "is_default": True,
                      "requires_license": False,
                      "license": "MIT",
                      "redistribution_allowed": True,
                      "package_name": "ovito-basic",
                      "install_command": "micromamba install -y -n ovito -c https://conda.ovito.org -c conda-forge ovito-basic",
                      "update_command": "micromamba update -y -n ovito -c https://conda.ovito.org -c conda-forge ovito-basic",
                      "uninstall_command": "micromamba remove -y -n ovito ovito-basic",
                      "verification_command": "ovitos --version",
                  },
                  {
                      "id": "pro",
                      "label": "OVITO Pro",
                      "description": "Commercial edition from https://conda.ovito.org; requires an active OVITO Pro user license.",
                      "is_default": False,
                      "requires_license": True,
                      "license": "Proprietary (OVITO Pro Commercial License)",
                      "redistribution_allowed": False,
                      "package_name": "ovito-pro",
                      "install_command": "micromamba install -y -n ovito -c https://conda.ovito.org -c conda-forge ovito-pro",
                      "update_command": "micromamba update -y -n ovito -c https://conda.ovito.org -c conda-forge ovito-pro",
                      "uninstall_command": "micromamba remove -y -n ovito ovito-pro",
                      "verification_command": "ovitos --version",
                      "license_prompt": "Do you own an active OVITO Pro commercial license?",
                      "denied_message": "OVITO Pro requires an active commercial license and cannot be installed without one. Visit OVITO Sales or FAQs to license OVITO Pro, or choose OVITO Basic (MIT, free).",
                      "sales_url": "https://www.ovito.org/sales/",
                      "faq_url": "https://www.ovito.org/faqs/",
                  },
              ]),
            t("quantum_espresso", "Quantum ESPRESSO", "DFT / Ab-Initio", "Integrated suite for electronic-structure calculations and nanoscale materials modeling.", "cuprum-tcad",
              website="https://www.quantum-espresso.org", repo="https://github.com/QEF/q-e", official_upstream=False,
              pkg="apt:quantum-espresso", license_name="GPL-2.0-or-later", install_method="apt",
              install_cmd="apt-get install -y quantum-espresso", update_cmd="apt-get install -y --only-upgrade quantum-espresso", uninstall_cmd="apt-get remove -y quantum-espresso",
              entrypoint="pw.x", verify_cmd="which pw.x", min_cpu=4, ram_mb=8192,
              verif_status="verified", latest_stable="6.7-3+b1",
              verif_notes="Live verified in Debian 13 rootless Podman via APT quantum-espresso=6.7-3+b1 (`which pw.x`); primary upstream on GitLab, GitHub QEF/q-e is an official mirror."),
            t("gpaw", "GPAW", "DFT / Electronic Structure", "Density-functional theory Python code based on projector-augmented wave method.", "cuprum-tcad",
              website="https://gpaw.readthedocs.io", repo="https://gitlab.com/gpaw/gpaw", docs="https://gpaw.readthedocs.io",
              pkg="apt:gpaw", license_name="GPL-3.0-or-later", install_method="apt",
              install_cmd="apt-get install -y gpaw", update_cmd="apt-get install -y --only-upgrade gpaw", uninstall_cmd="apt-get remove -y gpaw",
              entrypoint="gpaw", verify_cmd="gpaw info", deps=["python", "ase", "numpy", "scipy"], sys_libs=["libxc-dev"], min_cpu=4, ram_mb=4096,
              verif_status="verified", latest_stable="25.1.0-1+b1"),
            t("openmm", "OpenMM", "Molecular Simulation", "High-performance toolkit for molecular simulation with CPU and GPU acceleration.", "cuprum-tcad",
              website="https://openmm.org", repo="https://github.com/openmm/openmm", docs="https://docs.openmm.org",
              pkg="apt:python3-openmm", license_name="MIT / LGPL", install_method="apt",
              install_cmd="apt-get install -y python3-openmm", update_cmd="apt-get install -y --only-upgrade python3-openmm", uninstall_cmd="apt-get remove -y python3-openmm",
              entrypoint="python3 -c 'import openmm'", verify_cmd="python3 -c 'import openmm; print(openmm.__version__)'",
              deps=["python", "numpy"], gpu_backend="CUDA/OpenCL", supported_modes=["local", "colab_cpu", "colab_gpu"],
              verif_status="verified", latest_stable="8.1.2+dfsg-11"),
            t("numpy", "NumPy", "Scientific Array Core", "Fundamental package for N-dimensional array computing in Python.", "cuprum-tcad",
              website="https://numpy.org", repo="https://github.com/numpy/numpy", docs="https://numpy.org/doc/",
              pkg="apt:python3-numpy", license_name="BSD-3-Clause", install_method="apt",
              install_cmd="apt-get install -y python3-numpy", update_cmd="apt-get install -y --only-upgrade python3-numpy", uninstall_cmd="apt-get remove -y python3-numpy",
              entrypoint="python3 -c 'import numpy'", verify_cmd="python3 -c 'import numpy; print(numpy.__version__)'",
              deps=["python"], supported_modes=["local", "colab_cpu", "colab_gpu"],
              verif_status="verified", latest_stable="1:2.2.4+ds-1"),
            t("scipy", "SciPy", "Scientific Algorithms", "Algorithms for optimization, integration, interpolation, linear algebra, and signal processing.", "cuprum-tcad",
              website="https://scipy.org", repo="https://github.com/scipy/scipy", docs="https://docs.scipy.org",
              pkg="apt:python3-scipy", license_name="BSD-3-Clause", install_method="apt",
              install_cmd="apt-get install -y python3-scipy", update_cmd="apt-get install -y --only-upgrade python3-scipy", uninstall_cmd="apt-get remove -y python3-scipy",
              entrypoint="python3 -c 'import scipy'", verify_cmd="python3 -c 'import scipy; print(scipy.__version__)'",
              deps=["python", "numpy"], supported_modes=["local", "colab_cpu", "colab_gpu"],
              verif_status="verified", latest_stable="1.15.3-1"),
            t("sympy", "SymPy", "Symbolic Mathematics", "Python library for symbolic mathematics and analytical derivation.", "cuprum-tcad",
              website="https://www.sympy.org", repo="https://github.com/sympy/sympy", docs="https://docs.sympy.org",
              pkg="apt:python3-sympy", license_name="BSD-3-Clause", install_method="apt",
              install_cmd="apt-get install -y python3-sympy", update_cmd="apt-get install -y --only-upgrade python3-sympy", uninstall_cmd="apt-get remove -y python3-sympy",
              entrypoint="python3 -c 'import sympy'", verify_cmd="python3 -c 'import sympy; print(sympy.__version__)'",
              deps=["python"], supported_modes=["local", "colab_cpu"],
              verif_status="verified", latest_stable="1.13.3-5"),
            t("jupyterlab", "JupyterLab", "Interactive Computing", "Web-based interactive development environment for notebooks, code, and scientific data.", "cuprum-tcad",
              website="https://jupyter.org", repo="https://github.com/jupyterlab/jupyterlab", docs="https://jupyterlab.readthedocs.io",
              pkg="apt:jupyterlab", license_name="BSD-3-Clause", install_method="apt",
              install_cmd="apt-get install -y jupyterlab", update_cmd="apt-get install -y --only-upgrade jupyterlab", uninstall_cmd="apt-get remove -y jupyterlab",
              entrypoint="jupyter lab --no-browser", verify_cmd="jupyter lab --version",
              deps=["python"], supported_modes=["local"],
              verif_status="verified", latest_stable="4.0.11+ds1+~cs11.25.27-7"),
        ],
    }

    cat_b = {
        "category_id": "ic_design",
        "category_name": "Analog, Digital and Mixed-Signal IC Design",
        "description": "Schematic capture, SPICE simulation, VLSI layout, LVS/DRC, PDKs, and RTL-to-GDSII physical design.",
        "tools": [
            t("xschem", "Xschem", "Schematic Capture", "Hierarchical schematic capture and SPICE/Verilog/VHDL netlisting tool.", "cuprum-icdesign",
              repo="https://github.com/StefanSchippers/xschem", pkg="apt:xschem / source",
              license_name="GPL-3.0", install_method="apt",
              install_cmd="apt-get install -y xschem", update_cmd="apt-get install -y --only-upgrade xschem", uninstall_cmd="apt-get remove -y xschem",
              entrypoint="xschem", verify_cmd="xschem --version", gui=True, sys_libs=["tcl", "tk", "libcairo2"], colab_compat="unsupported",
              verif_status="verified", latest_stable="3.4.4-1",
              verif_notes="Live verified in Debian 13 rootless Podman via APT xschem=3.4.4-1 (`xschem --version` -> XSCHEM V3.4.4)."),
            t("ngspice", "ngspice", "SPICE Simulator", "Mixed-level and mixed-signal circuit simulator based on Spice3f5, Cider1b1, and Xspice.", "cuprum-icdesign",
              website="https://ngspice.sourceforge.io", repo="https://github.com/ngspice/ngspice", official_upstream=False,
              pkg="apt:ngspice", license_name="BSD-3-Clause", install_method="apt",
              install_cmd="apt-get install -y ngspice", update_cmd="apt-get install -y --only-upgrade ngspice", uninstall_cmd="apt-get remove -y ngspice",
              entrypoint="ngspice", verify_cmd="ngspice --version", supported_modes=["local", "colab_cpu"],
              verif_status="verified", latest_stable="44.2+ds-1",
              verif_notes="Live verified in Debian 13 rootless Podman via APT ngspice=44.2+ds-1 (`ngspice --version` -> ngspice-44.2); primary repo hosted on SourceForge."),
            t("magic_vlsi", "Magic VLSI", "VLSI Layout & DRC", "Interactive VLSI layout editor, circuit extractor, and DRC tool.", "cuprum-icdesign",
              website="http://opencircuitdesign.com/magic/", repo="https://github.com/RTimothyEdwards/magic",
              pkg="source:RTimothyEdwards/magic", license_name="BSD-3-Clause / Berkeley", install_method="source",
              install_cmd="buildah bud --network=host -f environments/icdesign/tools/magic_vlsi.Containerfile -t localhost/cuprum-tool-magic_vlsi:latest environments/icdesign/tools",
              update_cmd="buildah bud --network=host --build-arg TOOL_VERSION=${TOOL_VERSION} -f environments/icdesign/tools/magic_vlsi.Containerfile -t localhost/cuprum-tool-magic_vlsi:latest environments/icdesign/tools",
              uninstall_cmd="podman rmi localhost/cuprum-tool-magic_vlsi:latest",
              entrypoint="magic", verify_cmd="magic --version -noconsole", gui=True, sys_libs=["tcl", "tk", "libglu1-mesa"], colab_compat="partial",
              verif_status="verified", latest_stable="8.3.715",
              verif_notes="Live verified in Debian 13 rootless Podman via autotools C build of RTimothyEdwards/magic 8.3.715."),
            t("klayout", "KLayout", "Layout Viewer/Editor", "High-performance GDSII/OASIS layout viewer, editor, DRC, and LVS engine.", "cuprum-icdesign",
              website="https://www.klayout.de", repo="https://github.com/KLayout/klayout",
              pkg="apt:klayout / upstream deb", license_name="GPL-3.0-or-later", install_method="apt",
              install_cmd="apt-get install -y klayout", update_cmd="apt-get install -y --only-upgrade klayout", uninstall_cmd="apt-get remove -y klayout",
              entrypoint="klayout", verify_cmd="klayout -v", gui=True, colab_compat="partial",
              verif_status="verified", latest_stable="0.30.0-1+b1",
              verif_notes="Live verified in Debian 13 rootless Podman via APT klayout=0.30.0-1+b1 (`klayout -v` -> KLayout 0.30.0)."),
            t("netgen", "Netgen", "LVS Verification", "Layout-versus-schematic (LVS) netlist comparison tool.", "cuprum-icdesign",
              website="http://opencircuitdesign.com/netgen/", repo="https://github.com/RTimothyEdwards/netgen",
              pkg="source:RTimothyEdwards/netgen", license_name="GPL-1.0-or-later", install_method="source",
              install_cmd="buildah bud --network=host -f environments/icdesign/tools/netgen.Containerfile -t localhost/cuprum-tool-netgen:latest environments/icdesign/tools",
              update_cmd="buildah bud --network=host --build-arg TOOL_VERSION=${TOOL_VERSION} -f environments/icdesign/tools/netgen.Containerfile -t localhost/cuprum-tool-netgen:latest environments/icdesign/tools",
              uninstall_cmd="podman rmi localhost/cuprum-tool-netgen:latest",
              entrypoint="netgen", verify_cmd="netgen -batch -c quit", sys_libs=["tcl", "tk"],
              verif_status="verified", latest_stable="1.5.336",
              verif_notes="Live verified in Debian 13 rootless Podman via autotools C build of RTimothyEdwards/netgen 1.5.336 (Debian 13 APT also ships netgen-lvs=1.5.133-1.2)."),
            t("openvaf", "OpenVAF", "Verilog-A Compiler", "Next-generation Verilog-A compiler producing OSDI compact device models.", "cuprum-icdesign",
              repo="https://github.com/pascalkuthe/OpenVAF", pkg="source:pascalkuthe/OpenVAF",
              license_name="GPL-3.0-or-later", install_method="source",
              install_cmd="Build OpenVAF from https://github.com/pascalkuthe/OpenVAF with LLVM <= 16 toolchain",
              update_cmd="Rebuild OpenVAF from upstream release tag",
              uninstall_cmd="podman rmi localhost/cuprum-tool-openvaf:latest",
              entrypoint="openvaf", verify_cmd="openvaf --version", deps=["rust_cargo", "clang_llvm"],
              verif_status="partially_verified",
              verif_notes="Blocked on Debian 13 Trixie: pascalkuthe/OpenVAF OpenVAF-v23.5.0 publishes source-only tags requiring llvm/Transforms/IPO/PassManagerBuilder.h removed in Debian 13 LLVM 19.1.7; official Linux binary asset absent in OpenVAF-v23.5.0."),
            t("cace", "CACE", "Analog Characterization", "Circuit Automatic Characterization Engine for open-source analog IC workflows.", "cuprum-icdesign",
              repo="https://github.com/efabless/cace", pkg="venv:ic_design-cace (cace==2.13.0)",
              license_name="Apache-2.0", install_method="venv",
              install_cmd="buildah bud --network=host -f environments/icdesign/tools/cace.Containerfile -t localhost/cuprum-tool-cace:latest environments/icdesign/tools",
              update_cmd="buildah bud --network=host --build-arg TOOL_VERSION=${TOOL_VERSION} -f environments/icdesign/tools/cace.Containerfile -t localhost/cuprum-tool-cace:latest environments/icdesign/tools",
              uninstall_cmd="podman rmi localhost/cuprum-tool-cace:latest",
              entrypoint="cace", verify_cmd="cace --version", deps=["python", "ngspice", "xschem", "magic_vlsi", "netgen"],
              sys_libs=["python3-tk", "libgl1"],
              verif_status="verified", latest_stable="2.13.0",
              verif_notes="Live verified in Debian 13 rootless Podman & local D:\\Packages\\venvs\\ic_design-cace via isolated venv /opt/cuprum/venvs/ic_design-cace (cace==2.13.0 + python3-tk)."),
            t("iverilog", "Icarus Verilog", "Verilog Simulation", "Verilog simulation and synthesis compiler.", "cuprum-icdesign",
              repo="https://github.com/steveicarus/iverilog", pkg="apt:iverilog",
              license_name="GPL-2.0-or-later", install_method="apt",
              install_cmd="apt-get install -y iverilog", update_cmd="apt-get install -y --only-upgrade iverilog", uninstall_cmd="apt-get remove -y iverilog",
              entrypoint="iverilog", verify_cmd="iverilog -V", supported_modes=["local", "colab_cpu"],
              verif_status="verified", latest_stable="12.0-2+b1",
              verif_notes="Live verified in Debian 13 rootless Podman via APT iverilog=12.0-2+b1 (`iverilog -V` -> Icarus Verilog version 12.0)."),
            t("verilator", "Verilator", "RTL Simulator/Linter", "Fast cycle-accurate SystemVerilog simulator and lint tool compiling RTL to C++/SystemC.", "cuprum-icdesign",
              website="https://www.veripool.org/verilator/", repo="https://github.com/verilator/verilator",
              pkg="apt:verilator", license_name="LGPL-3.0-only OR Artistic-2.0", install_method="apt",
              install_cmd="apt-get install -y verilator", update_cmd="apt-get install -y --only-upgrade verilator", uninstall_cmd="apt-get remove -y verilator",
              entrypoint="verilator", verify_cmd="verilator --version", deps=["gcc", "make"], supported_modes=["local", "colab_cpu"],
              verif_status="verified", latest_stable="5.032-1+b2",
              verif_notes="Live verified in Debian 13 rootless Podman via APT verilator=5.032-1+b2 (`verilator --version` -> Verilator 5.032)."),
            t("gtkwave", "GTKWave", "Waveform Viewer", "Electronic waveform viewer supporting VCD, FST, LXT, and GHW dumps.", "cuprum-icdesign",
              repo="https://github.com/gtkwave/gtkwave", pkg="apt:gtkwave",
              license_name="GPL-2.0-or-later", install_method="apt",
              install_cmd="apt-get install -y gtkwave", update_cmd="apt-get install -y --only-upgrade gtkwave", uninstall_cmd="apt-get remove -y gtkwave",
              entrypoint="gtkwave", verify_cmd="gtkwave --version", gui=True, colab_compat="unsupported",
              verif_status="verified", latest_stable="3.3.121-1",
              verif_notes="Live verified in Debian 13 rootless Podman via APT gtkwave=3.3.121-1 (`gtkwave --version`)."),
            t("sky130_pdk", "SkyWater SKY130 PDK", "Open Process Design Kit", "Open-source 130nm CMOS Process Design Kit from SkyWater and Google.", "cuprum-icdesign",
              repo="https://github.com/google/skywater-pdk", pkg="git:chipfoundry/volare-prebuilt",
              license_name="Apache-2.0", install_method="binary",
              install_cmd="buildah bud --network=host -f environments/icdesign/tools/sky130_pdk.Containerfile -t localhost/cuprum-tool-sky130_pdk:latest environments/icdesign/tools",
              update_cmd="buildah bud --network=host --build-arg TOOL_VERSION=${TOOL_VERSION} -f environments/icdesign/tools/sky130_pdk.Containerfile -t localhost/cuprum-tool-sky130_pdk:latest environments/icdesign/tools",
              uninstall_cmd="podman rmi localhost/cuprum-tool-sky130_pdk:latest",
              entrypoint=None, verify_cmd="ls -la /opt/pdk/sky130A/libs.tech/ngspice", deps=["git", "python"], ram_mb=4096,
              verif_status="verified", latest_stable="fa87f8f4bbcc7255b6f0c0fb506960f531ae2392",
              verif_notes="Live verified in Debian 13 rootless Podman via chipfoundry/volare prebuilt sky130A .tar.zst archive."),
            t("gf180mcu_pdk", "GF180MCU PDK", "Open Process Design Kit", "Open-source 180nm GlobalFoundries MCU Process Design Kit.", "cuprum-icdesign",
              repo="https://github.com/google/gf180mcu-pdk", pkg="git:chipfoundry/volare-prebuilt",
              license_name="Apache-2.0", install_method="binary",
              install_cmd="buildah bud --network=host -f environments/icdesign/tools/gf180mcu_pdk.Containerfile -t localhost/cuprum-tool-gf180mcu_pdk:latest environments/icdesign/tools",
              update_cmd="buildah bud --network=host --build-arg TOOL_VERSION=${TOOL_VERSION} -f environments/icdesign/tools/gf180mcu_pdk.Containerfile -t localhost/cuprum-tool-gf180mcu_pdk:latest environments/icdesign/tools",
              uninstall_cmd="podman rmi localhost/cuprum-tool-gf180mcu_pdk:latest",
              entrypoint=None, verify_cmd="ls -la /opt/pdk/gf180mcuD/libs.tech/ngspice", deps=["git", "python"],
              verif_status="verified", latest_stable="f2e289da6753f26157a308c492cf990fdcd4932d",
              verif_notes="Live verified in Debian 13 rootless Podman via chipfoundry/volare prebuilt gf180mcuD .tar.zst archive."),
            t("asap7_pdk", "ASAP7 PDK", "Predictive 7nm PDK", "Arizona State Predictive 7nm FinFET PDK for physical design research.", "cuprum-icdesign",
              repo="https://github.com/The-OpenROAD-Project/asap7", pkg="git:The-OpenROAD-Project/asap7",
              license_name="BSD-3-Clause", install_method="git",
              install_cmd="buildah bud --network=host -f environments/icdesign/tools/asap7_pdk.Containerfile -t localhost/cuprum-tool-asap7_pdk:latest environments/icdesign/tools",
              update_cmd="buildah bud --network=host --build-arg TOOL_VERSION=${TOOL_VERSION} -f environments/icdesign/tools/asap7_pdk.Containerfile -t localhost/cuprum-tool-asap7_pdk:latest environments/icdesign/tools",
              uninstall_cmd="podman rmi localhost/cuprum-tool-asap7_pdk:latest",
              entrypoint=None, verify_cmd="test -d /opt/pdk/asap7sc7p5t_28", deps=["git"],
              verif_status="verified", latest_stable="asap7_pdk_r1p7",
              verif_notes="Live verified in Debian 13 rootless Podman via The-OpenROAD-Project/asap7 archive (asap7sc7p5t_28 Liberty/PDK verified)."),
            t("openroad_flow_scripts", "OpenROAD Flow Scripts", "RTL-to-GDSII Flow", "End-to-end automated RTL-to-GDSII reference flow built around OpenROAD.", "cuprum-icdesign",
              repo="https://github.com/The-OpenROAD-Project/OpenROAD-flow-scripts", pkg="oci:docker.io/openroad/orfs",
              license_name="BSD-3-Clause", install_method="oci",
              install_cmd="buildah bud --network=host -f environments/icdesign/tools/openroad_flow_scripts.Containerfile -t localhost/cuprum-tool-openroad_flow_scripts:latest environments/icdesign/tools",
              update_cmd="buildah bud --network=host -f environments/icdesign/tools/openroad_flow_scripts.Containerfile -t localhost/cuprum-tool-openroad_flow_scripts:latest environments/icdesign/tools",
              uninstall_cmd="podman rmi localhost/cuprum-tool-openroad_flow_scripts:latest",
              entrypoint="make", verify_cmd="openroad -version && test -f /OpenROAD-flow-scripts/flow/Makefile", deps=["openroad", "yosys", "opensta", "klayout", "make"], min_cpu=4, ram_mb=8192,
              verif_status="verified", latest_stable="26Q4-3723-ge545fa7c8a",
              verif_notes="Live verified in Debian 13 rootless Podman via digest-pinned docker.io/openroad/orfs."),
        ],
    }

    cat_c = {
        "category_id": "fpga_rtl",
        "category_name": "FPGA, RTL and Hardware Verification",
        "description": "RTL synthesis, static timing, formal verification, place-and-route, and open FPGA bitstreams.",
        "tools": [
            t("yosys", "Yosys", "RTL Synthesis", "Open-source framework for Verilog RTL synthesis and formal frontends.", "cuprum-fpga",
              website="https://yosyshq.net/yosys/", repo="https://github.com/YosysHQ/yosys",
              pkg="apt:yosys", license_name="ISC", install_method="apt",
              install_cmd="apt-get install -y yosys", update_cmd="apt-get install -y --only-upgrade yosys", uninstall_cmd="apt-get remove -y yosys",
              entrypoint="yosys", verify_cmd="yosys -V", supported_modes=["local", "colab_cpu"],
              verif_status="verified", latest_stable="0.52-2",
              verif_notes="Live verified in Debian 13 rootless Podman via APT yosys=0.52-2 (`yosys -V` -> Yosys 0.52)."),
            t("abc", "ABC", "Logic Synthesis", "Berkeley sequential logic synthesis and formal verification system.", "cuprum-fpga",
              repo="https://github.com/berkeley-abc/abc", pkg="apt:yosys-abc",
              license_name="BSD-style / MIT-compatible", install_method="apt",
              install_cmd="apt-get install -y yosys-abc", update_cmd="apt-get install -y --only-upgrade yosys-abc", uninstall_cmd="apt-get remove -y yosys-abc",
              entrypoint="yosys-abc", verify_cmd="yosys-abc -c version",
              verif_status="verified", latest_stable="0.52-2",
              verif_notes="Live verified in Debian 13 rootless Podman via APT yosys-abc=0.52-2 (`yosys-abc -c version`)."),
            t("ghdl", "GHDL", "VHDL Simulator", "Open-source analyzer, compiler, and simulator for VHDL.", "cuprum-fpga",
              website="https://ghdl.github.io/ghdl/", repo="https://github.com/ghdl/ghdl",
              pkg="apt:ghdl", license_name="GPL-2.0-or-later", install_method="apt",
              install_cmd="apt-get install -y ghdl", update_cmd="apt-get install -y --only-upgrade ghdl", uninstall_cmd="apt-get remove -y ghdl",
              entrypoint="ghdl", verify_cmd="ghdl --version", supported_modes=["local", "colab_cpu"],
              verif_status="verified", latest_stable="5.0.1+dfsg-1+b1",
              verif_notes="Live verified in Debian 13 rootless Podman via APT ghdl=5.0.1+dfsg-1+b1 (`ghdl --version`)."),
            t("surelog", "Surelog", "SystemVerilog Parser", "SystemVerilog 2017 pre-processor, parser, elaborator, and UHDM modeler.", "cuprum-fpga",
              repo="https://github.com/chipsalliance/Surelog", pkg="conda-forge:surelog",
              license_name="Apache-2.0", install_method="conda",
              install_cmd="micromamba install -y -n surelog -c conda-forge surelog=2.0",
              update_cmd="micromamba update -y -n surelog -c conda-forge surelog",
              uninstall_cmd="micromamba remove -y -n surelog surelog",
              entrypoint="surelog", verify_cmd="surelog --version", deps=["cmake", "gcc"],
              verif_status="verified", latest_stable="2.0",
              verif_notes="Live verified in Debian 13 rootless Podman via conda-forge::surelog=2.0."),
            t("verible", "Verible", "SystemVerilog Tooling", "SystemVerilog parser, style linter, and formatter.", "cuprum-fpga",
              website="https://chipsalliance.github.io/verible/", repo="https://github.com/chipsalliance/verible",
              pkg="binary:chipsalliance/verible", license_name="Apache-2.0", install_method="binary",
              install_cmd="buildah bud --network=host -f environments/fpga/tools/verible.Containerfile -t localhost/cuprum-tool-verible:latest environments/fpga/tools",
              update_cmd="buildah bud --network=host --build-arg TOOL_VERSION=${TOOL_VERSION} -f environments/fpga/tools/verible.Containerfile -t localhost/cuprum-tool-verible:latest environments/fpga/tools",
              uninstall_cmd="podman rmi localhost/cuprum-tool-verible:latest",
              entrypoint="verible-verilog-lint", verify_cmd="verible-verilog-lint --version",
              verif_status="verified", latest_stable="v0.0-4318-g18044dc8",
              verif_notes="Live verified in Debian 13 rootless Podman via official GitHub release v0.0-4318-g18044dc8."),
            t("symbiyosys", "SymbiYosys", "Formal Verification", "Front-end driver for Yosys-based formal hardware verification flows.", "cuprum-fpga",
              repo="https://github.com/YosysHQ/sby", pkg="source:YosysHQ/sby",
              license_name="ISC", install_method="source",
              install_cmd="buildah bud --network=host -f environments/fpga/tools/symbiyosys.Containerfile -t localhost/cuprum-tool-symbiyosys:latest environments/fpga/tools",
              update_cmd="buildah bud --network=host --build-arg TOOL_VERSION=${TOOL_VERSION} -f environments/fpga/tools/symbiyosys.Containerfile -t localhost/cuprum-tool-symbiyosys:latest environments/fpga/tools",
              uninstall_cmd="podman rmi localhost/cuprum-tool-symbiyosys:latest",
              entrypoint="sby", verify_cmd="sby --version", deps=["yosys", "z3", "python"],
              verif_status="verified", latest_stable="v0.71",
              verif_notes="Live verified in Debian 13 rootless Podman via YosysHQ/sby v0.71 make install with Debian APT yosys+z3 (SBY v0.71 Yosys 0.52 Z3 4.13.3)."),
            t("z3", "Z3", "SMT Solver", "High-performance theorem prover and SMT solver from Microsoft Research.", "cuprum-fpga",
              repo="https://github.com/Z3Prover/z3", pkg="apt:z3",
              license_name="MIT", install_method="apt",
              install_cmd="apt-get install -y z3", update_cmd="apt-get install -y --only-upgrade z3", uninstall_cmd="apt-get remove -y z3",
              entrypoint="z3", verify_cmd="z3 --version", supported_modes=["local", "colab_cpu"],
              verif_status="verified", latest_stable="4.13.3-1",
              verif_notes="Live verified in Debian 13 rootless Podman via APT z3=4.13.3-1 (`z3 --version` -> Z3 version 4.13.3)."),
            t("opensta", "OpenSTA", "Static Timing Analysis", "Gate-level static timing analyzer for digital ASIC designs.", "cuprum-fpga",
              repo="https://github.com/The-OpenROAD-Project/OpenSTA", pkg="source:The-OpenROAD-Project/OpenSTA",
              license_name="GPL-3.0-only (dual commercial option)", proprietary=False, redistribution_allowed=True,
              prop_notes="Dual-licensed under GPL-3.0 open-source or commercial Parallax license.",
              install_method="source",
              install_cmd="buildah bud --network=host -f environments/fpga/tools/opensta.Containerfile -t localhost/cuprum-tool-opensta:latest environments/fpga/tools",
              update_cmd="buildah bud --network=host --build-arg TOOL_VERSION=${TOOL_VERSION} -f environments/fpga/tools/opensta.Containerfile -t localhost/cuprum-tool-opensta:latest environments/fpga/tools",
              uninstall_cmd="podman rmi localhost/cuprum-tool-opensta:latest",
              entrypoint="sta", verify_cmd="sta -version", deps=["cmake", "gcc"],
              verif_status="verified", latest_stable="3.2.0",
              verif_notes="Live verified in Debian 13 rootless Podman via CMake/Ninja build of The-OpenROAD-Project/OpenSTA with CUDD (sta 3.2.0)."),
            t("openroad", "OpenROAD", "Physical Design", "Automated RTL-to-GDSII digital physical design engine.", "cuprum-fpga",
              website="https://theopenroadproject.org", repo="https://github.com/The-OpenROAD-Project/OpenROAD",
              pkg="oci:docker.io/openroad/orfs", license_name="BSD-3-Clause", install_method="oci",
              install_cmd="buildah bud --network=host -f environments/fpga/tools/openroad.Containerfile -t localhost/cuprum-tool-openroad:latest environments/fpga/tools",
              update_cmd="buildah bud --network=host -f environments/fpga/tools/openroad.Containerfile -t localhost/cuprum-tool-openroad:latest environments/fpga/tools",
              uninstall_cmd="podman rmi localhost/cuprum-tool-openroad:latest",
              entrypoint="openroad", verify_cmd="openroad -version", deps=["opensta", "cmake", "gcc"], min_cpu=4, ram_mb=8192,
              verif_status="verified", latest_stable="26Q4-3723-ge545fa7c8a",
              verif_notes="Live verified in Debian 13 rootless Podman via digest-pinned docker.io/openroad/orfs."),
            t("cocotb", "cocotb", "HDL Verification", "Coroutine-based cosimulation testbench environment for verifying VHDL/SystemVerilog in Python.", "cuprum-fpga",
              website="https://www.cocotb.org", repo="https://github.com/cocotb/cocotb",
              pkg="conda-forge:cocotb", license_name="BSD-3-Clause", install_method="conda",
              install_cmd="micromamba install -y -c conda-forge cocotb=2.1.0", update_cmd="micromamba update -y -c conda-forge cocotb", uninstall_cmd="micromamba remove -y cocotb",
              entrypoint="cocotb-config", verify_cmd="cocotb-config --version", deps=["python", "make", "iverilog"], supported_modes=["local", "colab_cpu"],
              verif_status="verified", latest_stable="2.1.0"),
            t("nextpnr", "nextpnr", "FPGA Place & Route", "Portable FPGA place-and-route tool for Lattice iCE40, ECP5, and other architectures.", "cuprum-fpga",
              repo="https://github.com/YosysHQ/nextpnr", pkg="apt:nextpnr-ice40 / source",
              license_name="ISC", install_method="apt",
              install_cmd="apt-get install -y nextpnr-ice40 nextpnr-ecp5", update_cmd="apt-get install -y --only-upgrade nextpnr-ice40 nextpnr-ecp5", uninstall_cmd="apt-get remove -y nextpnr-ice40 nextpnr-ecp5",
              entrypoint="nextpnr-ice40", verify_cmd="nextpnr-ice40 --version", deps=["yosys", "icestorm", "prjtrellis"],
              verif_status="verified", latest_stable="0.7-1+b2",
              verif_notes="Live verified in Debian 13 rootless Podman via APT nextpnr-ice40=0.7-1+b2 (`nextpnr-ice40 --version`)."),
            t("icestorm", "Project IceStorm", "iCE40 Bitstream Tools", "Reverse-engineered Lattice iCE40 FPGA bitstream documentation and packing tools.", "cuprum-fpga",
              repo="https://github.com/YosysHQ/icestorm", pkg="apt:fpga-icestorm",
              license_name="ISC", install_method="apt",
              install_cmd="apt-get install -y fpga-icestorm", update_cmd="apt-get install -y --only-upgrade fpga-icestorm", uninstall_cmd="apt-get remove -y fpga-icestorm",
              entrypoint="icepack", verify_cmd="icebox_vlog -h",
              verif_status="verified", latest_stable="0~20250207git7fbf8c0+dfsg1-1",
              verif_notes="Live verified in Debian 13 rootless Podman via APT fpga-icestorm=0~20250207git7fbf8c0+dfsg1-1 (`icebox_vlog -h`)."),
            t("prjtrellis", "Project Trellis", "ECP5 Bitstream Tools", "Lattice ECP5 FPGA bitstream documentation and packing tools.", "cuprum-fpga",
              repo="https://github.com/YosysHQ/prjtrellis", pkg="apt:fpga-trellis",
              license_name="ISC (Database CC0-1.0)", install_method="apt",
              install_cmd="apt-get install -y fpga-trellis", update_cmd="apt-get install -y --only-upgrade fpga-trellis", uninstall_cmd="apt-get remove -y fpga-trellis",
              entrypoint="ecppack", verify_cmd="ecppack --version",
              verif_status="verified", latest_stable="1.4-2+b4",
              verif_notes="Live verified in Debian 13 rootless Podman via APT fpga-trellis=1.4-2+b4 (`ecppack --version`)."),
            t("prjxray", "Project X-Ray", "Xilinx 7-Series Bitstream", "Documenting Xilinx 7-Series FPGA bitstream format for open-source flows.", "cuprum-fpga",
              repo="https://github.com/f4pga/prjxray", pkg="conda-forge:prjxray-tools + f4pga/prjxray-db",
              license_name="ISC (Database CC0-1.0)", install_method="conda",
              install_cmd="buildah bud --network=host -f environments/fpga/tools/prjxray.Containerfile -t localhost/cuprum-tool-prjxray:latest environments/fpga/tools",
              update_cmd="buildah bud --network=host -f environments/fpga/tools/prjxray.Containerfile -t localhost/cuprum-tool-prjxray:latest environments/fpga/tools",
              uninstall_cmd="podman rmi localhost/cuprum-tool-prjxray:latest",
              entrypoint="xc7frames2bit", verify_cmd="xc7frames2bit --help", deps=["cmake", "python"],
              verif_status="verified", latest_stable="0.1_3252_gc6f57643",
              verif_notes="Live verified in Debian 13 rootless Podman via litex-hub::prjxray-tools + f4pga/prjxray-db."),
        ],
    }

    cat_d = {
        "category_id": "pcb_cad",
        "category_name": "PCB Design and Electronic CAD",
        "description": "Schematic entry, PCB layout, panelization, Gerber processing, 3D MCAD, and EM simulation.",
        "tools": [
            t("kicad", "KiCad", "PCB EDA Suite", "Cross-platform open-source electronics design automation suite for schematics and PCB layout.", "cuprum-pcb",
              website="https://www.kicad.org", repo="https://gitlab.com/kicad/code/kicad", docs="https://docs.kicad.org",
              pkg="apt:kicad", license_name="GPL-3.0-or-later", install_method="apt",
              install_cmd="apt-get install -y kicad", update_cmd="apt-get install -y --only-upgrade kicad", uninstall_cmd="apt-get remove -y kicad",
              entrypoint="kicad-cli", verify_cmd="kicad-cli --version", gui=True, colab_compat="unsupported", ram_mb=4096,
              verif_status="verified", latest_stable="9.0.2+dfsg-1",
              verif_notes="Live verified in Debian 13 rootless Podman via APT kicad=9.0.2+dfsg-1 (`kicad-cli --version` -> 9.0.2)."),
            t("kikit", "KiKit", "KiCad Panelization", "Automation CLI and Python library for panelizing and exporting KiCad PCBs.", "cuprum-pcb",
              repo="https://github.com/yaqwsx/KiKit", pkg="venv:pcb_cad-kikit (kikit==1.8.1)",
              license_name="MIT", install_method="venv",
              install_cmd="buildah bud --network=host -f environments/pcb/tools/kikit.Containerfile -t localhost/cuprum-tool-kikit:latest environments/pcb/tools",
              update_cmd="buildah bud --network=host --build-arg TOOL_VERSION=${TOOL_VERSION} -f environments/pcb/tools/kikit.Containerfile -t localhost/cuprum-tool-kikit:latest environments/pcb/tools",
              uninstall_cmd="podman rmi localhost/cuprum-tool-kikit:latest",
              entrypoint="kikit", verify_cmd="kikit --version", deps=["python", "kicad"],
              verif_status="verified", latest_stable="1.8.1",
              verif_notes="Live verified in Debian 13 rootless Podman & local D:\\Packages\\venvs\\pcb_cad-kikit via isolated venv /opt/cuprum/venvs/pcb_cad-kikit (--system-site-packages for KiCad pcbnew bindings, kikit==1.8.1)."),
            t("skidl", "SKiDL", "Programmatic Schematics", "Python module for programmatically designing electronic circuit schematics.", "cuprum-pcb",
              website="https://devbisme.github.io/skidl/", repo="https://github.com/devbisme/skidl",
              pkg="conda-forge:skidl", license_name="MIT", install_method="conda",
              install_cmd="micromamba install -y -c conda-forge skidl=3.0.0", update_cmd="micromamba update -y -c conda-forge skidl", uninstall_cmd="micromamba remove -y skidl",
              entrypoint="python3 -c 'import skidl'", verify_cmd="python3 -c 'import skidl; print(skidl.__version__)'",
              deps=["python"], supported_modes=["local", "colab_cpu"],
              verif_status="verified", latest_stable="3.0.0"),
            t("gerbonara", "Gerbonara", "Gerber/Excellon Parser", "Pure-Python library for reading, modifying, and writing Gerber and Excellon CNC files.", "cuprum-pcb",
              repo="https://github.com/jaseg/gerbonara", pkg="venv:pcb_cad-gerbonara (gerbonara==1.6.3)",
              license_name="Apache-2.0", install_method="venv",
              install_cmd="buildah bud --network=host -f environments/pcb/tools/gerbonara.Containerfile -t localhost/cuprum-tool-gerbonara:latest environments/pcb/tools",
              update_cmd="buildah bud --network=host --build-arg TOOL_VERSION=${TOOL_VERSION} -f environments/pcb/tools/gerbonara.Containerfile -t localhost/cuprum-tool-gerbonara:latest environments/pcb/tools",
              uninstall_cmd="podman rmi localhost/cuprum-tool-gerbonara:latest",
              entrypoint="python3 -c 'import gerbonara'", verify_cmd="python3 -c 'import gerbonara'", deps=["python"], supported_modes=["local", "colab_cpu"],
              verif_status="verified", latest_stable="1.6.3",
              verif_notes="Live verified in Debian 13 rootless Podman & local D:\\Packages\\venvs\\pcb_cad-gerbonara via isolated venv /opt/cuprum/venvs/pcb_cad-gerbonara (gerbonara==1.6.3)."),
            t("flatcam", "FlatCAM", "PCB CNC CAM", "2D computer-aided manufacturing tool converting Gerber/Excellon into CNC G-code.", "cuprum-pcb",
              website="http://flatcam.org", repo="https://github.com/Denvi/FlatCAM", official_upstream=False,
              pkg="conda-forge + bitbucket:jpcgt/flatcam", license_name="MIT", install_method="conda",
              install_cmd="buildah bud --network=host -f environments/pcb/tools/flatcam.Containerfile -t localhost/cuprum-tool-flatcam:latest environments/pcb/tools",
              update_cmd="buildah bud --network=host --build-arg TOOL_VERSION=${TOOL_VERSION} -f environments/pcb/tools/flatcam.Containerfile -t localhost/cuprum-tool-flatcam:latest environments/pcb/tools",
              uninstall_cmd="podman rmi localhost/cuprum-tool-flatcam:latest",
              entrypoint="flatcam", verify_cmd="xvfb-run -a python -c 'import FlatCAM, camlib, app_Main; print(8.994)'", deps=["python"], gui=True, colab_compat="unsupported",
              verif_status="verified", latest_stable="8.994-beta",
              verif_notes="Live verified in Debian 13 rootless Podman via Bitbucket jpcgt/flatcam Beta with conda-forge runtime (python=3.11, numpy=1.26, shapely=1.8, ortools-python); zero pip."),
            t("freecad", "FreeCAD", "Parametric 3D MCAD", "Open-source parametric 3D modeler for mechanical enclosures and PCB STEP integration.", "cuprum-pcb",
              website="https://www.freecad.org", repo="https://github.com/FreeCAD/FreeCAD", docs="https://wiki.freecad.org",
              pkg="apt:freecad", license_name="LGPL-2.0-or-later", install_method="apt",
              install_cmd="apt-get install -y freecad", update_cmd="apt-get install -y --only-upgrade freecad", uninstall_cmd="apt-get remove -y freecad",
              entrypoint="freecadcmd", verify_cmd="freecadcmd --version", gui=True, colab_compat="unsupported", ram_mb=4096,
              verif_status="verified", latest_stable="1.0.0+dfsg-8+deb13u3",
              verif_notes="Live verified in Debian 13 rootless Podman via APT freecad=1.0.0+dfsg-8+deb13u3 (`freecadcmd --version` -> FreeCAD 1.0.0)."),
            t("openems", "OpenEMS", "3D EM FDTD Solver", "Free and open electromagnetic field solver using the EC-FDTD method.", "cuprum-pcb",
              website="https://www.openems.de", repo="https://github.com/thliebig/openEMS-Project",
              pkg="source:thliebig/openEMS-Project", license_name="GPL-3.0-or-later", install_method="source",
              install_cmd="buildah bud --network=host -f environments/pcb/tools/openems.Containerfile -t localhost/cuprum-tool-openems:latest environments/pcb/tools",
              update_cmd="buildah bud --network=host --build-arg TOOL_VERSION=${TOOL_VERSION} -f environments/pcb/tools/openems.Containerfile -t localhost/cuprum-tool-openems:latest environments/pcb/tools",
              uninstall_cmd="podman rmi localhost/cuprum-tool-openems:latest",
              entrypoint="openEMS", verify_cmd="openEMS --help", deps=["cmake", "gcc", "python"], min_cpu=4, ram_mb=4096,
              verif_status="verified", latest_stable="v0.37.0",
              verif_notes="Live verified in Debian 13 rootless Podman via thliebig/openEMS-Project v0.37.0 (--disable-GUI --skip-dep-check); openEMS --help exits 0 and prints v0.37.0."),
            t("qucs_s", "QUCS-S", "Circuit Simulator GUI", "Quite Universal Circuit Simulator supporting ngspice, Xyce, and Qucsator backends.", "cuprum-pcb",
              website="https://ra3xdh.github.io", repo="https://github.com/ra3xdh/qucs_s",
              pkg="binary:ra3xdh/qucs_s (AppImage)", license_name="GPL-2.0-or-later", install_method="binary",
              install_cmd="buildah bud --network=host -f environments/pcb/tools/qucs_s.Containerfile -t localhost/cuprum-tool-qucs_s:latest environments/pcb/tools",
              update_cmd="buildah bud --network=host --build-arg TOOL_VERSION=${TOOL_VERSION} -f environments/pcb/tools/qucs_s.Containerfile -t localhost/cuprum-tool-qucs_s:latest environments/pcb/tools",
              uninstall_cmd="podman rmi localhost/cuprum-tool-qucs_s:latest",
              entrypoint="qucs-s", verify_cmd="xvfb-run -a qucs-s --version", deps=["ngspice"], gui=True, colab_compat="unsupported",
              verif_status="verified", latest_stable="26.2.0",
              verif_notes="Live verified in Debian 13 rootless Podman via SHA-256 checked Qucs-S 26.2.0 AppImage + xvfb-run."),
            t("librepcb", "LibrePCB", "EDA Tool", "Free EDA software to develop printed circuit boards with unified library management.", "cuprum-pcb",
              website="https://librepcb.org", repo="https://github.com/LibrePCB/LibrePCB",
              pkg="binary:LibrePCB/LibrePCB", license_name="GPL-3.0-or-later", install_method="binary",
              install_cmd="buildah bud --network=host -f environments/pcb/tools/librepcb.Containerfile -t localhost/cuprum-tool-librepcb:latest environments/pcb/tools",
              update_cmd="buildah bud --network=host --build-arg TOOL_VERSION=${TOOL_VERSION} -f environments/pcb/tools/librepcb.Containerfile -t localhost/cuprum-tool-librepcb:latest environments/pcb/tools",
              uninstall_cmd="podman rmi localhost/cuprum-tool-librepcb:latest",
              entrypoint="librepcb-cli", verify_cmd="librepcb-cli --version", gui=True, colab_compat="unsupported",
              verif_status="verified", latest_stable="2.1.1",
              verif_notes="Live verified in Debian 13 rootless Podman via official LibrePCB 2.1.1 release tarball (LibrePCB CLI 2.1.1)."),
            t("pcb_tools", "pcb-tools", "Gerber/Excellon Python", "Tools to work with PCB Gerber and Excellon data in Python.", "cuprum-pcb",
              repo="https://github.com/curtacircuitos/pcb-tools", pkg="venv:pcb_cad-pcb_tools (pcb-tools==0.1.6)",
              license_name="Apache-2.0", install_method="venv",
              install_cmd="buildah bud --network=host -f environments/pcb/tools/pcb_tools.Containerfile -t localhost/cuprum-tool-pcb_tools:latest environments/pcb/tools",
              update_cmd="buildah bud --network=host --build-arg TOOL_VERSION=${TOOL_VERSION} -f environments/pcb/tools/pcb_tools.Containerfile -t localhost/cuprum-tool-pcb_tools:latest environments/pcb/tools",
              uninstall_cmd="podman rmi localhost/cuprum-tool-pcb_tools:latest",
              entrypoint="python3 -c 'import gerber'", verify_cmd="python3 -c 'import gerber'", deps=["python"],
              verif_status="verified", latest_stable="0.1.6",
              verif_notes="Live verified in Debian 13 rootless Podman & local D:\\Packages\\venvs\\pcb_cad-pcb_tools via isolated venv /opt/cuprum/venvs/pcb_cad-pcb_tools (pcb-tools==0.1.6, RS-274X parse verified)."),
        ],
    }

    cat_e = {
        "category_id": "embedded_firmware",
        "category_name": "Embedded Systems and Firmware",
        "description": "Cross-compilers, debuggers, flashers, RTOS frameworks, and hardware emulators.",
        "tools": [
            t("gcc", "GCC", "C/C++ Compiler", "GNU Compiler Collection for native and cross-target C/C++ compilation.", "cuprum-embedded",
              website="https://gcc.gnu.org/", repo="https://gcc.gnu.org/git/gcc.git",
              pkg="apt:gcc g++", license_name="GPL-3.0-or-later WITH GCC-exception-3.1", install_method="apt",
              install_cmd="apt-get install -y gcc g++", update_cmd="apt-get install -y --only-upgrade gcc g++", uninstall_cmd="apt-get remove -y gcc g++",
              entrypoint="gcc", verify_cmd="gcc --version", supported_modes=["local", "colab_cpu"],
              verif_status="verified", latest_stable="4:14.2.0-1",
              verif_notes="Live verified in Debian 13 rootless Podman via APT gcc=4:14.2.0-1 g++=4:14.2.0-1 (`gcc --version` -> gcc 14.2.0)."),
            t("clang_llvm", "Clang/LLVM", "Compiler Toolchain", "LLVM compiler infrastructure and Clang C/C++/Objective-C frontend.", "cuprum-embedded",
              website="https://clang.llvm.org/", repo="https://github.com/llvm/llvm-project",
              pkg="apt:clang lld", license_name="Apache-2.0 WITH LLVM-exception", install_method="apt",
              install_cmd="apt-get install -y clang lld", update_cmd="apt-get install -y --only-upgrade clang lld", uninstall_cmd="apt-get remove -y clang lld",
              entrypoint="clang", verify_cmd="clang --version", supported_modes=["local", "colab_cpu"],
              verif_status="verified", latest_stable="1:19.0-63",
              verif_notes="Live verified in Debian 13 rootless Podman via APT clang=1:19.0-63 lld=1:19.0-63 (`clang --version` -> Debian clang version 19.1.7)."),
            t("arm_gnu_toolchain", "GNU Arm Toolchain", "ARM Cross Compiler", "Arm GNU Toolchain for bare-metal Cortex-M/R/A firmware compilation.", "cuprum-embedded",
              website="https://developer.arm.com/Tools-and-Software/Arm-GNU-Toolchain", repo=None, official_upstream=True,
              pkg="apt:gcc-arm-none-eabi / Arm tarball", license_name="GPL-3.0 / LGPL / Newlib", install_method="apt",
              install_cmd="apt-get install -y gcc-arm-none-eabi", update_cmd="apt-get install -y --only-upgrade gcc-arm-none-eabi", uninstall_cmd="apt-get remove -y gcc-arm-none-eabi",
              entrypoint="arm-none-eabi-gcc", verify_cmd="arm-none-eabi-gcc --version",
              verif_status="verified", latest_stable="15:14.2.rel1-1",
              verif_notes="Live verified in Debian 13 rootless Podman via APT gcc-arm-none-eabi=15:14.2.rel1-1 (`arm-none-eabi-gcc --version` -> 14.2.1)."),
            t("riscv_gnu_toolchain", "RISC-V GNU Toolchain", "RISC-V Cross Compiler", "GNU C and C++ cross-compiler toolchain for RISC-V targets.", "cuprum-embedded",
              repo="https://github.com/riscv-collab/riscv-gnu-toolchain", pkg="apt:gcc-riscv64-unknown-elf / source",
              license_name="GPL-2.0-or-later / GPL-3.0-or-later", install_method="apt",
              install_cmd="apt-get install -y gcc-riscv64-unknown-elf", update_cmd="apt-get install -y --only-upgrade gcc-riscv64-unknown-elf", uninstall_cmd="apt-get remove -y gcc-riscv64-unknown-elf",
              entrypoint="riscv64-unknown-elf-gcc", verify_cmd="riscv64-unknown-elf-gcc --version",
              verif_status="verified", latest_stable="14.2.0+19",
              verif_notes="Live verified in Debian 13 rootless Podman via APT gcc-riscv64-unknown-elf=14.2.0+19 (`riscv64-unknown-elf-gcc --version` -> 14.2.0)."),
            t("gdb", "GDB", "Debugger", "GNU Source-Level Debugger including multiarch embedded target support.", "cuprum-embedded",
              website="https://www.gnu.org/software/gdb/", repo="https://sourceware.org/git/binutils-gdb.git",
              pkg="apt:gdb-multiarch", license_name="GPL-3.0-or-later", install_method="apt",
              install_cmd="apt-get install -y gdb-multiarch", update_cmd="apt-get install -y --only-upgrade gdb-multiarch", uninstall_cmd="apt-get remove -y gdb-multiarch",
              entrypoint="gdb-multiarch", verify_cmd="gdb-multiarch --version",
              verif_status="verified", latest_stable="16.3-1",
              verif_notes="Live verified in Debian 13 rootless Podman via APT gdb-multiarch=16.3-1 (`gdb-multiarch --version` -> 16.3)."),
            t("openocd", "OpenOCD", "On-Chip Debugger", "Open On-Chip Debugger for JTAG/SWD programming and boundary-scan.", "cuprum-embedded",
              website="https://openocd.org", repo="https://github.com/openocd-org/openocd", official_upstream=False,
              pkg="apt:openocd", license_name="GPL-2.0-or-later", install_method="apt",
              install_cmd="apt-get install -y openocd", update_cmd="apt-get install -y --only-upgrade openocd", uninstall_cmd="apt-get remove -y openocd",
              entrypoint="openocd", verify_cmd="openocd --version", hw_access=["usb", "jtag", "swd"], colab_compat="unsupported",
              verif_status="verified", latest_stable="0.12.0-3+b2",
              verif_notes="Live verified in Debian 13 rootless Podman via APT openocd=0.12.0-3+b2 (`openocd --version` -> 0.12.0); primary upstream on review.openocd.org, GitHub is official mirror."),
            t("pyocd", "pyOCD", "ARM CMSIS-DAP Debugger", "Python library and CLI for programming and debugging Arm Cortex-M MCUs.", "cuprum-embedded",
              website="https://pyocd.io", repo="https://github.com/pyocd/pyOCD", pkg="apt:python3-pyocd",
              license_name="Apache-2.0", install_method="apt",
              install_cmd="apt-get install -y python3-pyocd", update_cmd="apt-get install -y --only-upgrade python3-pyocd", uninstall_cmd="apt-get remove -y python3-pyocd",
              entrypoint="pyocd", verify_cmd="pyocd --version", deps=["python"], hw_access=["usb"], colab_compat="unsupported",
              verif_status="verified", latest_stable="0.36.0-2.1"),
            t("probe_rs", "probe-rs", "Embedded Debug Toolkit", "Modern Rust embedded debugging and flashing toolkit for ARM, RISC-V, and Xtensa.", "cuprum-embedded",
              website="https://probe.rs", repo="https://github.com/probe-rs/probe-rs", pkg="cargo:probe-rs-tools",
              license_name="Apache-2.0 OR MIT", install_method="cargo",
              install_cmd="buildah bud --network=host -f environments/embedded/tools/probe_rs.Containerfile -t localhost/cuprum-tool-probe_rs:latest environments/embedded/tools",
              update_cmd="buildah bud --network=host --build-arg TOOL_VERSION=${TOOL_VERSION} -f environments/embedded/tools/probe_rs.Containerfile -t localhost/cuprum-tool-probe_rs:latest environments/embedded/tools",
              uninstall_cmd="podman rmi localhost/cuprum-tool-probe_rs:latest",
              entrypoint="probe-rs", verify_cmd="probe-rs --version", deps=["rust_cargo"], hw_access=["usb"], colab_compat="unsupported",
              verif_status="verified", latest_stable="0.32.0",
              verif_notes="Live verified in Debian 13 rootless Podman via official probe-rs v0.32.0 release binary."),
            t("esp_idf", "ESP-IDF", "Espressif SDK", "Official IoT development framework for Espressif ESP32 series SoCs.", "cuprum-embedded",
              website="https://idf.espressif.com", repo="https://github.com/espressif/esp-idf", pkg="oci:docker.io/espressif/idf",
              license_name="Apache-2.0", install_method="oci",
              install_cmd="buildah bud --network=host -f environments/embedded/tools/esp_idf.Containerfile -t localhost/cuprum-tool-esp_idf:latest environments/embedded/tools",
              update_cmd="buildah bud --network=host -f environments/embedded/tools/esp_idf.Containerfile -t localhost/cuprum-tool-esp_idf:latest environments/embedded/tools",
              uninstall_cmd="podman rmi localhost/cuprum-tool-esp_idf:latest",
              entrypoint="idf.py", verify_cmd="idf.py --version", deps=["git", "python", "cmake", "ninja", "esptool"], hw_access=["serial", "usb"], colab_compat="partial",
              verif_status="verified", latest_stable="v6.3-dev-940-g2ef4b3a9efb",
              verif_notes="Live verified in Debian 13 rootless Podman via digest-pinned docker.io/espressif/idf OCI image; zero pip."),
            t("zephyr_rtos", "Zephyr RTOS", "Real-Time OS", "Scalable real-time operating system for connected, resource-constrained embedded devices.", "cuprum-embedded",
              website="https://www.zephyrproject.org", repo="https://github.com/zephyrproject-rtos/zephyr", pkg="oci:ghcr.io/zephyrproject-rtos/ci",
              license_name="Apache-2.0", install_method="oci",
              install_cmd="buildah bud --network=host -f environments/embedded/tools/zephyr_rtos.Containerfile -t localhost/cuprum-tool-zephyr_rtos:latest environments/embedded/tools",
              update_cmd="buildah bud --network=host -f environments/embedded/tools/zephyr_rtos.Containerfile -t localhost/cuprum-tool-zephyr_rtos:latest environments/embedded/tools",
              uninstall_cmd="podman rmi localhost/cuprum-tool-zephyr_rtos:latest",
              entrypoint="west", verify_cmd="west --version", deps=["west", "cmake", "ninja", "python", "git"], colab_compat="partial",
              verif_status="verified", latest_stable="west-1.5.0",
              verif_notes="Live verified in Debian 13 rootless Podman via digest-pinned ghcr.io/zephyrproject-rtos/ci OCI image."),
            t("freertos", "FreeRTOS", "Real-Time Kernel", "Market-leading real-time operating system kernel for microcontrollers.", "cuprum-embedded",
              website="https://www.freertos.org", repo="https://github.com/FreeRTOS/FreeRTOS-Kernel", pkg="git:FreeRTOS/FreeRTOS-Kernel",
              license_name="MIT", install_method="git",
              install_cmd="buildah bud --network=host -f environments/embedded/tools/freertos.Containerfile -t localhost/cuprum-tool-freertos:latest environments/embedded/tools",
              update_cmd="buildah bud --network=host --build-arg TOOL_VERSION=${TOOL_VERSION} -f environments/embedded/tools/freertos.Containerfile -t localhost/cuprum-tool-freertos:latest environments/embedded/tools",
              uninstall_cmd="podman rmi localhost/cuprum-tool-freertos:latest",
              entrypoint=None, verify_cmd="test -f /opt/freertos/FreeRTOS-Kernel/include/FreeRTOS.h && grep -m1 '#define tskKERNEL_VERSION_NUMBER' /opt/freertos/FreeRTOS-Kernel/include/task.h", deps=["git", "cmake"],
              verif_status="verified", latest_stable="V11.3.3",
              verif_notes="Live verified in Debian 13 rootless Podman via FreeRTOS/FreeRTOS-Kernel V11.3.3 archive."),
            t("platformio_core", "PlatformIO Core", "Embedded Build CLI", "Cross-platform CLI build system, library manager, and test runner for embedded firmware.", "cuprum-embedded",
              website="https://platformio.org", repo="https://github.com/platformio/platformio-core", pkg="conda-forge:platformio",
              license_name="Apache-2.0", install_method="conda",
              install_cmd="micromamba install -y -c conda-forge platformio=6.2.0", update_cmd="micromamba update -y -c conda-forge platformio", uninstall_cmd="micromamba remove -y platformio",
              entrypoint="pio", verify_cmd="pio --version", deps=["python"], hw_access=["serial", "usb"], colab_compat="partial",
              verif_status="verified", latest_stable="6.2.0"),
            t("west", "West", "Zephyr Meta-Tool", "Multiple-repository management and build orchestration CLI for Zephyr RTOS.", "cuprum-embedded",
              repo="https://github.com/zephyrproject-rtos/west", pkg="conda-forge:west",
              license_name="Apache-2.0", install_method="conda",
              install_cmd="micromamba install -y -c conda-forge west=1.5.0", update_cmd="micromamba update -y -c conda-forge west", uninstall_cmd="micromamba remove -y west",
              entrypoint="west", verify_cmd="west --version", deps=["python", "git"],
              verif_status="verified", latest_stable="1.5.0"),
            t("esptool", "esptool", "Espressif Bootloader CLI", "Python serial utility to communicate with the ROM bootloader in Espressif chips.", "cuprum-embedded",
              repo="https://github.com/espressif/esptool", pkg="apt:esptool",
              license_name="GPL-2.0-or-later", install_method="apt",
              install_cmd="apt-get install -y esptool", update_cmd="apt-get install -y --only-upgrade esptool", uninstall_cmd="apt-get remove -y esptool",
              entrypoint="esptool.py", verify_cmd="esptool.py version", deps=["python", "pyserial"], hw_access=["serial", "usb"], colab_compat="unsupported",
              verif_status="verified", latest_stable="4.7.0+dfsg-0.1"),
            t("dfu_util", "dfu-util", "USB DFU Flasher", "Host-side implementation of the USB Device Firmware Upgrade specification.", "cuprum-embedded",
              website="https://dfu-util.sourceforge.net/", repo="https://git.code.sf.net/p/dfu-util/dfu-util",
              pkg="apt:dfu-util", license_name="GPL-2.0-or-later", install_method="apt",
              install_cmd="apt-get install -y dfu-util", update_cmd="apt-get install -y --only-upgrade dfu-util", uninstall_cmd="apt-get remove -y dfu-util",
              entrypoint="dfu-util", verify_cmd="dfu-util --version", hw_access=["usb"], colab_compat="unsupported",
              verif_status="verified", latest_stable="0.11-3",
              verif_notes="Live verified in Debian 13 rootless Podman via APT dfu-util=0.11-3 (`dfu-util --version` -> 0.11)."),
            t("avrdude", "avrdude", "AVR Flasher", "Utility to download/upload/manipulate ROM and EEPROM contents of AVR microcontrollers.", "cuprum-embedded",
              repo="https://github.com/avrdudes/avrdude", pkg="apt:avrdude",
              license_name="GPL-2.0-or-later", install_method="apt",
              install_cmd="apt-get install -y avrdude", update_cmd="apt-get install -y --only-upgrade avrdude", uninstall_cmd="apt-get remove -y avrdude",
              entrypoint="avrdude", verify_cmd="avrdude -?", hw_access=["usb", "serial"], colab_compat="unsupported",
              verif_status="verified", latest_stable="7.1+dfsg-3+b2",
              verif_notes="Live verified in Debian 13 rootless Podman via APT avrdude=7.1+dfsg-3+b2 (`avrdude -?`)."),
            t("renode", "Renode", "Multi-Node Hardware Sim", "Antmicro virtual development framework for complex multi-node embedded systems.", "cuprum-embedded",
              website="https://renode.io", repo="https://github.com/renode/renode", pkg="binary:renode/renode",
              license_name="MIT", install_method="binary",
              install_cmd="buildah bud --network=host -f environments/embedded/tools/renode.Containerfile -t localhost/cuprum-tool-renode:latest environments/embedded/tools",
              update_cmd="buildah bud --network=host --build-arg TOOL_VERSION=${TOOL_VERSION} -f environments/embedded/tools/renode.Containerfile -t localhost/cuprum-tool-renode:latest environments/embedded/tools",
              uninstall_cmd="podman rmi localhost/cuprum-tool-renode:latest",
              entrypoint="renode", verify_cmd="renode --version", supported_modes=["local", "colab_cpu"],
              verif_status="verified", latest_stable="1.17.1",
              verif_notes="Live verified in Debian 13 rootless Podman via official Renode v1.17.1 portable tarball."),
            t("qemu", "QEMU", "System Emulator", "Generic and open-source machine emulator and virtualizer.", "cuprum-embedded",
              website="https://www.qemu.org", repo="https://github.com/qemu/qemu", official_upstream=False,
              pkg="apt:qemu-system", license_name="GPL-2.0-only", install_method="apt",
              install_cmd="apt-get install -y qemu-system-arm qemu-system-misc", update_cmd="apt-get install -y --only-upgrade qemu-system-arm qemu-system-misc", uninstall_cmd="apt-get remove -y qemu-system-arm qemu-system-misc",
              entrypoint="qemu-system-arm", verify_cmd="qemu-system-arm --version",
              verif_status="verified", latest_stable="1:10.0.13+ds-0+deb13u1",
              verif_notes="Live verified in Debian 13 rootless Podman via APT qemu-system=1:10.0.13+ds-0+deb13u1 (`qemu-system-arm --version` -> 10.0.13)."),
            t("simavr", "simavr", "AVR Simulator", "Lean, mean, and hackable AVR microcontroller simulator.", "cuprum-embedded",
              repo="https://github.com/buserror/simavr", pkg="apt:simavr",
              license_name="GPL-3.0-or-later", install_method="apt",
              install_cmd="apt-get install -y simavr", update_cmd="apt-get install -y --only-upgrade simavr", uninstall_cmd="apt-get remove -y simavr",
              entrypoint="simavr", verify_cmd="simavr --list-cores",
              verif_status="verified", latest_stable="1.6+dfsg-3+b3",
              verif_notes="Live probed in Debian 13 rootless Podman via APT simavr=1.6+dfsg-3+b3 (`simavr --list-cores` prints Supported AVR cores; upstream exits 1 without a .hex file)."),
        ],
    }

    cat_f = {
        "category_id": "programming_build",
        "category_name": "Programming Languages and Build Systems",
        "description": "Core programming runtimes, compilers, assemblers, build generators, and version control.",
        "tools": [
            t("python", "Python", "Language Runtime", "Python 3 interpreter and standard library.", "cuprum-toolchain",
              website="https://www.python.org", repo="https://github.com/python/cpython",
              pkg="apt:python3", license_name="PSF-2.0", install_method="apt",
              install_cmd="apt-get install -y python3 python3-venv", update_cmd="apt-get install -y --only-upgrade python3", uninstall_cmd="apt-get remove -y python3",
              entrypoint="python3", verify_cmd="python3 --version", supported_modes=["local", "colab_cpu"],
              verif_status="verified", latest_stable="3.13.5-1"),
            t("rust_cargo", "Rust/Cargo", "Systems Language & Build", "Rust compiler and Cargo package manager.", "cuprum-toolchain",
              website="https://www.rust-lang.org", repo="https://github.com/rust-lang/rust",
              pkg="rustup:stable", license_name="MIT OR Apache-2.0", install_method="rustup",
              install_cmd="buildah bud --network=host -f environments/programming_build/tools/rust_cargo.Containerfile -t localhost/cuprum-tool-rust_cargo:latest environments/programming_build/tools",
              update_cmd="buildah bud --network=host -f environments/programming_build/tools/rust_cargo.Containerfile -t localhost/cuprum-tool-rust_cargo:latest environments/programming_build/tools",
              uninstall_cmd="podman rmi localhost/cuprum-tool-rust_cargo:latest",
              entrypoint="cargo", verify_cmd="cargo --version", supported_modes=["local", "colab_cpu"],
              verif_status="verified", latest_stable="1.100.1",
              verif_notes="Live verified in Debian 13 rootless Podman via rustup-init (rustc 1.100.1 / cargo 1.100.1)."),
            t("go", "Go", "Language Toolchain", "Go programming language compiler and tooling.", "cuprum-toolchain",
              website="https://go.dev", repo="https://github.com/golang/go", official_upstream=False,
              pkg="apt:golang-go", license_name="BSD-3-Clause", install_method="apt",
              install_cmd="apt-get install -y golang-go", update_cmd="apt-get install -y --only-upgrade golang-go", uninstall_cmd="apt-get remove -y golang-go",
              entrypoint="go", verify_cmd="go version",
              verif_status="verified", latest_stable="2:1.24~2",
              verif_notes="Live verified in Debian 13 rootless Podman via APT golang-go=2:1.24~2 (`go version` -> go1.24.4)."),
            t("java_jdk", "Java JDK", "JVM Development Kit", "OpenJDK Java Development Kit.", "cuprum-toolchain",
              website="https://openjdk.org", repo="https://github.com/openjdk/jdk",
              pkg="apt:default-jdk", license_name="GPL-2.0-only WITH Classpath-exception-2.0", install_method="apt",
              install_cmd="apt-get install -y default-jdk", update_cmd="apt-get install -y --only-upgrade default-jdk", uninstall_cmd="apt-get remove -y default-jdk",
              entrypoint="javac", verify_cmd="javac -version",
              verif_status="verified", latest_stable="2:1.21-76",
              verif_notes="Live verified in Debian 13 rootless Podman via APT default-jdk=2:1.21-76 (`javac -version` -> 21.0.13.1)."),
            t("nodejs", "Node.js", "JavaScript Runtime", "Asynchronous event-driven JavaScript runtime.", "cuprum-toolchain",
              website="https://nodejs.org", repo="https://github.com/nodejs/node",
              pkg="apt:nodejs", license_name="MIT", install_method="apt",
              install_cmd="apt-get install -y nodejs", update_cmd="apt-get install -y --only-upgrade nodejs", uninstall_cmd="apt-get remove -y nodejs",
              entrypoint="node", verify_cmd="node --version",
              verif_status="verified", latest_stable="20.19.2+dfsg-1+deb13u3",
              verif_notes="Live verified in Debian 13 rootless Podman via APT nodejs=20.19.2+dfsg-1+deb13u3 (`node --version` -> v20.19.2)."),
            t("cmake", "CMake", "Build System Generator", "Cross-platform family of tools designed to build, test, and package software.", "cuprum-toolchain",
              website="https://cmake.org/", repo="https://gitlab.kitware.com/cmake/cmake",
              pkg="apt:cmake", license_name="BSD-3-Clause", install_method="apt",
              install_cmd="apt-get install -y cmake", update_cmd="apt-get install -y --only-upgrade cmake", uninstall_cmd="apt-get remove -y cmake",
              entrypoint="cmake", verify_cmd="cmake --version",
              verif_status="verified", latest_stable="3.31.6-2",
              verif_notes="Live verified in Debian 13 rootless Podman via APT cmake=3.31.6-2 (`cmake --version` -> 3.31.6)."),
            t("ninja", "Ninja", "Build Executor", "Small build system with a focus on speed.", "cuprum-toolchain",
              website="https://ninja-build.org/", repo="https://github.com/ninja-build/ninja",
              pkg="apt:ninja-build", license_name="Apache-2.0", install_method="apt",
              install_cmd="apt-get install -y ninja-build", update_cmd="apt-get install -y --only-upgrade ninja-build", uninstall_cmd="apt-get remove -y ninja-build",
              entrypoint="ninja", verify_cmd="ninja --version",
              verif_status="verified", latest_stable="1.12.1-1",
              verif_notes="Live verified in Debian 13 rootless Podman via APT ninja-build=1.12.1-1 (`ninja --version` -> 1.12.1)."),
            t("meson", "Meson", "Build System", "Open-source build system meant to be fast and user-friendly.", "cuprum-toolchain",
              website="https://mesonbuild.com/", repo="https://github.com/mesonbuild/meson",
              pkg="apt:meson", license_name="Apache-2.0", install_method="apt",
              install_cmd="apt-get install -y meson", update_cmd="apt-get install -y --only-upgrade meson", uninstall_cmd="apt-get remove -y meson",
              entrypoint="meson", verify_cmd="meson --version", deps=["python", "ninja"],
              verif_status="verified", latest_stable="1.7.0-1",
              verif_notes="Live verified in Debian 13 rootless Podman via APT meson=1.7.0-1 (`meson --version` -> 1.7.0)."),
            t("make", "Make", "Build Utility", "GNU Make automation tool for compiling and linking programs.", "cuprum-toolchain",
              website="https://www.gnu.org/software/make/", repo=None,
              pkg="apt:make", license_name="GPL-3.0-or-later", install_method="apt",
              install_cmd="apt-get install -y make", update_cmd="apt-get install -y --only-upgrade make", uninstall_cmd="apt-get remove -y make",
              entrypoint="make", verify_cmd="make --version",
              verif_status="verified", latest_stable="4.4.1-2",
              verif_notes="Live verified in Debian 13 rootless Podman via APT make=4.4.1-2 (`make --version` -> GNU Make 4.4.1)."),
            t("llvm_mlir", "LLVM/MLIR", "Compiler IR Framework", "Multi-Level Intermediate Representation and LLVM compiler infrastructure.", "cuprum-toolchain",
              website="https://mlir.llvm.org", repo="https://github.com/llvm/llvm-project",
              pkg="apt:mlir-19-tools / llvm-dev", license_name="Apache-2.0 WITH LLVM-exception", install_method="apt",
              install_cmd="apt-get install -y llvm-dev mlir-19-tools", update_cmd="apt-get install -y --only-upgrade llvm-dev mlir-19-tools", uninstall_cmd="apt-get remove -y llvm-dev mlir-19-tools",
              entrypoint="mlir-opt-19", verify_cmd="mlir-opt-19 --version", deps=["clang_llvm"],
              verif_status="verified", latest_stable="1:19.1.7-3+b1",
              verif_notes="Live verified in Debian 13 rootless Podman via APT mlir-19-tools=1:19.1.7-3+b1 (`mlir-opt-19 --version` -> Debian LLVM 19.1.7)."),
            t("gnu_binutils", "GNU Binutils", "Binary Tools", "GNU assembler, linker, objdump, and binary manipulation utilities.", "cuprum-toolchain",
              website="https://www.gnu.org/software/binutils/", repo="https://sourceware.org/git/binutils-gdb.git",
              pkg="apt:binutils", license_name="GPL-3.0-or-later", install_method="apt",
              install_cmd="apt-get install -y binutils", update_cmd="apt-get install -y --only-upgrade binutils", uninstall_cmd="apt-get remove -y binutils",
              entrypoint="ld", verify_cmd="ld --version",
              verif_status="verified", latest_stable="2.44-3",
              verif_notes="Live verified in Debian 13 rootless Podman via APT binutils=2.44-3 (`ld --version` -> 2.44)."),
            t("gfortran", "GFortran", "Fortran Compiler", "GNU Fortran compiler frontend in GCC.", "cuprum-toolchain",
              website="https://gcc.gnu.org/fortran/", repo="https://gcc.gnu.org/git/gcc.git",
              pkg="apt:gfortran", license_name="GPL-3.0-or-later WITH GCC-exception-3.1", install_method="apt",
              install_cmd="apt-get install -y gfortran", update_cmd="apt-get install -y --only-upgrade gfortran", uninstall_cmd="apt-get remove -y gfortran",
              entrypoint="gfortran", verify_cmd="gfortran --version",
              verif_status="verified", latest_stable="4:14.2.0-1",
              verif_notes="Live verified in Debian 13 rootless Podman via APT gfortran=4:14.2.0-1 (`gfortran --version` -> 14.2.0)."),
            t("nasm", "NASM", "x86 Assembler", "Netwide Assembler for x86/x86-64 architectures.", "cuprum-toolchain",
              website="https://www.nasm.us/", repo="https://github.com/netwide-assembler/nasm",
              pkg="apt:nasm", license_name="BSD-2-Clause", install_method="apt",
              install_cmd="apt-get install -y nasm", update_cmd="apt-get install -y --only-upgrade nasm", uninstall_cmd="apt-get remove -y nasm",
              entrypoint="nasm", verify_cmd="nasm --version",
              verif_status="verified", latest_stable="2.16.03-1",
              verif_notes="Live verified in Debian 13 rootless Podman via APT nasm=2.16.03-1 (`nasm --version` -> 2.16.03)."),
            t("riscv_assembler", "RISC-V Assembler", "RISC-V Assembly Tools", "RISC-V GNU assembler (riscv64-unknown-elf-as) from RISC-V Binutils.", "cuprum-toolchain",
              repo="https://github.com/riscv-collab/riscv-gnu-toolchain", pkg="apt:binutils-riscv64-unknown-elf",
              license_name="GPL-3.0-or-later", install_method="apt",
              install_cmd="apt-get install -y binutils-riscv64-unknown-elf", update_cmd="apt-get install -y --only-upgrade binutils-riscv64-unknown-elf", uninstall_cmd="apt-get remove -y binutils-riscv64-unknown-elf",
              entrypoint="riscv64-unknown-elf-as", verify_cmd="riscv64-unknown-elf-as --version",
              verif_status="verified", latest_stable="2.44-3+7+b1",
              verif_notes="Live verified in Debian 13 rootless Podman via APT binutils-riscv64-unknown-elf=2.44-3+7+b1 (`riscv64-unknown-elf-as --version` -> 2.44)."),
            t("git", "Git", "Version Control", "Distributed version control system.", "cuprum-toolchain",
              website="https://git-scm.com", repo="https://github.com/git/git",
              pkg="apt:git", license_name="GPL-2.0-only", install_method="apt",
              install_cmd="apt-get install -y git", update_cmd="apt-get install -y --only-upgrade git", uninstall_cmd="apt-get remove -y git",
              entrypoint="git", verify_cmd="git --version", supported_modes=["local", "colab_cpu"],
              verif_status="verified", latest_stable="1:2.47.3-0+deb13u1",
              verif_notes="Live verified in Debian 13 rootless Podman via APT git=1:2.47.3-0+deb13u1 (`git --version` -> 2.47.3)."),
        ],
    }

    cat_g = {
        "category_id": "instrumentation",
        "category_name": "Instrumentation, Testing and Measurement",
        "description": "Logic analyzers, VISA/SCPI instrument control, serial interfaces, network diagnostics, and USB probing.",
        "tools": [
            t("sigrok", "Sigrok", "Signal Analysis CLI", "Portable, cross-platform signal analysis CLI (sigrok-cli) and libsigrok.", "cuprum-instrumentation",
              website="https://sigrok.org", repo="https://github.com/sigrokproject/sigrok-cli", official_upstream=False,
              pkg="apt:sigrok-cli", license_name="GPL-3.0-or-later", install_method="apt",
              install_cmd="apt-get install -y sigrok-cli", update_cmd="apt-get install -y --only-upgrade sigrok-cli", uninstall_cmd="apt-get remove -y sigrok-cli",
              entrypoint="sigrok-cli", verify_cmd="sigrok-cli --version", hw_access=["usb"], colab_compat="unsupported",
              verif_status="verified", latest_stable="0.7.2-1+b2",
              verif_notes="Live verified in Debian 13 rootless Podman via APT sigrok-cli=0.7.2-1+b2 (`sigrok-cli --version` -> 0.7.2)."),
            t("pulseview", "PulseView", "Logic Analyzer GUI", "Qt-based logic analyzer, oscilloscope, and MSO GUI for sigrok.", "cuprum-instrumentation",
              website="https://sigrok.org/wiki/PulseView", repo="https://github.com/sigrokproject/pulseview", official_upstream=False,
              pkg="apt:pulseview", license_name="GPL-3.0-or-later", install_method="apt",
              install_cmd="apt-get install -y pulseview", update_cmd="apt-get install -y --only-upgrade pulseview", uninstall_cmd="apt-get remove -y pulseview",
              entrypoint="pulseview", verify_cmd="QT_QPA_PLATFORM=offscreen pulseview --version", gui=True, hw_access=["usb"], colab_compat="unsupported",
              verif_status="verified", latest_stable="0.4.2-3+b4",
              verif_notes="Live verified in Debian 13 rootless Podman via APT pulseview=0.4.2-3+b4 (`QT_QPA_PLATFORM=offscreen pulseview --version` -> PulseView 0.4.2)."),
            t("openhtf", "OpenHTF", "Hardware Test Framework", "Google Python hardware testing framework for automated DUT stations.", "cuprum-instrumentation",
              website="https://openhtf.com", repo="https://github.com/google/openhtf", pkg="venv:instrumentation-openhtf (openhtf==1.6.3)",
              license_name="Apache-2.0", install_method="venv",
              install_cmd="buildah bud --network=host -f environments/instrumentation/tools/openhtf.Containerfile -t localhost/cuprum-tool-openhtf:latest environments/instrumentation/tools",
              update_cmd="buildah bud --network=host --build-arg TOOL_VERSION=${TOOL_VERSION} -f environments/instrumentation/tools/openhtf.Containerfile -t localhost/cuprum-tool-openhtf:latest environments/instrumentation/tools",
              uninstall_cmd="podman rmi localhost/cuprum-tool-openhtf:latest",
              entrypoint="python3 -c 'import openhtf'", verify_cmd="python3 -c 'import openhtf'", deps=["python"],
              verif_status="verified", latest_stable="1.6.3",
              verif_notes="Live verified in Debian 13 rootless Podman & local D:\\Packages\\venvs\\instrumentation-openhtf via isolated venv /opt/cuprum/venvs/instrumentation-openhtf (openhtf==1.6.3)."),
            t("pyvisa", "PyVISA", "SCPI/VISA Instrument Control", "Python frontend for VISA instrument control over USB, GPIB, Serial, and Ethernet.", "cuprum-instrumentation",
              website="https://pyvisa.readthedocs.io", repo="https://github.com/pyvisa/pyvisa", pkg="apt:python3-pyvisa python3-pyvisa-py",
              license_name="MIT", install_method="apt",
              install_cmd="apt-get install -y python3-pyvisa python3-pyvisa-py", update_cmd="apt-get install -y --only-upgrade python3-pyvisa python3-pyvisa-py", uninstall_cmd="apt-get remove -y python3-pyvisa python3-pyvisa-py",
              entrypoint="pyvisa-info", verify_cmd="pyvisa-info", deps=["python", "pyserial"], hw_access=["usb", "serial"],
              verif_status="verified", latest_stable="1.14.1-1"),
            t("pyserial", "PySerial", "Serial Port Interface", "Python serial port access module.", "cuprum-instrumentation",
              repo="https://github.com/pyserial/pyserial", pkg="apt:python3-serial",
              license_name="BSD-3-Clause", install_method="apt",
              install_cmd="apt-get install -y python3-serial", update_cmd="apt-get install -y --only-upgrade python3-serial", uninstall_cmd="apt-get remove -y python3-serial",
              entrypoint="python3 -m serial.tools.list_ports", verify_cmd="python3 -c 'import serial; print(serial.__version__)'",
              deps=["python"], hw_access=["serial"],
              verif_status="verified", latest_stable="3.5-2"),
            t("saleae_logic", "Saleae Logic 2", "Proprietary Logic Analyzer", "Official Saleae Logic 2 software (free of charge proprietary binary) for Saleae USB logic analyzers.", "cuprum-instrumentation",
              website="https://www.saleae.com", repo=None, docs="https://support.saleae.com/user-guide/sw-installation", official_upstream=True,
              pkg="https://www.saleae.com/downloads", license_name="Proprietary Freeware (Saleae License Agreement — free of charge)",
              proprietary=True, redistribution_allowed=False,
              prop_notes="Closed-source proprietary binary provided free of charge for Saleae hardware users (not open source); install from https://www.saleae.com/downloads (Linux AppImage + 99-SaleaeLogic.rules udev or Windows installer). Never bundle into Cuprum OCI images.",
              install_method="vendor_installer",
              install_cmd="Download Saleae Logic 2 AppImage from https://www.saleae.com/downloads and install /etc/udev/rules.d/99-SaleaeLogic.rules",
              update_cmd="Download latest Saleae Logic 2 release from https://www.saleae.com/downloads or apply built-in Logic 2 updater",
              uninstall_cmd="Remove user-installed Saleae Logic 2 AppImage and /etc/udev/rules.d/99-SaleaeLogic.rules",
              entrypoint="Logic-2.x.x-linux-x64.AppImage",
              verify_cmd="test -f /etc/udev/rules.d/99-SaleaeLogic.rules && lsusb -d 21a9:",
              gui=True, hw_access=["usb"], colab_compat="unsupported",
              verif_status="requires_validation", verif_notes="Free-of-charge proprietary vendor binary; requires host GUI, USB hardware, and manual vendor download from https://www.saleae.com/downloads (hardware USB capture unverified offline)."),
            t("wireshark", "Wireshark", "Packet Analyzer", "Network and USB protocol analyzer (with tshark CLI).", "cuprum-instrumentation",
              website="https://www.wireshark.org", repo="https://github.com/wireshark/wireshark",
              pkg="apt:tshark wireshark", license_name="GPL-2.0-or-later", install_method="apt",
              install_cmd="apt-get install -y tshark", update_cmd="apt-get install -y --only-upgrade tshark", uninstall_cmd="apt-get remove -y tshark",
              entrypoint="tshark", verify_cmd="tshark --version", hw_access=["network", "usb"], colab_compat="unsupported",
              verif_status="verified", latest_stable="4.4.19-0+deb13u1",
              verif_notes="Live verified in Debian 13 rootless Podman via APT tshark/wireshark=4.4.19-0+deb13u1 (`tshark --version` -> 4.4.19)."),
            t("usbutils", "USButils", "USB Inspection Tools", "Linux lsusb and USB descriptor diagnostic utilities.", "cuprum-instrumentation",
              repo="https://git.kernel.org/pub/scm/linux/kernel/git/gregkh/usbutils.git/", pkg="apt:usbutils",
              license_name="GPL-2.0-or-later", install_method="apt",
              install_cmd="apt-get install -y usbutils", update_cmd="apt-get install -y --only-upgrade usbutils", uninstall_cmd="apt-get remove -y usbutils",
              entrypoint="lsusb", verify_cmd="lsusb --version", hw_access=["usb"], colab_compat="unsupported",
              verif_status="verified", latest_stable="1:018-2",
              verif_notes="Live verified in Debian 13 rootless Podman via APT usbutils=1:018-2 (`lsusb --version` -> 018)."),
            t("udev_tools", "udev tools", "Device Node Manager", "systemd-udev device management utilities (udevadm) for hardware rule setup.", "cuprum-instrumentation",
              repo="https://github.com/systemd/systemd", pkg="apt:udev",
              license_name="LGPL-2.1-or-later / GPL-2.0-or-later", install_method="apt",
              install_cmd="apt-get install -y udev", update_cmd="apt-get install -y --only-upgrade udev", uninstall_cmd="apt-get remove -y udev",
              entrypoint="udevadm", verify_cmd="udevadm --version", hw_access=["usb", "serial"], colab_compat="unsupported",
              verif_status="verified", latest_stable="257.13-1~deb13u1",
              verif_notes="Live verified in Debian 13 rootless Podman via APT udev=257.13-1~deb13u1 (`udevadm --version` -> 257)."),
            t("iperf3", "iperf3", "Network Bandwidth Bench", "Active measurement tool for maximum achievable IP network bandwidth.", "cuprum-instrumentation",
              repo="https://github.com/esnet/iperf", pkg="apt:iperf3",
              license_name="BSD-3-Clause-LBNL", install_method="apt",
              install_cmd="apt-get install -y iperf3", update_cmd="apt-get install -y --only-upgrade iperf3", uninstall_cmd="apt-get remove -y iperf3",
              entrypoint="iperf3", verify_cmd="iperf3 --version", hw_access=["network"],
              verif_status="verified", latest_stable="3.18-2+deb13u2",
              verif_notes="Live verified in Debian 13 rootless Podman via APT iperf3=3.18-2+deb13u2 (`iperf3 --version` -> iperf 3.18)."),
        ],
    }

    cat_h = {
        "category_id": "rf_dsp",
        "category_name": "RF Engineering and DSP",
        "description": "Software-defined radio, RF network analysis, DSP primitives, and numerical signal modeling.",
        "tools": [
            t("gnuradio", "GNU Radio", "SDR & DSP Framework", "Free and open-source software development toolkit providing signal processing blocks for SDR.", "cuprum-rf-dsp",
              website="https://www.gnuradio.org", repo="https://github.com/gnuradio/gnuradio",
              pkg="apt:gnuradio", license_name="GPL-3.0-or-later", install_method="apt",
              install_cmd="apt-get install -y gnuradio", update_cmd="apt-get install -y --only-upgrade gnuradio", uninstall_cmd="apt-get remove -y gnuradio",
              entrypoint="gnuradio-companion", verify_cmd="gnuradio-config-info --version", gui=True, hw_access=["usb"], colab_compat="partial",
              verif_status="verified", latest_stable="3.10.12.0-1",
              verif_notes="Live verified in Debian 13 rootless Podman via APT gnuradio=3.10.12.0-1 (`gnuradio-config-info --version` -> 3.10.12.0)."),
            t("gqrx", "Gqrx", "SDR Receiver GUI", "Open-source software defined radio receiver powered by GNU Radio and Qt.", "cuprum-rf-dsp",
              website="https://www.gqrx.dk", repo="https://github.com/gqrx-sdr/gqrx",
              pkg="apt:gqrx-sdr", license_name="GPL-3.0-or-later", install_method="apt",
              install_cmd="apt-get install -y gqrx-sdr", update_cmd="apt-get install -y --only-upgrade gqrx-sdr", uninstall_cmd="apt-get remove -y gqrx-sdr",
              entrypoint="gqrx", verify_cmd="LC_ALL=C.UTF-8 QT_QPA_PLATFORM=offscreen gqrx -h", deps=["gnuradio", "gr_osmosdr"], gui=True, hw_access=["usb", "audio"], colab_compat="unsupported",
              verif_status="verified", latest_stable="2.17.6-2+b2",
              verif_notes="Live verified in Debian 13 rootless Podman via APT gqrx-sdr=2.17.6-2+b2 (`LC_ALL=C.UTF-8 QT_QPA_PLATFORM=offscreen gqrx -h` -> Gqrx 2.17.6)."),
            t("soapysdr", "SoapySDR", "Vendor-Neutral SDR API", "Vendor and platform neutral SDR support library.", "cuprum-rf-dsp",
              repo="https://github.com/pothosware/SoapySDR", pkg="apt:soapysdr-tools libsoapysdr-dev",
              license_name="BSL-1.0", install_method="apt",
              install_cmd="apt-get install -y soapysdr-tools libsoapysdr-dev", update_cmd="apt-get install -y --only-upgrade soapysdr-tools libsoapysdr-dev", uninstall_cmd="apt-get remove -y soapysdr-tools libsoapysdr-dev",
              entrypoint="SoapySDRUtil", verify_cmd="SoapySDRUtil --info", hw_access=["usb"], colab_compat="unsupported",
              verif_status="verified", latest_stable="0.8.1-5+b2",
              verif_notes="Live verified in Debian 13 rootless Podman via APT soapysdr-tools=0.8.1-5+b2 (`SoapySDRUtil --info`)."),
            t("gr_osmosdr", "gr-osmosdr", "Osmocom SDR Block", "GNU Radio source/sink block supporting RTL-SDR, HackRF, BladeRF, and SoapySDR.", "cuprum-rf-dsp",
              repo="https://github.com/osmocom/gr-osmosdr", official_upstream=False,
              pkg="apt:gr-osmosdr", license_name="GPL-3.0-or-later", install_method="apt",
              install_cmd="apt-get install -y gr-osmosdr", update_cmd="apt-get install -y --only-upgrade gr-osmosdr", uninstall_cmd="apt-get remove -y gr-osmosdr",
              entrypoint=None, verify_cmd="dpkg -s gr-osmosdr", deps=["gnuradio", "soapysdr"], hw_access=["usb"], colab_compat="unsupported",
              verif_status="verified", latest_stable="0.2.6-4",
              verif_notes="Live verified in Debian 13 rootless Podman via APT gr-osmosdr=0.2.6-4."),
            t("liquid_dsp", "liquid-dsp", "C DSP Library", "Signal processing library for software-defined radio written in C.", "cuprum-rf-dsp",
              website="https://liquidsdr.org", repo="https://github.com/jgaeddert/liquid-dsp",
              pkg="apt:libliquid-dev", license_name="MIT", install_method="apt",
              install_cmd="apt-get install -y libliquid-dev", update_cmd="apt-get install -y --only-upgrade libliquid-dev", uninstall_cmd="apt-get remove -y libliquid-dev",
              entrypoint=None, verify_cmd="dpkg -s libliquid-dev", deps=["gcc"],
              verif_status="verified", latest_stable="1.7.0-1",
              verif_notes="Live verified in Debian 13 rootless Podman via APT libliquid-dev=1.7.0-1."),
            t("gnu_octave", "GNU Octave", "Numerical Computing", "High-level numerical computation language largely compatible with MATLAB.", "cuprum-rf-dsp",
              website="https://octave.org", repo="https://hg.octave.org/octave",
              pkg="apt:octave", license_name="GPL-3.0-or-later", install_method="apt",
              install_cmd="apt-get install -y octave", update_cmd="apt-get install -y --only-upgrade octave", uninstall_cmd="apt-get remove -y octave",
              entrypoint="octave-cli", verify_cmd="octave-cli --version", supported_modes=["local", "colab_cpu"],
              verif_status="verified", latest_stable="9.4.0-1",
              verif_notes="Live verified in Debian 13 rootless Podman via APT octave=9.4.0-1 (`octave-cli --version` -> GNU Octave, version 9.4.0)."),
            t("scikit_rf", "scikit-rf", "RF Network Analysis", "Object-oriented Python package for RF/Microwave engineering (S-parameters, Touchstone, VNA).", "cuprum-rf-dsp",
              website="https://scikit-rf.org", repo="https://github.com/scikit-rf/scikit-rf",
              pkg="conda-forge:scikit-rf", license_name="BSD-3-Clause", install_method="conda",
              install_cmd="micromamba install -y -c conda-forge scikit-rf=2.3.0", update_cmd="micromamba update -y -c conda-forge scikit-rf", uninstall_cmd="micromamba remove -y scikit-rf",
              entrypoint="python3 -c 'import skrf'", verify_cmd="python3 -c 'import skrf; print(skrf.__version__)'",
              deps=["python", "numpy", "scipy"], supported_modes=["local", "colab_cpu"],
              verif_status="verified", latest_stable="2.3.0"),
            t("python_sci_stack", "Python Scientific Computing Stack", "SciPy/Matplotlib/Pandas Meta-Stack", "Curated scientific computing Python environment bundle referencing NumPy, SciPy, SymPy, and Matplotlib.", "cuprum-rf-dsp",
              website="https://scientific-python.org", repo=None,
              pkg="apt:python3-numpy python3-scipy python3-sympy python3-matplotlib python3-pandas", license_name="BSD-3-Clause / PSF", install_method="apt",
              install_cmd="apt-get install -y python3-numpy python3-scipy python3-sympy python3-matplotlib python3-pandas", update_cmd="apt-get install -y --only-upgrade python3-numpy python3-scipy python3-sympy python3-matplotlib python3-pandas", uninstall_cmd="apt-get remove -y python3-matplotlib python3-pandas",
              entrypoint="python3", verify_cmd="python3 -c 'import numpy, scipy, sympy, matplotlib'",
              deps=["python", "numpy", "scipy", "sympy"], supported_modes=["local", "colab_cpu"],
              verif_status="verified", latest_stable="3.10.1+dfsg1-4"),
        ],
    }

    cat_i = {
        "category_id": "ai_ml",
        "category_name": "AI, ML and Scientific Computing",
        "description": "Deep learning, edge inference runtimes, computer vision, classical ML, and accelerated numerical computing.",
        "tools": [
            t("pytorch", "PyTorch", "Deep Learning Framework", "Tensors and dynamic neural networks in Python with strong GPU acceleration.", "cuprum-aiml",
              website="https://pytorch.org", repo="https://github.com/pytorch/pytorch",
              pkg="apt:python3-torch", license_name="BSD-3-Clause", install_method="apt",
              install_cmd="apt-get install -y python3-torch", update_cmd="apt-get install -y --only-upgrade python3-torch", uninstall_cmd="apt-get remove -y python3-torch",
              entrypoint="python3 -c 'import torch'", verify_cmd="python3 -c 'import torch; print(torch.__version__)'",
              deps=["python", "numpy"], gpu_backend="CUDA", ram_mb=8192, supported_modes=["local", "colab_cpu", "colab_gpu", "hybrid"],
              verif_status="verified", latest_stable="2.6.0+dfsg-7"),
            t("onnxruntime", "ONNX Runtime", "Cross-Platform ML Inference", "Cross-platform inference and training accelerator for ONNX models.", "cuprum-aiml",
              website="https://onnxruntime.ai", repo="https://github.com/microsoft/onnxruntime",
              pkg="apt:python3-onnxruntime", license_name="MIT", install_method="apt",
              install_cmd="apt-get install -y python3-onnxruntime", update_cmd="apt-get install -y --only-upgrade python3-onnxruntime", uninstall_cmd="apt-get remove -y python3-onnxruntime",
              entrypoint="python3 -c 'import onnxruntime'", verify_cmd="python3 -c 'import onnxruntime; print(onnxruntime.__version__)'",
              deps=["python", "numpy"], gpu_backend="CUDA/CPU", supported_modes=["local", "colab_cpu", "colab_gpu"],
              verif_status="verified", latest_stable="1.21.0+dfsg-1"),
            t("litert", "TensorFlow Lite / LiteRT", "Edge ML Inference", "Google high-performance runtime for on-device and embedded AI inference.", "cuprum-aiml",
              website="https://ai.google.dev/edge/litert", repo="https://github.com/google-ai-edge/LiteRT",
              pkg="venv:ai_ml-litert (ai-edge-litert==2.5.0)", license_name="Apache-2.0", install_method="venv",
              install_cmd="buildah bud --network=host -f environments/aiml/tools/litert.Containerfile -t localhost/cuprum-tool-litert:latest environments/aiml/tools",
              update_cmd="buildah bud --network=host --build-arg TOOL_VERSION=${TOOL_VERSION} -f environments/aiml/tools/litert.Containerfile -t localhost/cuprum-tool-litert:latest environments/aiml/tools",
              uninstall_cmd="podman rmi localhost/cuprum-tool-litert:latest",
              entrypoint="python3 -c 'import ai_edge_litert'", verify_cmd="python3 -c 'import ai_edge_litert'",
              deps=["python", "numpy"], sys_libs=["libstdc++6"], supported_modes=["local", "colab_cpu"],
              verif_status="verified", latest_stable="2.5.0",
              verif_notes="Live verified in Debian 13 rootless Podman & local D:\\Packages\\venvs\\ai_ml-litert via isolated venv /opt/cuprum/venvs/ai_ml-litert (ai-edge-litert==2.5.0)."),
            t("opencv", "OpenCV", "Computer Vision", "Open Source Computer Vision and image processing library.", "cuprum-aiml",
              website="https://opencv.org", repo="https://github.com/opencv/opencv",
              pkg="apt:python3-opencv", license_name="Apache-2.0", install_method="apt",
              install_cmd="apt-get install -y python3-opencv", update_cmd="apt-get install -y --only-upgrade python3-opencv", uninstall_cmd="apt-get remove -y python3-opencv",
              entrypoint="python3 -c 'import cv2'", verify_cmd="python3 -c 'import cv2; print(cv2.__version__)'",
              deps=["python", "numpy"], supported_modes=["local", "colab_cpu", "colab_gpu"],
              verif_status="verified", latest_stable="4.10.0+dfsg-5"),
            t("scikit_learn", "scikit-learn", "Classical Machine Learning", "Machine learning in Python for classification, regression, and clustering.", "cuprum-aiml",
              website="https://scikit-learn.org", repo="https://github.com/scikit-learn/scikit-learn",
              pkg="apt:python3-sklearn", license_name="BSD-3-Clause", install_method="apt",
              install_cmd="apt-get install -y python3-sklearn", update_cmd="apt-get install -y --only-upgrade python3-sklearn", uninstall_cmd="apt-get remove -y python3-sklearn",
              entrypoint="python3 -c 'import sklearn'", verify_cmd="python3 -c 'import sklearn; print(sklearn.__version__)'",
              deps=["python", "numpy", "scipy"], supported_modes=["local", "colab_cpu"],
              verif_status="verified", latest_stable="1.4.2+dfsg-8"),
            t("hf_transformers", "Hugging Face Transformers", "Model Library", "State-of-the-art pretrained transformer models for PyTorch and JAX.", "cuprum-aiml",
              website="https://huggingface.co/docs/transformers", repo="https://github.com/huggingface/transformers",
              pkg="conda-forge:transformers", license_name="Apache-2.0", install_method="conda",
              install_cmd="micromamba install -y -c conda-forge transformers=5.24.1", update_cmd="micromamba update -y -c conda-forge transformers", uninstall_cmd="micromamba remove -y transformers",
              entrypoint="python3 -c 'import transformers'", verify_cmd="python3 -c 'import transformers; print(transformers.__version__)'",
              deps=["python", "pytorch"], supported_modes=["local", "colab_cpu", "colab_gpu", "hybrid"],
              verif_status="verified", latest_stable="5.24.1"),
            t("apache_tvm", "Apache TVM", "ML Compiler Stack", "Open deep learning compiler stack for CPUs, GPUs, and specialized accelerators.", "cuprum-aiml",
              website="https://tvm.apache.org", repo="https://github.com/apache/tvm",
              pkg="source:apache/tvm", license_name="Apache-2.0", install_method="source",
              entrypoint="python3 -c 'import tvm'", verify_cmd="python3 -c 'import tvm; print(tvm.__version__)'",
              deps=["python", "cmake", "clang_llvm"], supported_modes=["local", "colab_cpu", "colab_gpu"],
              verif_status="requires_validation"),
            t("llama_cpp", "llama.cpp", "Local LLM Inference", "LLM inference in pure C/C++ with minimal dependencies and quantized CPU/GPU execution.", "cuprum-aiml",
              repo="https://github.com/ggml-org/llama.cpp", pkg="source:ggml-org/llama.cpp",
              license_name="MIT", install_method="source",
              install_cmd="buildah bud --network=host -f environments/aiml/tools/llama_cpp.Containerfile -t localhost/cuprum-tool-llama_cpp:latest environments/aiml/tools",
              update_cmd="buildah bud --network=host --build-arg TOOL_VERSION=${TOOL_VERSION} -f environments/aiml/tools/llama_cpp.Containerfile -t localhost/cuprum-tool-llama_cpp:latest environments/aiml/tools",
              uninstall_cmd="podman rmi localhost/cuprum-tool-llama_cpp:latest",
              entrypoint="llama-cli", verify_cmd="llama-cli --version",
              deps=["cmake", "gcc"], gpu_backend="CUDA/Vulkan", supported_modes=["local", "colab_cpu", "colab_gpu"],
              verif_status="verified", latest_stable="1.1.1-dev",
              verif_notes="Live verified in Debian 13 rootless Podman via CMake C++ build of ggml-org/llama.cpp (b13267 / llama-cli 1.1.1-dev)."),
            t("jax", "JAX", "Accelerated Array Computing", "Composable transformations of Python+NumPy programs with XLA compilation.", "cuprum-aiml",
              website="https://docs.jax.dev", repo="https://github.com/jax-ml/jax",
              pkg="conda-forge:jax", license_name="Apache-2.0", install_method="conda",
              install_cmd="micromamba install -y -c conda-forge jax=0.12.1", update_cmd="micromamba update -y -c conda-forge jax", uninstall_cmd="micromamba remove -y jax",
              entrypoint="python3 -c 'import jax'", verify_cmd="python3 -c 'import jax; print(jax.__version__)'",
              deps=["python", "numpy", "scipy"], gpu_backend="CUDA/TPU", supported_modes=["local", "colab_cpu", "colab_gpu", "colab_tpu"],
              verif_status="verified", latest_stable="0.12.1"),
        ],
    }

    cat_j = {
        "category_id": "infrastructure_devops",
        "category_name": "Engineering Infrastructure and DevOps",
        "description": "Daemonless containers, infrastructure as code, observability, remote access, and developer tooling.",
        "tools": [
            t("podman", "Podman", "Container Engine", "Daemonless OCI container engine for managing pods, containers, and volumes.", "cuprum-infra",
              website="https://podman.io", repo="https://github.com/containers/podman",
              pkg="apt:podman", license_name="Apache-2.0", install_method="apt",
              install_cmd="apt-get install -y podman", update_cmd="apt-get install -y --only-upgrade podman", uninstall_cmd="apt-get remove -y podman",
              entrypoint="podman", verify_cmd="podman --version", colab_compat="unsupported",
              verif_status="verified", latest_stable="5.4.2+ds1-2+b2",
              verif_notes="Live verified in Debian 13 rootless Podman via APT podman=5.4.2+ds1-2+b2 (`podman --version` -> 5.4.2)."),
            t("buildah", "Buildah", "OCI Image Builder", "Tool that facilitates building OCI container images without a daemon.", "cuprum-infra",
              website="https://buildah.io", repo="https://github.com/containers/buildah",
              pkg="apt:buildah", license_name="Apache-2.0", install_method="apt",
              install_cmd="apt-get install -y buildah", update_cmd="apt-get install -y --only-upgrade buildah", uninstall_cmd="apt-get remove -y buildah",
              entrypoint="buildah", verify_cmd="buildah --version", colab_compat="unsupported",
              verif_status="verified", latest_stable="1.39.3+ds1-1+b7",
              verif_notes="Live verified in Debian 13 rootless Podman via APT buildah=1.39.3+ds1-1+b7 (`buildah --version` -> 1.39.3)."),
            t("skopeo", "Skopeo", "Container Image Utility", "Command-line utility for inspecting, signing, and copying container images.", "cuprum-infra",
              repo="https://github.com/containers/skopeo", pkg="apt:skopeo",
              license_name="Apache-2.0", install_method="apt",
              install_cmd="apt-get install -y skopeo", update_cmd="apt-get install -y --only-upgrade skopeo", uninstall_cmd="apt-get remove -y skopeo",
              entrypoint="skopeo", verify_cmd="skopeo --version", colab_compat="unsupported",
              verif_status="verified", latest_stable="1.18.0+ds1-1+b5",
              verif_notes="Live verified in Debian 13 rootless Podman via APT skopeo=1.18.0+ds1-1+b5 (`skopeo --version` -> 1.18.0)."),
            t("openssh", "OpenSSH", "Secure Remote Shell", "OpenSSH client and server utilities for encrypted remote access and tunneling.", "cuprum-infra",
              website="https://www.openssh.com", repo="https://github.com/openssh/openssh-portable", official_upstream=False,
              pkg="apt:openssh-client", license_name="BSD-style", install_method="apt",
              install_cmd="apt-get install -y openssh-client", update_cmd="apt-get install -y --only-upgrade openssh-client", uninstall_cmd="apt-get remove -y openssh-client",
              entrypoint="ssh", verify_cmd="ssh -V",
              verif_status="verified", latest_stable="1:10.0p1-7+deb13u4",
              verif_notes="Live verified in Debian 13 rootless Podman via APT openssh-client=1:10.0p1-7+deb13u4 (`ssh -V` -> OpenSSH_10.0p2)."),
            t("ansible", "Ansible", "Configuration Automation", "Agentless IT and workstation automation engine.", "cuprum-infra",
              website="https://www.ansible.com", repo="https://github.com/ansible/ansible",
              pkg="apt:ansible-core", license_name="GPL-3.0-or-later", install_method="apt",
              install_cmd="apt-get install -y ansible-core", update_cmd="apt-get install -y --only-upgrade ansible-core", uninstall_cmd="apt-get remove -y ansible-core",
              entrypoint="ansible", verify_cmd="ansible --version", deps=["python", "openssh"],
              verif_status="verified", latest_stable="2.19.11-0+deb13u1"),
            t("opentofu", "Terraform / OpenTofu", "Infrastructure as Code", "Open-source Infrastructure as Code tool (OpenTofu, Linux Foundation fork of Terraform).", "cuprum-infra",
              website="https://opentofu.org", repo="https://github.com/opentofu/opentofu",
              pkg="binary:opentofu/opentofu (.deb)", license_name="MPL-2.0", install_method="binary",
              install_cmd="buildah bud --network=host -f environments/infrastructure_devops/tools/opentofu.Containerfile -t localhost/cuprum-tool-opentofu:latest environments/infrastructure_devops/tools",
              update_cmd="buildah bud --network=host --build-arg TOOL_VERSION=${TOOL_VERSION} -f environments/infrastructure_devops/tools/opentofu.Containerfile -t localhost/cuprum-tool-opentofu:latest environments/infrastructure_devops/tools",
              uninstall_cmd="podman rmi localhost/cuprum-tool-opentofu:latest",
              entrypoint="tofu", verify_cmd="tofu --version",
              verif_status="verified", latest_stable="1.13.11",
              verif_notes="Live verified in Debian 13 rootless Podman via official OpenTofu v1.13.11 .deb + SHA256SUMS."),
            t("k3s", "Kubernetes / k3s Tools", "Lightweight Kubernetes", "Lightweight certified Kubernetes distribution and kubectl tooling.", "cuprum-infra",
              website="https://k3s.io", repo="https://github.com/k3s-io/k3s",
              pkg="binary:k3s-io/k3s", license_name="Apache-2.0", install_method="binary",
              install_cmd="buildah bud --network=host -f environments/infrastructure_devops/tools/k3s.Containerfile -t localhost/cuprum-tool-k3s:latest environments/infrastructure_devops/tools",
              update_cmd="buildah bud --network=host --build-arg TOOL_VERSION=${TOOL_VERSION} -f environments/infrastructure_devops/tools/k3s.Containerfile -t localhost/cuprum-tool-k3s:latest environments/infrastructure_devops/tools",
              uninstall_cmd="podman rmi localhost/cuprum-tool-k3s:latest",
              entrypoint="k3s", verify_cmd="k3s --version", colab_compat="unsupported",
              verif_status="verified", latest_stable="v1.37.3+k3s1",
              verif_notes="Live verified in Debian 13 rootless Podman via official k3s-io/k3s release binary."),
            t("prometheus", "Prometheus", "Metrics & Monitoring", "Open-source systems monitoring and time-series alerting toolkit.", "cuprum-infra",
              website="https://prometheus.io", repo="https://github.com/prometheus/prometheus",
              pkg="apt:prometheus / upstream tarball", license_name="Apache-2.0", install_method="apt",
              install_cmd="apt-get install -y prometheus", update_cmd="apt-get install -y --only-upgrade prometheus", uninstall_cmd="apt-get remove -y prometheus",
              entrypoint="prometheus", verify_cmd="prometheus --version", colab_compat="unsupported",
              verif_status="verified", latest_stable="2.53.3+ds1-2",
              verif_notes="Live verified in Debian 13 rootless Podman via APT prometheus=2.53.3+ds1-2 (`prometheus --version` -> 2.53.3)."),
            t("grafana", "Grafana", "Observability Dashboards", "Open-source analytics and interactive monitoring visualization platform.", "cuprum-infra",
              website="https://grafana.com", repo="https://github.com/grafana/grafana",
              pkg="binary:dl.grafana.com (.deb)", license_name="AGPL-3.0-only", install_method="binary",
              install_cmd="buildah bud --network=host -f environments/infrastructure_devops/tools/grafana.Containerfile -t localhost/cuprum-tool-grafana:latest environments/infrastructure_devops/tools",
              update_cmd="buildah bud --network=host --build-arg TOOL_VERSION=${TOOL_VERSION} -f environments/infrastructure_devops/tools/grafana.Containerfile -t localhost/cuprum-tool-grafana:latest environments/infrastructure_devops/tools",
              uninstall_cmd="podman rmi localhost/cuprum-tool-grafana:latest",
              entrypoint="grafana-server", verify_cmd="grafana-server -v", colab_compat="unsupported",
              verif_status="verified", latest_stable="13.4.0",
              verif_notes="Live verified in Debian 13 rootless Podman via official Grafana OSS 13.4.0 .deb + .sha256."),
            t("tmux", "tmux", "Terminal Multiplexer", "Terminal multiplexer for persistent sessions and split panes.", "cuprum-infra",
              repo="https://github.com/tmux/tmux", pkg="apt:tmux",
              license_name="ISC", install_method="apt",
              install_cmd="apt-get install -y tmux", update_cmd="apt-get install -y --only-upgrade tmux", uninstall_cmd="apt-get remove -y tmux",
              entrypoint="tmux", verify_cmd="tmux -V",
              verif_status="verified", latest_stable="3.5a-3",
              verif_notes="Live verified in Debian 13 rootless Podman via APT tmux=3.5a-3 (`tmux -V` -> tmux 3.5a)."),
            t("neovim", "Neovim", "Extensible Editor", "Hyperextensible Vim-based text editor.", "cuprum-infra",
              website="https://neovim.io", repo="https://github.com/neovim/neovim",
              pkg="apt:neovim", license_name="Apache-2.0", install_method="apt",
              install_cmd="apt-get install -y neovim", update_cmd="apt-get install -y --only-upgrade neovim", uninstall_cmd="apt-get remove -y neovim",
              entrypoint="nvim", verify_cmd="nvim --version",
              verif_status="verified", latest_stable="0.10.4-8+deb13u1",
              verif_notes="Live verified in Debian 13 rootless Podman via APT neovim=0.10.4-8+deb13u1 (`nvim --version` -> NVIM v0.10.4)."),
        ],
    }

    cat_k = {
        "category_id": "documentation_data",
        "category_name": "Technical Documentation and Data Processing",
        "description": "Typesetting, document conversion, diagramming, embedded analytical databases, and data versioning.",
        "tools": [
            t("pandoc", "Pandoc", "Document Converter", "Universal markup and technical document converter.", "cuprum-docs",
              website="https://pandoc.org", repo="https://github.com/jgm/pandoc",
              pkg="apt:pandoc", license_name="GPL-2.0-or-later", install_method="apt",
              install_cmd="apt-get install -y pandoc", update_cmd="apt-get install -y --only-upgrade pandoc", uninstall_cmd="apt-get remove -y pandoc",
              entrypoint="pandoc", verify_cmd="pandoc --version",
              verif_status="verified", latest_stable="3.1.11.1+ds-2",
              verif_notes="Live verified in Debian 13 rootless Podman via APT pandoc=3.1.11.1+ds-2 (`pandoc --version` -> 3.1.11.1)."),
            t("texlive", "TeX Live", "LaTeX Typesetting", "Comprehensive TeX/LaTeX document production system.", "cuprum-docs",
              website="https://tug.org/texlive/", repo=None,
              pkg="apt:texlive-latex-recommended", license_name="LPPL / GPL / Collection", install_method="apt",
              install_cmd="apt-get install -y texlive-latex-recommended", update_cmd="apt-get install -y --only-upgrade texlive-latex-recommended", uninstall_cmd="apt-get remove -y texlive-latex-recommended",
              entrypoint="pdflatex", verify_cmd="pdflatex --version",
              verif_status="verified", latest_stable="2024.20250309-1",
              verif_notes="Live verified in Debian 13 rootless Podman via APT texlive-latex-recommended=2024.20250309-1 (`pdflatex --version` -> pdfTeX 3.141592653-2.6-1.40.26)."),
            t("typst", "Typst", "Modern Typesetting", "Fast markup-based typesetting system written in Rust.", "cuprum-docs",
              website="https://typst.app", repo="https://github.com/typst/typst",
              pkg="binary:typst/typst", license_name="Apache-2.0", install_method="binary",
              install_cmd="buildah bud --network=host -f environments/documentation/tools/typst.Containerfile -t localhost/cuprum-tool-typst:latest environments/documentation/tools",
              update_cmd="buildah bud --network=host --build-arg TOOL_VERSION=${TOOL_VERSION} -f environments/documentation/tools/typst.Containerfile -t localhost/cuprum-tool-typst:latest environments/documentation/tools",
              uninstall_cmd="podman rmi localhost/cuprum-tool-typst:latest",
              entrypoint="typst", verify_cmd="typst --version", deps=["rust_cargo"],
              verif_status="verified", latest_stable="0.15.1",
              verif_notes="Live verified in Debian 13 rootless Podman via official typst-x86_64-unknown-linux-musl.tar.xz (typst 0.15.1)."),
            t("graphviz", "Graphviz", "Graph Visualization", "Open-source graph visualization software for circuit/architecture diagrams.", "cuprum-docs",
              website="https://graphviz.org", repo="https://gitlab.com/graphviz/graphviz",
              pkg="apt:graphviz", license_name="EPL-2.0", install_method="apt",
              install_cmd="apt-get install -y graphviz", update_cmd="apt-get install -y --only-upgrade graphviz", uninstall_cmd="apt-get remove -y graphviz",
              entrypoint="dot", verify_cmd="dot -V",
              verif_status="verified", latest_stable="2.42.4-3",
              verif_notes="Live verified in Debian 13 rootless Podman via APT graphviz=2.42.4-3 (`dot -V` -> graphviz 2.42.4)."),
            t("mermaid_cli", "Mermaid CLI", "Diagram Renderer", "Command-line interface for rendering Mermaid diagrams to SVG/PNG/PDF via official OCI image.", "cuprum-docs",
              repo="https://github.com/mermaid-js/mermaid-cli", pkg="oci:ghcr.io/mermaid-js/mermaid-cli/mermaid-cli",
              license_name="MIT", install_method="oci",
              install_cmd="buildah bud --network=host -f environments/documentation/tools/mermaid_cli.Containerfile -t localhost/cuprum-tool-mermaid_cli:latest environments/documentation/tools",
              update_cmd="buildah bud --network=host -f environments/documentation/tools/mermaid_cli.Containerfile -t localhost/cuprum-tool-mermaid_cli:latest environments/documentation/tools",
              uninstall_cmd="podman rmi localhost/cuprum-tool-mermaid_cli:latest",
              entrypoint="mmdc", verify_cmd="mmdc --version", deps=[],
              verif_status="verified", latest_stable="12.0.0",
              verif_notes="Live verified in Debian 13 rootless Podman via digest-pinned ghcr.io/mermaid-js/mermaid-cli/mermaid-cli OCI image (mmdc 12.0.0); eliminates npm and Node >=22 host conflict."),
            t("libreoffice_headless", "LibreOffice Headless", "Office Document Engine", "Headless LibreOffice conversion engine for DOCX/XLSX/PPTX/PDF automation.", "cuprum-docs",
              website="https://www.libreoffice.org", repo="https://git.libreoffice.org/core",
              pkg="apt:libreoffice-nogui", license_name="MPL-2.0", install_method="apt",
              install_cmd="apt-get install -y libreoffice-nogui", update_cmd="apt-get install -y --only-upgrade libreoffice-nogui", uninstall_cmd="apt-get remove -y libreoffice-nogui",
              entrypoint="soffice --headless", verify_cmd="soffice --version",
              verif_status="verified", latest_stable="4:26.8.3.1-0+deb13u1",
              verif_notes="Live verified in Debian 13 rootless Podman via APT libreoffice-nogui=4:26.8.3.1-0+deb13u1 (`soffice --version` -> LibreOffice 26.8.3.1)."),
            t("sqlite", "SQLite", "Embedded SQL Database", "Self-contained, serverless, zero-configuration transactional SQL database engine.", "cuprum-docs",
              website="https://www.sqlite.org", repo=None,
              pkg="apt:sqlite3 libsqlite3-dev", license_name="Public Domain", install_method="apt",
              install_cmd="apt-get install -y sqlite3 libsqlite3-dev", update_cmd="apt-get install -y --only-upgrade sqlite3 libsqlite3-dev", uninstall_cmd="apt-get remove -y sqlite3 libsqlite3-dev",
              entrypoint="sqlite3", verify_cmd="sqlite3 --version", supported_modes=["local", "colab_cpu"],
              verif_status="verified", latest_stable="3.46.1-7+deb13u2",
              verif_notes="Live verified in Debian 13 rootless Podman via APT sqlite3=3.46.1-7+deb13u2 (`sqlite3 --version` -> 3.46.1)."),
            t("postgresql_client", "PostgreSQL Client", "Database Client CLI", "PostgreSQL interactive terminal (psql) and client utilities.", "cuprum-docs",
              website="https://www.postgresql.org", repo="https://git.postgresql.org/git/postgresql.git",
              pkg="apt:postgresql-client", license_name="PostgreSQL", install_method="apt",
              install_cmd="apt-get install -y postgresql-client", update_cmd="apt-get install -y --only-upgrade postgresql-client", uninstall_cmd="apt-get remove -y postgresql-client",
              entrypoint="psql", verify_cmd="psql --version",
              verif_status="verified", latest_stable="17+278+deb13u1",
              verif_notes="Live verified in Debian 13 rootless Podman via APT postgresql-client=17+278+deb13u1 (`psql --version` -> 17.12)."),
            t("duckdb", "DuckDB", "Analytical SQL Database", "In-process analytical SQL database management system.", "cuprum-docs",
              website="https://duckdb.org", repo="https://github.com/duckdb/duckdb",
              pkg="conda-forge:python-duckdb", license_name="MIT", install_method="conda",
              install_cmd="micromamba install -y -c conda-forge python-duckdb=2.0.1", update_cmd="micromamba update -y -c conda-forge python-duckdb", uninstall_cmd="micromamba remove -y python-duckdb",
              entrypoint="python3 -c 'import duckdb'", verify_cmd="python3 -c 'import duckdb; print(duckdb.__version__)'",
              deps=["python"], supported_modes=["local", "colab_cpu"],
              verif_status="verified", latest_stable="2.0.1"),
            t("dvc", "DVC", "Data Version Control", "Version control system for large datasets, simulation outputs, and ML pipelines.", "cuprum-docs",
              website="https://dvc.org", repo="https://github.com/treeverse/dvc",
              pkg="conda-forge:dvc", license_name="Apache-2.0", install_method="conda",
              install_cmd="micromamba install -y -c conda-forge dvc=3.67.1", update_cmd="micromamba update -y -c conda-forge dvc", uninstall_cmd="micromamba remove -y dvc",
              entrypoint="dvc", verify_cmd="dvc --version", deps=["python", "git"], supported_modes=["local", "colab_cpu"],
              verif_status="verified", latest_stable="3.67.1"),
        ],
    }

    categories = [cat_a, cat_b, cat_c, cat_d, cat_e, cat_f, cat_g, cat_h, cat_i, cat_j, cat_k]
    cross_refs = {
        "fpga_rtl": ["verilator", "iverilog", "openroad"],
        "infrastructure_devops": ["git"],
    }
    enrich_tools_with_schema_metadata(categories)
    return categories, cross_refs


def _parse_pkg_constraint(spec: str) -> tuple[str, str | None]:
    for op in ("==", ">=", "<=", "~=", "!="):
        if op in spec:
            name, ver = spec.split(op, 1)
            return name.strip(), f"{op}{ver.strip()}"
    if "=" in spec and not spec.startswith(("apt:", "pypi:", "conda")):
        name, ver = spec.split("=", 1)
        return name.strip(), ver.strip() or None
    return spec.strip(), None


def enrich_tools_with_schema_metadata(categories: list[dict[str, Any]]) -> None:
    measured: dict[str, Any] = {}
    if MEASURED_PATH.is_file():
        measured = json.loads(MEASURED_PATH.read_text(encoding="utf-8"))
    apt_measured: dict[str, Any] = measured.get("apt_tools", {})
    non_apt_sizes: dict[str, Any] = measured.get("non_apt_sizes", {})

    deps_yaml_tools: dict[str, Any] = {}
    if TOOL_DEPS_YAML_PATH.is_file():
        deps_yaml_tools = (yaml.safe_load(TOOL_DEPS_YAML_PATH.read_text(encoding="utf-8")) or {}).get("tools", {})

    tool_versions: dict[str, str | None] = {
        tool["tool_id"]: tool["version"].get("latest_stable")
        for cat in categories
        for tool in cat["tools"]
    }

    for cat in categories:
        cat_id = cat["category_id"]
        for tool in cat["tools"]:
            tid = tool["tool_id"]
            method = tool["container"].get("installation_method") or "apt"
            dy = deps_yaml_tools.get(tid, {})

            if tid in apt_measured:
                m = apt_measured[tid]
                tool["size"] = {
                    "download_mb": m.get("download_mb"),
                    "installed_mb": m.get("installed_mb"),
                    "container_image_mb": m.get("container_image_mb"),
                    "dependency_overhead_mb": m.get("dependency_overhead_mb"),
                    "estimate_confidence": "high",
                    "measurement_source": "debian-trixie-python3-apt",
                }
            elif tid in non_apt_sizes:
                m = non_apt_sizes[tid]
                tool["size"] = {
                    "download_mb": m.get("download_mb"),
                    "installed_mb": m.get("installed_mb"),
                    "container_image_mb": m.get("container_image_mb"),
                    "dependency_overhead_mb": m.get("dependency_overhead_mb"),
                    "estimate_confidence": m.get("estimate_confidence", "medium"),
                    "measurement_source": m.get("measurement_source"),
                }
            else:
                tool["size"]["measurement_source"] = (
                    "blocked-unmeasured" if tid in BLOCKED_TOOLS else "unmeasured"
                )

            cat_img = tool["container"]["category_image"]
            folder = CATEGORY_ENV_FOLDERS.get(cat_img, "documentation")
            per_tool_cf = ROOT_DIR / "environments" / folder / "tools" / f"{tid}.Containerfile"
            cat_cf = ROOT_DIR / "environments" / folder / "Containerfile"
            prop = tool.get("proprietary_restrictions", {})
            non_redist = bool(prop.get("is_proprietary") and not prop.get("redistribution_allowed", True))
            if non_redist or tid in BLOCKED_TOOLS or not tool["installation"].get("install_command"):
                pod_buildable = False
                image_ref = None
                cf_rel = str(per_tool_cf.relative_to(ROOT_DIR)).replace("\\", "/") if per_tool_cf.is_file() else None
            elif per_tool_cf.is_file():
                pod_buildable = True
                image_ref = f"localhost/cuprum-tool-{tid.replace('_', '-')}:latest"
                cf_rel = str(per_tool_cf.relative_to(ROOT_DIR)).replace("\\", "/")
            else:
                pod_buildable = True
                image_ref = f"localhost/{cat_img}:latest"
                cf_rel = str(cat_cf.relative_to(ROOT_DIR)).replace("\\", "/") if cat_cf.is_file() else None

            runtime_reqs: list[dict[str, Any]] = []
            preqs = tool.get("platform_requirements") or {}
            base_image = tool["container"].get("base_image") or preqs.get("container_base_image") or BASE_DEBIAN
            base_distro = preqs.get("container_base_distro") or "debian"
            base_ver = base_image.split(":", 1)[1] if ":" in base_image else "latest"
            runtime_reqs.append({
                "name": base_distro,
                "kind": "oci_base",
                "version_constraint": base_image,
                "resolved_version": base_ver.split("@", 1)[0],
                "required": True,
            })

            for dep_tid in tool.get("dependencies", []):
                runtime_reqs.append({
                    "name": dep_tid,
                    "kind": "tool",
                    "version_constraint": None,
                    "resolved_version": tool_versions.get(dep_tid),
                    "required": True,
                })

            apt_pins: list[dict[str, Any]] = []
            apt_pkg_versions = (apt_measured.get(tid) or {}).get("packages", {})
            raw_apt_list = list(dy.get("apt_packages") or [])
            if not raw_apt_list and apt_pkg_versions:
                raw_apt_list = list(apt_pkg_versions.keys())
            for ap in raw_apt_list:
                rver = apt_pkg_versions.get(ap)
                apt_pins.append({"name": ap, "version": rver})
                runtime_reqs.append({
                    "name": ap,
                    "kind": "apt",
                    "version_constraint": f"={rver}" if rver and rver != "NONE" else None,
                    "resolved_version": rver if rver and rver != "NONE" else None,
                    "required": True,
                })
            for pname, pver in apt_pkg_versions.items():
                if pname not in raw_apt_list:
                    rver = pver if pver and pver != "NONE" else None
                    apt_pins.append({"name": pname, "version": rver})
                    runtime_reqs.append({
                        "name": pname,
                        "kind": "apt",
                        "version_constraint": f"={rver}" if rver else None,
                        "resolved_version": rver,
                        "required": True,
                    })

            venv_spec = None
            if method == "venv":
                venv_name = f"{cat_id}-{tid}"
                pkg_src = tool["sources"].get("package_source") or ""
                pip_pins: list[dict[str, Any]] = []
                m_pip = re.search(r"\(([^)]+)\)", pkg_src)
                if m_pip:
                    for part in m_pip.group(1).split(","):
                        pname, pcon = _parse_pkg_constraint(part.strip())
                        rver = tool["version"].get("latest_stable")
                        pip_pins.append({"name": pname, "version": rver})
                        runtime_reqs.append({
                            "name": pname,
                            "kind": "pip",
                            "version_constraint": pcon or (f"=={rver}" if rver else None),
                            "resolved_version": rver,
                            "required": True,
                        })
                if not pip_pins:
                    rver = tool["version"].get("latest_stable")
                    pip_pins.append({"name": tid.replace("_", "-"), "version": rver})
                    runtime_reqs.append({
                        "name": tid.replace("_", "-"),
                        "kind": "pip",
                        "version_constraint": f"=={rver}" if rver else None,
                        "resolved_version": rver,
                        "required": True,
                    })
                venv_spec = {
                    "venv_name": venv_name,
                    "venv_path": f"/opt/cuprum/venvs/{venv_name}",
                    "packages": pip_pins,
                }

            conda_pins: list[dict[str, Any]] = []
            for cp in list(dy.get("conda_packages") or []):
                cname, ccon = _parse_pkg_constraint(str(cp))
                rver = ccon or tool["version"].get("latest_stable")
                conda_pins.append({"name": cname, "version": rver})
                runtime_reqs.append({
                    "name": cname,
                    "kind": "conda",
                    "version_constraint": ccon,
                    "resolved_version": rver,
                    "required": True,
                })

            sys_libs = list(dict.fromkeys(list(tool.get("system_libraries") or []) + list(dy.get("system_libraries") or [])))
            for sl in sys_libs:
                runtime_reqs.append({
                    "name": sl,
                    "kind": "system_lib",
                    "version_constraint": None,
                    "resolved_version": "debian-13",
                    "required": True,
                })

            for cap in preqs.get("required_kernel_capabilities", []):
                runtime_reqs.append({
                    "name": cap,
                    "kind": "kernel_cap",
                    "version_constraint": None,
                    "resolved_version": "host-kernel",
                    "required": True,
                })

            isolation = (
                "external_manual"
                if non_redist
                else (
                    "venv_in_pod"
                    if method == "venv"
                    else ("per_tool_pod" if per_tool_cf.is_file() else "category_pod")
                )
            )
            arches = tool["hardware_requirements"].get("architecture", ["amd64"])
            preconditions = [
                f"os=linux ({preqs.get('required_libc', 'glibc')})",
                f"arch={','.join(arches)}",
                "runtime=rootless-podman+buildah",
            ]
            if tool["container"].get("gui_required"):
                preconditions.append("gui=X11/Wayland socket or headless offscreen/Xvfb")
            if tool["hardware_requirements"].get("gpu_required"):
                preconditions.append(
                    f"gpu={tool['hardware_requirements'].get('gpu_backend') or 'required'}"
                )
            if tool["container"].get("hardware_access"):
                preconditions.append(
                    f"device_access={','.join(tool['container']['hardware_access'])} (explicit grant)"
                )
            if non_redist:
                preconditions.append("license=proprietary_no_redistribution (manual host install)")
            if tool.get("editions"):
                preconditions.append("edition_selection_required")

            blocked_reason = BLOCKED_TOOLS.get(tid)
            install_conditions = {
                "method": method,
                "isolation_strategy": isolation,
                "preconditions": preconditions,
                "requires_confirmation": True,
                "blocked_reason": blocked_reason,
            }

            pod_core = {
                "tool_id": tid,
                "pod_buildable": pod_buildable,
                "image_ref": image_ref,
                "containerfile_path": cf_rel,
                "base_image": base_image if pod_buildable else None,
                "apt_packages": apt_pins,
                "venv_spec": venv_spec,
                "conda_packages": conda_pins,
                "runtime_requirements": runtime_reqs,
                "installation_conditions": install_conditions,
                "security_profile": {
                    "rootless": True,
                    "cap_drop_all": True,
                    "no_new_privileges": True,
                    "network_mode": "none",
                    "privileged": bool(tool["container"].get("privileged", False)),
                },
            }
            pod_sha = hashlib.sha256(
                json.dumps(pod_core, sort_keys=True, separators=(",", ":")).encode("utf-8")
            ).hexdigest()

            tool["runtime_requirements"] = runtime_reqs
            tool["installation_conditions"] = install_conditions
            tool["pod_spec"] = {
                "pod_buildable": pod_core["pod_buildable"],
                "image_ref": pod_core["image_ref"],
                "containerfile_path": pod_core["containerfile_path"],
                "base_image": pod_core["base_image"],
                "apt_packages": apt_pins,
                "venv_spec": venv_spec,
                "conda_packages": conda_pins,
                "security_profile": pod_core["security_profile"],
                "pod_spec_sha256": pod_sha,
            }


def main() -> None:
    DATA_DIR.mkdir(parents=True, exist_ok=True)
    categories, cross_refs = build_categories()

    tools_manifest = {
        "$schema": "../schema/tool-registry.schema.json",
        "registry_name": "Cuprum Electronics Tool Registry",
        "registry_version": "1.0.0",
        "last_updated": TIMESTAMP,
        "excluded_externally_managed": ["ANSYS", "COMSOL"],
        "categories": categories,
    }

    categories_index = {
        "registry_version": "1.0.0",
        "last_updated": TIMESTAMP,
        "categories": [],
    }
    dependencies_map: dict[str, Any] = {}
    compatibility_map: dict[str, Any] = {}
    verification_map: dict[str, Any] = {}

    for cat in categories:
        cat_id = cat["category_id"]
        tool_ids = [tool["tool_id"] for tool in cat["tools"]]
        for xref in cross_refs.get(cat_id, []):
            if xref not in tool_ids:
                tool_ids.append(xref)

        categories_index["categories"].append({
            "category_id": cat_id,
            "category_name": cat["category_name"],
            "description": cat["description"],
            "container_image": cat["tools"][0]["container"]["category_image"],
            "tool_ids": tool_ids,
        })

        for tool in cat["tools"]:
            tid = tool["tool_id"]
            dependencies_map[tid] = {
                "tool_dependencies": tool["dependencies"],
                "system_libraries": tool["system_libraries"],
                "installation_method": tool["container"]["installation_method"],
            }
            compatibility_map[tid] = {
                "category_id": cat_id,
                "supported_modes": tool["execution"]["supported_modes"],
                "colab_compatibility": tool["execution"]["colab_compatibility"],
                "gui_required": tool["container"]["gui_required"],
                "hardware_access": tool["container"]["hardware_access"],
                "gpu_required": tool["hardware_requirements"]["gpu_required"],
                "architecture": tool["hardware_requirements"]["architecture"],
            }
            verification_map[tid] = {
                "status": tool["verification"]["status"],
                "last_checked": tool["verification"]["last_checked"],
                "official_website": tool["sources"]["official_website"],
                "repository": tool["sources"]["repository"],
                "is_official_upstream": tool["sources"]["is_official_upstream"],
                "license": tool["license"],
                "is_proprietary": tool["proprietary_restrictions"]["is_proprietary"],
                "notes": tool["verification"]["notes"],
            }

    (DATA_DIR / "electronics-tools.json").write_text(json.dumps(tools_manifest, indent=2) + "\n", encoding="utf-8")
    (DATA_DIR / "categories.json").write_text(json.dumps(categories_index, indent=2) + "\n", encoding="utf-8")
    (DATA_DIR / "dependencies.json").write_text(
        json.dumps({"registry_version": "1.0.0", "last_updated": TIMESTAMP, "dependencies": dependencies_map}, indent=2) + "\n",
        encoding="utf-8",
    )
    (DATA_DIR / "compatibility.json").write_text(
        json.dumps(
            {
                "registry_version": "1.0.0",
                "last_updated": TIMESTAMP,
                "excluded_externally_managed": ["ANSYS", "COMSOL"],
                "tools": compatibility_map,
            },
            indent=2,
        ) + "\n",
        encoding="utf-8",
    )
    (DATA_DIR / "source-verification.json").write_text(
        json.dumps({"registry_version": "1.0.0", "last_updated": TIMESTAMP, "records": verification_map}, indent=2) + "\n",
        encoding="utf-8",
    )


if __name__ == "__main__":
    main()
