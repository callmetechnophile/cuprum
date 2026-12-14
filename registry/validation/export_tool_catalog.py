"""Build-time exporter generating canonical multi-category registry/catalog/* and registry/reports/*."""

from __future__ import annotations

import json
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

from jsonschema import Draft202012Validator

ROOT = Path(__file__).resolve().parents[1]


def _classify_adapter(repo_url: str | None, package_source: str | None) -> tuple[str, str, str | None]:
    if repo_url:
        lower = repo_url.lower()
        if lower.startswith("https://github.com/"):
            return "git", "github_releases", f"{repo_url.rstrip('/')}/releases"
        if "gitlab" in lower:
            return "git", "gitlab_releases", f"{repo_url.rstrip('/')}/-/releases"
        if "hg." in lower or "mercurial" in lower:
            return "vendor", "vendor_metadata", repo_url
        return "git", "git_tags", repo_url
    if package_source:
        if package_source.startswith("pypi:"):
            primary_pkg = package_source.split(":", 1)[1].strip().split()[0]
            return "package", "package_metadata", f"https://pypi.org/project/{primary_pkg}/"
        if package_source.startswith("apt:") or package_source.startswith("conda"):
            return "package", "package_metadata", None
        if package_source.startswith("https://") or package_source.startswith("http://"):
            return "vendor", "vendor_metadata", package_source
        return "package", "vendor_metadata", None
    return "unknown", "manual_validation", None


