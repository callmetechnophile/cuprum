"""Podman & Buildah runtime adapter configured for D:\\Electronics storage."""

from __future__ import annotations

import shutil
import subprocess
from dataclasses import dataclass
from pathlib import Path


@dataclass(slots=True)
class PodmanCheckResult:
    podman_available: bool
    buildah_available: bool
    podman_version: str | None
    buildah_version: str | None


def probe_podman_and_buildah() -> PodmanCheckResult:
    podman_bin = shutil.which("podman")
    buildah_bin = shutil.which("buildah")
    podman_ver = None
    buildah_ver = None

    if podman_bin:
        proc = subprocess.run([podman_bin, "--version"], capture_output=True, text=True, check=False)
        if proc.returncode == 0:
            podman_ver = proc.stdout.strip()
    if buildah_bin:
        proc = subprocess.run([buildah_bin, "--version"], capture_output=True, text=True, check=False)
        if proc.returncode == 0:
            buildah_ver = proc.stdout.strip()

    return PodmanCheckResult(
        podman_available=podman_ver is not None,
        buildah_available=buildah_ver is not None,
        podman_version=podman_ver,
        buildah_version=buildah_ver,
    )


def build_storage_conf(electronics_wsl_root: str = "/mnt/d/Electronics") -> str:
    template = (Path(__file__).resolve().parent / "storage.conf.template").read_text(encoding="utf-8")
    return template.replace("/mnt/d/Electronics", electronics_wsl_root.rstrip("/"))


def format_buildah_command(category_image: str, containerfile: Path, context_dir: Path) -> list[str]:
    return [
        "buildah",
        "bud",
        "-f",
        str(containerfile),
        "-t",
        f"localhost/{category_image}:latest",
        str(context_dir),
    ]
