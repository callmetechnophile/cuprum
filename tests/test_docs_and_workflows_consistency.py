from __future__ import annotations

import re
import tomllib
from pathlib import Path

import yaml

REPO_ROOT = Path(__file__).resolve().parent.parent
WORKFLOWS_DIR = REPO_ROOT / ".github" / "workflows"
SHA40_RE = re.compile(r"^[0-9a-f]{40}$")


def test_readme_workspace_crate_count_matches_cargo_toml() -> None:
    cargo_toml = tomllib.loads((REPO_ROOT / "core" / "rust" / "Cargo.toml").read_text(encoding="utf-8"))
    members = cargo_toml["workspace"]["members"]
    expected_count = len(members)
    readme = (REPO_ROOT / "README.md").read_text(encoding="utf-8")

    assert f"{expected_count}-Crate Rust Workspace" in readme
    assert f"{expected_count}-crate Rust workspace" in readme
    for member in members:
        crate_name = member.split("/")[-1]
        assert f"`{crate_name}`" in readme, f"README.md missing workspace crate `{crate_name}`"


def test_readme_does_not_claim_unverified_opensuse_support() -> None:
    readme = (REPO_ROOT / "README.md").read_text(encoding="utf-8")
    assert "openSUSE" not in readme
    assert "zypper" not in readme


def test_all_github_workflow_actions_are_commit_sha_pinned() -> None:
    workflow_files = sorted(WORKFLOWS_DIR.glob("*.yml"))
    assert workflow_files, "No workflow files found"

    for wf_path in workflow_files:
        doc = yaml.safe_load(wf_path.read_text(encoding="utf-8"))
        jobs = doc.get("jobs", {})
        for job_id, job in jobs.items():
            for idx, step in enumerate(job.get("steps", [])):
                uses = step.get("uses")
                if not uses or uses.startswith("./"):
                    continue
                if "@" not in uses:
                    raise AssertionError(f"{wf_path.name}:{job_id}[{idx}] uses={uses!r} missing @ref")
                _action, ref = uses.rsplit("@", 1)
                assert SHA40_RE.match(ref), (
                    f"{wf_path.name}:{job_id}[{idx}] action {uses!r} must be pinned to a 40-char commit SHA"
                )


def test_release_workflow_permissions_are_least_privilege() -> None:
    release_doc = yaml.safe_load((WORKFLOWS_DIR / "release.yml").read_text(encoding="utf-8"))
    assert release_doc.get("permissions") == {"contents": "read"}

    jobs = release_doc["jobs"]
    for job_id, job in jobs.items():
        if job_id == "package-and-publish":
            assert job.get("permissions") == {
                "contents": "write",
                "id-token": "write",
                "attestations": "write",
            }
        else:
            assert "permissions" not in job or job["permissions"] == {"contents": "read"}


def test_dependabot_and_codeql_workflows_exist() -> None:
    dependabot_path = REPO_ROOT / ".github" / "dependabot.yml"
    codeql_path = WORKFLOWS_DIR / "codeql.yml"
    assert dependabot_path.is_file()
    assert codeql_path.is_file()

    dependabot = yaml.safe_load(dependabot_path.read_text(encoding="utf-8"))
    ecosystems = {entry["package-ecosystem"] for entry in dependabot.get("updates", [])}
    assert {"cargo", "pip", "github-actions"} <= ecosystems


def test_ci_rustup_installs_pinned_toolchain_instead_of_stable() -> None:
    ci_text = (WORKFLOWS_DIR / "ci.yml").read_text(encoding="utf-8")
    assert "--default-toolchain stable" not in ci_text
    assert "--default-toolchain 1.100.1" in ci_text