def export_catalog() -> dict[str, Any]:
    tools_raw = json.loads((ROOT / "data" / "electronics-tools.json").read_text(encoding="utf-8"))
    cats_raw = json.loads((ROOT / "data" / "categories.json").read_text(encoding="utf-8"))
    tool_schema = json.loads((ROOT / "schema" / "tool.schema.json").read_text(encoding="utf-8"))
    validator = Draft202012Validator(tool_schema)

    # Multi-category lookup preserving all associations from categories.json
    cat_map: dict[str, list[str]] = {}
    for cat in cats_raw.get("categories", []):
        cid = cat["category_id"]
        for tid in cat.get("tool_ids", []):
            cat_map.setdefault(tid, [])
            if cid not in cat_map[tid]:
                cat_map[tid].append(cid)

    catalog_tools: list[dict[str, Any]] = []
    repositories_index: dict[str, Any] = {}
    dependencies_index: dict[str, Any] = {}
    source_verification_rows: dict[str, Any] = {}
    compat_rows: dict[str, Any] = {}

    status_counts = {
        "verified": 0,
        "partially_verified": 0,
        "requires_validation": 0,
        "unsupported": 0,
        "deprecated": 0,
        "pending": 0,
    }
    no_release_source_tools: list[str] = []

    for cat in tools_raw.get("categories", []):
        primary_cid = cat["category_id"]
        for t in cat.get("tools", []):
            tid = t["tool_id"]
            cats = list(cat_map.get(tid, []))
            if primary_cid not in cats:
                cats.insert(0, primary_cid)

            repo_url = t["sources"].get("repository")
            pkg_src = t["sources"].get("package_source")
            src_type, discovery_adapter, release_url = _classify_adapter(repo_url, pkg_src)
            if not release_url:
                no_release_source_tools.append(tid)

            vstatus = t["verification"].get("status", "requires_validation")
            status_counts[vstatus] = status_counts.get(vstatus, 0) + 1

            pkg_raw = pkg_src.split(":", 1)[1].strip() if pkg_src and ":" in pkg_src else pkg_src
            pkg_name = pkg_raw.split()[0] if pkg_raw else pkg_raw
            method = t["container"].get("installation_method")
            req_os = t["hardware_requirements"].get("required_os", [])
            deb_versions = ["debian-13-trixie"] if "linux" in req_os or not req_os else []

            record = {
                "id": tid,
                "name": t["name"],
                "categories": cats,
                "description": t["purpose"],
                "source": {
                    "type": src_type,
                    "repository": repo_url,
                    "release_url": release_url,
                    "official_source_verified": bool(t["sources"].get("is_official_upstream"))
                    and vstatus == "verified",
                    "verification_status": vstatus,
                    "package_source": pkg_src,
                },
                "version": {
                    "installed_version": None,
                    "latest_available_version": t["version"].get("latest_stable"),
                    "last_checked_at": t["verification"].get("last_checked"),
                    "last_successful_check_at": None,
                    "update_available": False,
                },
                "installation": {
                    "method": method,
                    "package_name": pkg_name,
                    "container_image": f"localhost/{t['container']['category_image']}",
                    "container_tag": "latest",
                    "container_digest": None,
                    "install_command": t["installation"].get("install_command"),
                    "update_command": t["installation"].get("update_command"),
                    "uninstall_command": t["installation"].get("uninstall_command"),
                },
                "compatibility": {
                    "debian_versions": deb_versions,
                    "architectures": t["hardware_requirements"].get("architecture", ["amd64"]),
                    "gui_required": bool(t["container"].get("gui_required", False)),
                    "gpu_required": bool(t["hardware_requirements"].get("gpu_required", False)),
                    "hardware_access_required": bool(t["container"].get("hardware_access", [])),
                },
                "license": t.get("license"),
                "dependencies": t.get("dependencies", []),
                "system_libraries": t.get("system_libraries", []),
                "official_website": t["sources"].get("official_website"),
                "documentation": t["sources"].get("documentation"),
                "verification_status": vstatus,
                "proprietary_restrictions": t.get(
                    "proprietary_restrictions",
                    {"is_proprietary": False, "redistribution_allowed": True},
                ),
                "verification_command": t["execution"].get("verification_command"),
                "editions": t.get("editions", []),
            }
            errors = list(validator.iter_errors(record))
            if errors:
                raise ValueError(f"Schema validation error for {tid}: {errors[0].message}")

            catalog_tools.append(record)
            repositories_index[tid] = {
                "id": tid,
                "discovery_adapter": discovery_adapter,
                "repository": repo_url,
                "release_url": release_url,
                "package_source": pkg_src,
                "official_website": t["sources"].get("official_website"),
                "prerelease_allowed": False,
            }
            dependencies_index[tid] = {
                "tool_dependencies": t.get("dependencies", []),
                "system_libraries": t.get("system_libraries", []),
                "installation_method": method,
            }
            source_verification_rows[tid] = {
                "id": tid,
                "verification_status": vstatus,
                "repository": repo_url,
                "package_source": pkg_src,
                "discovery_adapter": discovery_adapter,
                "notes": t["verification"].get("notes"),
            }
            compat_rows[tid] = {
                "id": tid,
                "categories": cats,
                "debian_versions": deb_versions,
                "architectures": record["compatibility"]["architectures"],
                "gui_required": record["compatibility"]["gui_required"],
                "gpu_required": record["compatibility"]["gpu_required"],
                "hardware_access_required": record["compatibility"]["hardware_access_required"],
                "colab_compatibility": t["execution"].get("colab_compatibility", "requires_validation"),
            }

    now = datetime.now(timezone.utc).isoformat()
    (ROOT / "catalog").mkdir(parents=True, exist_ok=True)
    (ROOT / "reports").mkdir(parents=True, exist_ok=True)

    (ROOT / "catalog" / "tools.json").write_text(
        json.dumps(
            {
                "catalog_version": "1.0.0",
                "generated_at": now,
                "excluded_externally_managed": ["ANSYS", "COMSOL"],
                "total_tools": len(catalog_tools),
                "tools": catalog_tools,
            },
            indent=2,
        )
        + "\n",
        encoding="utf-8",
    )
    (ROOT / "catalog" / "categories.json").write_text(
        json.dumps(cats_raw, indent=2) + "\n",
        encoding="utf-8",
    )
    (ROOT / "catalog" / "repositories.json").write_text(
        json.dumps({"generated_at": now, "repositories": repositories_index}, indent=2) + "\n",
        encoding="utf-8",
    )
    (ROOT / "catalog" / "dependencies.json").write_text(
        json.dumps({"generated_at": now, "dependencies": dependencies_index}, indent=2) + "\n",
        encoding="utf-8",
    )
    (ROOT / "reports" / "source-verification.json").write_text(
        json.dumps(
            {
                "generated_at": now,
                "total_tools": len(catalog_tools),
                "counts": status_counts,
                "missing_reliable_release_metadata_count": len(no_release_source_tools),
                "missing_reliable_release_metadata": no_release_source_tools,
                "tools": source_verification_rows,
            },
            indent=2,
        )
        + "\n",
        encoding="utf-8",
    )
    (ROOT / "reports" / "compatibility-report.json").write_text(
        json.dumps(
            {
                "generated_at": now,
                "total_tools": len(catalog_tools),
                "excluded_externally_managed": ["ANSYS", "COMSOL"],
                "compatibility": compat_rows,
            },
            indent=2,
        )
        + "\n",
        encoding="utf-8",
    )
    return {
        "total_tools": len(catalog_tools),
        "status_counts": status_counts,
        "no_release_source_count": len(no_release_source_tools),
    }


if __name__ == "__main__":
    print(json.dumps(export_catalog(), indent=2))
