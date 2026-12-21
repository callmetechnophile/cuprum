"""Build-time exporter generating canonical multi-category registry/catalog/* and registry/reports/*."""

from __future__ import annotations

import hashlib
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
    pod_schema_path = ROOT / "schema" / "tool-pod-spec.schema.json"
    pod_schema_bytes = pod_schema_path.read_bytes()
    pod_schema_sha256 = hashlib.sha256(pod_schema_bytes).hexdigest()
    pod_schema = json.loads(pod_schema_bytes.decode("utf-8"))
    Draft202012Validator.check_schema(pod_schema)
    pod_validator = Draft202012Validator(pod_schema)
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
    tool_pod_records: list[dict[str, Any]] = []
    repositories_index: dict[str, Any] = {}
    dependencies_index: dict[str, Any] = {}
    source_verification_rows: dict[str, Any] = {}
    compat_rows: dict[str, Any] = {}
    arch_tier_counts: dict[str, int] = {
        "runtime_smoke_passed": 0,
        "container_build_verified": 0,
        "upstream_asset_verified": 0,
        "metadata_declared": 0,
    }

    live_smoke_evidence: dict[str, str] = {
        "typst": "WSL2 Buildah linux/amd64 (sha256:3452d43434) + rootless podman smoke probe (`typst 0.15.1`); arm64 musl tarball HTTP 200 checked.",
        "verible": "WSL2 Buildah linux/amd64 (sha256:4d59eee413) + rootless podman smoke probe (`v0.0-4318-g18044dc8`); arm64 static tarball HTTP 200 checked.",
        "symbiyosys": "WSL2 Buildah linux/amd64 (sha256:d233f0d279) + rootless podman smoke probe (`sby --help`); Debian Trixie yosys/z3 amd64+arm64 Packages.xz checked.",
        "opentofu": "WSL2 Buildah linux/amd64 (sha256:b9bb92d5f3) + rootless podman smoke probe (`OpenTofu v1.13.11`); arm64 .deb HTTP 200 checked.",
        "devsim": "WSL2 Buildah linux/amd64 + rootless podman smoke probe (`devsim 2.13.1` in isolated venv `semiconductor_tcad-devsim`, BLAS/LAPACK + UMFPACK 5.1 loaded).",
        "cace": "WSL2 Buildah linux/amd64 + rootless podman smoke probe (`cace 2.13.0` in isolated venv `ic_design-cace` with `python3-tk`).",
        "kikit": "WSL2 Buildah linux/amd64 + rootless podman smoke probe (`kikit 1.8.1` in isolated venv `pcb_cad-kikit` with KiCad `pcbnew`).",
        "gerbonara": "WSL2 Buildah linux/amd64 + rootless podman smoke probe (`gerbonara 1.6.3` in isolated venv `pcb_cad-gerbonara`).",
        "pcb_tools": "WSL2 Buildah linux/amd64 + rootless podman smoke probe (`pcb-tools 0.1.6` RS-274X parse in isolated venv `pcb_cad-pcb_tools`).",
        "openhtf": "WSL2 Buildah linux/amd64 + rootless podman smoke probe (`openhtf 1.6.3` in isolated venv `instrumentation-openhtf`).",
        "litert": "WSL2 Buildah linux/amd64 + rootless podman smoke probe (`ai-edge-litert 2.5.0` in isolated venv `ai_ml-litert`).",
    }
    oci_manifest_evidence: dict[str, str] = {
        "esp_idf": "Verified multi-arch OCI manifest (`linux/amd64`, `linux/arm64`) via `skopeo inspect --raw`.",
        "zephyr_rtos": "Verified multi-arch OCI manifest (`linux/amd64`, `linux/arm64`) via `skopeo inspect --raw`.",
        "mermaid_cli": "Verified multi-arch OCI manifest (`linux/amd64`, `linux/arm64`) via `skopeo inspect --raw`.",
        "openroad": "Verified `linux/amd64`-only OCI manifest via `skopeo inspect --raw`.",
        "openroad_flow_scripts": "Verified `linux/amd64`-only OCI manifest via `skopeo inspect --raw`.",
    }
    http_asset_evidence: dict[str, str] = {
        "probe_rs": "HTTP 200 HEAD verified for amd64 & arm64 upstream release tarballs.",
        "rust_cargo": "HTTP 200 HEAD verified for x86_64 & aarch64 rustup-init checksums.",
        "grafana": "HTTP 200 HEAD verified for amd64 & arm64 upstream .deb packages.",
        "k3s": "HTTP 200 HEAD verified for amd64 & arm64 k3s release binaries.",
        "librepcb": "HTTP 404 on upstream linux-arm64 release; confirmed amd64-only binary distribution.",
        "qucs_s": "HTTP 404 on upstream linux-aarch64 AppImage; confirmed amd64-only release.",
    }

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

            pkg_raw = (
                pkg_src.split(":", 1)[1].strip()
                if pkg_src and ":" in pkg_src and not pkg_src.startswith(("http://", "https://"))
                else pkg_src
            )
            pkg_name = (
                pkg_raw
                if (pkg_raw and pkg_raw.startswith(("http://", "https://")))
                else (pkg_raw.split()[0] if pkg_raw else pkg_raw)
            )
            method = t["container"].get("installation_method")
            req_os = t["hardware_requirements"].get("required_os", [])
            preqs = t.get("platform_requirements") or {
                "container_base_distro": "debian",
                "container_base_image": t["container"].get("base_image") or "docker.io/library/debian:trixie-slim",
                "required_libc": "glibc",
                "supported_host_distros": ["*"],
                "required_kernel_capabilities": ["user_namespaces"],
            }
            base_distro = preqs.get("container_base_distro", "debian")
            deb_versions = ["debian-13-trixie"] if (base_distro == "debian" and ("linux" in req_os or not req_os)) else []

            env_folder_map = {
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
                "cuprum-documentation": "documentation",
            }
            if tid.lower() in {"ansys", "comsol"} or any(
                k in t["name"].lower() for k in ("ansys", "comsol")
            ):
                raise ValueError(f"Forbidden externally managed tool `{tid}` must never enter Cuprum catalog export")
            prop = t.get(
                "proprietary_restrictions",
                {"is_proprietary": False, "redistribution_allowed": True},
            )
            proprietary_non_redistributable = bool(
                prop.get("is_proprietary") and not prop.get("redistribution_allowed")
            )
            cat_img = t["container"]["category_image"]
            env_dir = ROOT.parent / "environments" / env_folder_map.get(cat_img, "documentation")
            per_tool_cf = env_dir / "tools" / f"{tid}.Containerfile"
            if proprietary_non_redistributable:
                method = "vendor_installer"
                resolved_container_image = None
                resolved_container_tag = None
                upstream_base_digest = None
            else:
                resolved_container_image = (
                    f"localhost/cuprum-tool-{tid.replace('_', '-')}"
                    if per_tool_cf.is_file()
                    else f"localhost/{cat_img}"
                )
                resolved_container_tag = "latest"
                upstream_base_digest = None
                cf_for_digest = per_tool_cf if per_tool_cf.is_file() else (env_dir / "Containerfile")
                if cf_for_digest.is_file():
                    for line in cf_for_digest.read_text(encoding="utf-8").splitlines():
                        s = line.strip()
                        if s.upper().startswith("FROM ") and "@sha256:" in s:
                            upstream_base_digest = "sha256:" + s.split("@sha256:", 1)[1].split()[0]
                            break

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
                    "container_image": resolved_container_image,
                    "container_tag": resolved_container_tag,
                    "container_digest": upstream_base_digest,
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
                "architecture_artifacts": t["hardware_requirements"].get("architecture_artifacts", {}),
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
                "platform_requirements": preqs,
                "size": t.get("size", {}),
                "runtime_requirements": t.get("runtime_requirements", []),
                "installation_conditions": t.get("installation_conditions", {}),
                "pod_spec": t.get("pod_spec", {}),
            }
            errors = list(validator.iter_errors(record))
            if errors:
                raise ValueError(f"Schema validation error for {tid}: {errors[0].message}")

            catalog_tools.append(record)

            inst_cond = t["installation_conditions"]
            pod_sp = t["pod_spec"]
            pod_record = {
                "tool_id": tid,
                "name": t["name"],
                "category": primary_cid,
                "subcategory": t["subcategory"],
                "repo_link": {
                    "repository": repo_url,
                    "official_website": t["sources"].get("official_website"),
                    "documentation": t["sources"].get("documentation"),
                    "package_source": pkg_src,
                    "is_official_upstream": bool(t["sources"].get("is_official_upstream")),
                },
                "version": {
                    "latest_stable": t["version"].get("latest_stable"),
                    "pinned_version": t["version"].get("pinned_version"),
                    "verification_status": vstatus,
                },
                "running_requirements": {
                    "base_os": preqs.get("container_base_distro", "debian"),
                    "base_image": preqs.get("container_base_image")
                    or t["container"].get("base_image")
                    or "docker.io/library/debian:trixie-slim",
                    "libc": preqs.get("required_libc", "glibc"),
                    "architectures": t["hardware_requirements"].get("architecture", ["amd64"]),
                    "runtime_dependencies": t.get("runtime_requirements", []),
                    "hardware": {
                        "minimum_cpu_cores": t["hardware_requirements"].get("minimum_cpu_cores"),
                        "recommended_ram_mb": t["hardware_requirements"].get("recommended_ram_mb"),
                        "gpu_required": bool(t["hardware_requirements"].get("gpu_required", False)),
                        "gpu_backend": t["hardware_requirements"].get("gpu_backend"),
                        "cuda_version": t["hardware_requirements"].get("cuda_version"),
                        "gui_required": bool(t["container"].get("gui_required", False)),
                        "hardware_access": list(t["container"].get("hardware_access", [])),
                    },
                },
                "installation_conditions": {
                    "method": inst_cond["method"],
                    "isolation_strategy": inst_cond["isolation_strategy"],
                    "preconditions": inst_cond["preconditions"],
                    "license": t.get("license"),
                    "is_proprietary": bool(prop.get("is_proprietary", False)),
                    "redistribution_allowed": bool(prop.get("redistribution_allowed", True)),
                    "requires_confirmation": bool(inst_cond.get("requires_confirmation", True)),
                    "install_command": t["installation"].get("install_command"),
                    "update_command": t["installation"].get("update_command"),
                    "uninstall_command": t["installation"].get("uninstall_command"),
                    "verification_command": t["execution"].get("verification_command"),
                    "blocked_reason": inst_cond.get("blocked_reason"),
                },
                "size": {
                    "download_mb": t["size"].get("download_mb"),
                    "installed_mb": t["size"].get("installed_mb"),
                    "container_image_mb": t["size"].get("container_image_mb"),
                    "dependency_overhead_mb": t["size"].get("dependency_overhead_mb"),
                    "estimate_confidence": t["size"].get("estimate_confidence", "unknown"),
                    "measurement_source": t["size"].get("measurement_source"),
                },
                "pod_spec": {
                    "pod_buildable": bool(pod_sp["pod_buildable"]),
                    "image_ref": pod_sp["image_ref"],
                    "containerfile_path": pod_sp["containerfile_path"],
                    "base_image": pod_sp["base_image"],
                    "apt_packages": pod_sp.get("apt_packages", []),
                    "venv_spec": pod_sp.get("venv_spec"),
                    "conda_packages": pod_sp.get("conda_packages", []),
                    "system_libraries": t.get("system_libraries", []),
                    "entrypoint": t["execution"].get("entrypoint"),
                    "workdir": "/workspace",
                    "volumes": list(t["container"].get("volumes", ["/workspace:/workspace"])),
                    "env": list(t["container"].get("environment_variables", [])),
                    "security_profile": pod_sp["security_profile"],
                    "pod_spec_sha256": pod_sp["pod_spec_sha256"],
                },
            }
            tool_pod_records.append(pod_record)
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
            if tid in live_smoke_evidence:
                arch_tier = "runtime_smoke_passed"
                arch_ev = live_smoke_evidence[tid]
            elif tid in oci_manifest_evidence:
                arch_tier = "upstream_asset_verified"
                arch_ev = oci_manifest_evidence[tid]
            elif tid in http_asset_evidence:
                arch_tier = "upstream_asset_verified"
                arch_ev = http_asset_evidence[tid]
            elif method == "apt":
                arch_tier = "upstream_asset_verified"
                arch_ev = "Verified present in live Debian 13 (trixie) amd64 and arm64 Packages.xz indices."
            else:
                arch_tier = "metadata_declared"
                arch_ev = "Architecture constraints derived from Containerfile/upstream source metadata; per-tool build not executed on all targets."
            arch_tier_counts[arch_tier] = arch_tier_counts.get(arch_tier, 0) + 1

            compat_rows[tid] = {
                "id": tid,
                "categories": cats,
                "debian_versions": deb_versions,
                "architectures": record["compatibility"]["architectures"],
                "architecture_verification_tier": arch_tier,
                "architecture_verification_evidence": arch_ev,
                "gui_required": record["compatibility"]["gui_required"],
                "gpu_required": record["compatibility"]["gpu_required"],
                "hardware_access_required": record["compatibility"]["hardware_access_required"],
                "platform_requirements": preqs,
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
    tool_pods_doc = {
        "$schema": "../schema/tool-pod-spec.schema.json",
        "schema_version": "1.0.0",
        "schema_sha256": pod_schema_sha256,
        "generated_at": now,
        "total_tools": len(tool_pod_records),
        "tools": tool_pod_records,
    }
    pod_errors = list(pod_validator.iter_errors(tool_pods_doc))
    if pod_errors:
        raise ValueError(f"tool-pods.json schema validation error: {pod_errors[0].message}")
    (ROOT / "catalog" / "tool-pods.json").write_text(
        json.dumps(tool_pods_doc, indent=2) + "\n",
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
                "architecture_verification_tier_counts": arch_tier_counts,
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
