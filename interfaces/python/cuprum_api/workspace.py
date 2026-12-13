"""Dynamic workspace discovery and validation anchored by CUPRUM_HOME or Git root."""

from __future__ import annotations

import os
import subprocess
from dataclasses import dataclass
from pathlib import Path

REQUIRED_WORKSPACE_FILES = (
    "registry/data/electronics-tools.json",
    "registry/schema/tool-registry.schema.json",
    "core/rust/Cargo.toml",
)


class WorkspaceNotFoundError(FileNotFoundError):
    """Raised when no existing Cuprum repository can be located."""


class WorkspaceValidationError(RuntimeError):
    """Raised when a located workspace is missing required Cuprum manifests/crates."""


@dataclass(slots=True)
class CuprumWorkspace:
    root: Path
    source: str  # "CUPRUM_HOME" | "git_root" | "explicit"

    def resolve(self, relative_path: str | Path) -> Path:
        rel = Path(relative_path)
        if rel.is_absolute():
            return rel.resolve()
        candidate = (self.root / rel).resolve()
        try:
            candidate.relative_to(self.root.resolve())
        except ValueError as exc:
            raise WorkspaceValidationError(
                f"Path `{relative_path}` escapes Cuprum workspace `{self.root}`."
            ) from exc
        return candidate

    def validate(self) -> None:
        missing = [rel for rel in REQUIRED_WORKSPACE_FILES if not (self.root / rel).exists()]
        if missing:
            raise WorkspaceValidationError(
                f"Cuprum workspace at `{self.root}` is incomplete; missing required files: {missing}"
            )


def _git_toplevel(start_dir: Path) -> Path | None:
    try:
        proc = subprocess.run(
            ["git", "-C", str(start_dir), "rev-parse", "--show-toplevel"],
            capture_output=True,
            text=True,
            timeout=5,
            check=False,
        )
        if proc.returncode == 0:
            candidate = Path(proc.stdout.strip())
            if candidate.exists():
                return candidate.resolve()
    except OSError:
        pass
    return None


def _walk_up_for_repo(start_dir: Path) -> Path | None:
    current = start_dir.resolve()
    for parent in (current, *current.parents):
        if (parent / ".git").exists() and (parent / "core" / "rust" / "Cargo.toml").exists():
            return parent
    return None


def discover_workspace(
    *,
    explicit_root: str | Path | None = None,
    start_dir: str | Path | None = None,
    validate_files: bool = True,
) -> CuprumWorkspace:
    """Locates the existing Cuprum repository without creating an empty directory."""
    if explicit_root is not None:
        root = Path(explicit_root).expanduser().resolve()
        if not root.exists():
            raise WorkspaceNotFoundError(
                f"Configured Cuprum workspace `{root}` does not exist. "
                "Verify the drive/mount is available or set CUPRUM_HOME."
            )
        ws = CuprumWorkspace(root=root, source="explicit")
    elif env_home := os.environ.get("CUPRUM_HOME"):
        root = Path(env_home).expanduser().resolve()
        if not root.exists():
            raise WorkspaceNotFoundError(
                f"CUPRUM_HOME points to missing directory `{root}`. "
                "Do not auto-create an empty workspace; restore or update CUPRUM_HOME."
            )
        ws = CuprumWorkspace(root=root, source="CUPRUM_HOME")
    else:
        probe_dir = Path(start_dir).resolve() if start_dir else Path.cwd().resolve()
        git_root = _git_toplevel(probe_dir) or _walk_up_for_repo(probe_dir)
        if git_root is None:
            raise WorkspaceNotFoundError(
                f"Could not locate a Cuprum Git repository from `{probe_dir}`. "
                "Set CUPRUM_HOME to your repository path."
            )
        ws = CuprumWorkspace(root=git_root, source="git_root")

    if validate_files:
        ws.validate()
    return ws
