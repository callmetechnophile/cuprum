"""Isolated Google Colab adapter contract (expanded with official CLI in Phase 5)."""

from __future__ import annotations

import shutil
from dataclasses import dataclass
from typing import Any


@dataclass(slots=True)
class ColabDiscoveryResult:
    cli_available: bool
    authenticated: bool
    cpu_available: bool
    gpu_available: bool
    tpu_available: bool
    note: str


class ColabAdapter:
    """Isolated Python interface for Google Colab runtime discovery and bootstrap."""

    def discover_capabilities(self) -> ColabDiscoveryResult:
        cli_path = shutil.which("colab")
        if cli_path is None:
            return ColabDiscoveryResult(
                cli_available=False,
                authenticated=False,
                cpu_available=False,
                gpu_available=False,
                tpu_available=False,
                note="Official Google Colab CLI not found on PATH; runtime unverified.",
            )
        return ColabDiscoveryResult(
            cli_available=True,
            authenticated=False,
            cpu_available=False,
            gpu_available=False,
            tpu_available=False,
            note="Colab CLI detected; live runtime capabilities require authenticated probe.",
        )

    def validate_transfer_manifest(self, files: list[dict[str, Any]], user_authorized: bool) -> dict[str, Any]:
        if not user_authorized:
            raise PermissionError("User authorization is required before uploading files to Google Colab.")
        total_bytes = sum(int(f.get("size_bytes", 0)) for f in files)
        return {"authorized": True, "file_count": len(files), "total_bytes": total_bytes}
