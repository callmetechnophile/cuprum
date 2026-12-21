"""Deterministic generator for synchronized Cuprum tool installation tables."""

from __future__ import annotations

import json
from pathlib import Path
from typing import Any

ROOT_DIR = Path(__file__).resolve().parents[2]
DATA_PATH = ROOT_DIR / "registry" / "data" / "electronics-tools.json"
CATALOG_PATH = ROOT_DIR / "registry" / "catalog" / "tools.json"
PROCEDURES_PATH = ROOT_DIR / "docs" / "tool-library" / "installation-procedures.md"
COMMANDS_PATH = ROOT_DIR / "docs" / "tool-library" / "installation-commands.md"
POD_CATALOG_PATH = ROOT_DIR / "registry" / "catalog" / "tool-pods.json"
REQUIREMENTS_TABLE_PATH = ROOT_DIR / "docs" / "tool-library" / "tool-requirements-table.md"


def _md_cell(value: Any) -> str:
    if value is None or value == "" or value == []:
        return "none"
    if isinstance(value, list):
        text = ", ".join(str(v) for v in value)
    else:
        text = str(value)
    return text.replace("|", "\\|").replace("\r", " ").replace("\n", " ").strip() or "none"


def _code_cell(value: Any) -> str:
    if value is None or str(value).strip() == "":
        return "none"
    text = str(value).replace("|", "\\|").replace("\r", " ").replace("\n", " ").strip()
    return f"`{text}`"


def _dist_type(method: str | None, pkg_src: str | None) -> str:
    m = (method or "").lower()
    p = (pkg_src or "").lower()
    if m == "apt":
        return "Debian 13 APT package"
    if m == "conda" or "conda" in p:
        return "Official Conda channel (micromamba)"
    if m == "oci" or "oci" in p:
        return "Official upstream OCI image"
    if m == "binary":
        if ".deb" in p or "deb" in p:
            return "Official upstream .deb / binary release"
        return "Official upstream binary / AppImage"
    if m == "rustup":
        return "Official rustup toolchain installer"
    if m == "cargo":
        return "Official upstream binary / Cargo"
    if m == "git":
        return "Official upstream Git archive"
    if m == "vendor_installer":
        return "Vendor installer (free of charge proprietary)"
    if m == "venv":
        return "Isolated Python venv (<TOOL_CATEGORY>-<TOOL_NAME>)"
    if m == "source":
        return "Official upstream source build (CMake/Autotools/tarball)"
    return m or "unspecified"


def _host_reqs(tool: dict[str, Any]) -> str:
    c = tool["container"]
    hw = tool["hardware_requirements"]
    parts: list[str] = []
    if c.get("gui_required"):
        parts.append("GUI (WSLg/X11)")
    if c.get("hardware_access"):
        parts.append(f"Hardware: {'/'.join(c['hardware_access'])}")
    if hw.get("gpu_required") or hw.get("gpu_backend"):
        parts.append(f"GPU: {hw.get('gpu_backend') or 'required'}")
    if c.get("privileged"):
        parts.append("Privileged: true")
    return "; ".join(parts) if parts else "None (rootless headless)"


def _find_containerfile(cat_image: str, tool_id: str) -> str:
    folder_map = {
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
    folder = folder_map.get(cat_image, "documentation")
    per_tool = ROOT_DIR / "environments" / folder / "tools" / f"{tool_id}.Containerfile"
    if per_tool.is_file():
        return f"`environments/{folder}/tools/{tool_id}.Containerfile`"
    return f"`environments/{folder}/Containerfile`"


def generate_docs() -> tuple[int, int]:
    manifest = json.loads(DATA_PATH.read_text(encoding="utf-8"))
    catalog = json.loads(CATALOG_PATH.read_text(encoding="utf-8"))
    cat_by_id = {t["id"]: t for t in catalog.get("tools", [])}

    proc_lines = [
        "# Cuprum Tool Installation Procedures (Generated Matrix)",
        "",
        f"Synchronized deterministically from `registry/data/electronics-tools.json` and `registry/catalog/tools.json` ({len(cat_by_id)} canonical tools across 11 categories; `ANSYS`, `COMSOL`, and host-managed `vscode_server` excluded). Python-only tools use isolated per-tool `<TOOL_CATEGORY>-<TOOL_NAME>` virtual environments inside rootless OCI containers and `D:\\Packages\\venvs\\`; global `pip` and `npm` installs remain strictly prohibited.",
        "",
        "| Tool ID | Tool Name | Category | Official Website | Official Repository / Source URL | Distribution Type | Package / Archive / Image Identifier | Latest Verified Version | Prerequisites & Compilers | System Libraries | Supported Architectures | Container Platform | Container Image / Target Env | Host Requirements (GUI/USB/GPU) | Install Procedure | Update Procedure | Uninstall Procedure | Version & Functional Verification | License & Redistribution | Verification Status & Blocker / Evidence Notes |",
        "|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|",
    ]

    cmd_lines = [
        "# Cuprum Tool Installation Commands Reference",
        "",
        f"Exact isolated-container, APT, Conda, isolated-venv (`<TOOL_CATEGORY>-<TOOL_NAME>`), and source installation/verification/upgrade commands for all {len(cat_by_id)} canonical Cuprum tools (global `pip`/`npm` prohibited).",
        "",
        "- Standard CLI execution pattern: `cuprum tool install <tool_id> --execute`",
        "- OVITO Basic (free MIT default): `cuprum tool install ovito --edition basic --execute`",
        "- OVITO Pro (commercial license required): `cuprum tool install ovito --edition pro --has-license --execute` (unlicensed fallback links: `https://www.ovito.org/sales/` and `https://www.ovito.org/faqs/`)",
        "- Saleae Logic 2 (free-of-charge proprietary vendor binary): download from `https://www.saleae.com/downloads` (Linux AppImage + `/etc/udev/rules.d/99-SaleaeLogic.rules`, host GUI + USB)",
        "- Batch upgrade eligible tools: `cuprum update all` (interactive summary + single prompt) or `cuprum update all --yes`",
        "",
        "| Tool ID | Tool Name | Installation Route | Supported Architectures | Install Command | Version Check Command | Functional Verification Command | Upgrade Command | Uninstall Command | Execution Environment |",
        "|---|---|---|---|---|---|---|---|---|---|",
    ]

    count = 0
    for cat in manifest.get("categories", []):
        cname = cat["category_name"]
        for tool in cat.get("tools", []):
            tid = tool["tool_id"]
            ctool = cat_by_id.get(tid, {})
            sources = tool["sources"]
            ver = tool["version"]
            inst = tool["installation"]
            cont = tool["container"]
            exe = tool["execution"]
            prop = tool["proprietary_restrictions"]
            vmeta = tool["verification"]

            dist = _dist_type(cont.get("installation_method"), sources.get("package_source"))
            preqs = tool.get("platform_requirements") or {}
            base_distro = preqs.get("container_base_distro", "debian")
            req_libc = preqs.get("required_libc", "glibc")
            cf_ref = _find_containerfile(cont["category_image"], tid)
            target_env = f"`localhost/{cont['category_image']}:latest` ({cf_ref}, base: `{base_distro}` / `{req_libc}`)"
            if tid == "saleae_logic":
                target_env = "Host GUI + USB (no OCI bundling)"
            elif tid == "ovito":
                target_env = f"{cf_ref} (`ovito-basic` MIT default | `ovito-pro` commercial, base: `{base_distro}` / `{req_libc}`)"

            lic_str = _md_cell(tool.get("license"))
            if prop.get("is_proprietary") and not prop.get("redistribution_allowed"):
                lic_str = f"{lic_str} (Proprietary — no redistribution)"

            supported_arches = tool.get("hardware_requirements", {}).get("architecture") or ["amd64"]
            arch_arts = tool.get("hardware_requirements", {}).get("architecture_artifacts") or {}
            platforms: list[str] = []
            for a in supported_arches:
                entry = arch_arts.get(a) or {}
                for p in entry.get("oci_platforms") or []:
                    if p not in platforms:
                        platforms.append(p)
            if not platforms:
                platforms = ["noarch" if a in ("noarch", "all") else f"linux/{a}" for a in supported_arches]
            if tid == "saleae_logic":
                platforms_cell = "Host Linux x86_64 AppImage"
            else:
                platforms_cell = ", ".join(platforms)

            proc_row = [
                f"`{tid}`",
                _md_cell(tool["name"]),
                _md_cell(cname),
                _md_cell(sources.get("official_website") or "N/A"),
                _md_cell(sources.get("repository") or sources.get("package_source") or "N/A"),
                _md_cell(dist),
                _code_cell(sources.get("package_source")),
                _code_cell(ver.get("latest_stable") or "unverified"),
                _md_cell(tool.get("dependencies")),
                _md_cell(tool.get("system_libraries")),
                _md_cell(supported_arches),
                _md_cell(platforms_cell),
                _md_cell(target_env),
                _md_cell(_host_reqs(tool)),
                _code_cell(inst.get("install_command") or f"Build {cf_ref}"),
                _code_cell(inst.get("update_command") or "Rebuild container layer with new TOOL_VERSION"),
                _code_cell(inst.get("uninstall_command") or "Remove container tool layer / SQLite record"),
                _code_cell(exe.get("verification_command") or exe.get("entrypoint")),
                _md_cell(lic_str),
                f"`{vmeta.get('status')}` — {_md_cell(vmeta.get('notes'))}",
            ]
            proc_lines.append("| " + " | ".join(proc_row) + " |")

            cuprum_exec = (
                f"cuprum tool install {tid} --edition basic --execute"
                if tid == "ovito"
                else (
                    "Manual vendor download (`https://www.saleae.com/downloads`)"
                    if tid == "saleae_logic"
                    else (inst.get("install_command") or f"cuprum tool install {tid} --execute")
                )
            )
            exec_modes = ", ".join(exe.get("supported_modes", ["local"]))
            cmd_row = [
                f"`{tid}`",
                _md_cell(tool["name"]),
                _md_cell(cont.get("installation_method") or "unverified"),
                _md_cell(supported_arches),
                _code_cell(cuprum_exec),
                _code_cell(exe.get("verification_command")),
                _code_cell(exe.get("entrypoint") or exe.get("verification_command")),
                _code_cell(inst.get("update_command") or f"cuprum update {tid} --yes"),
                _code_cell(inst.get("uninstall_command") or "Remove container layer / SQLite state"),
                _md_cell(f"{exec_modes} ({cf_ref})"),
            ]
            cmd_lines.append("| " + " | ".join(cmd_row) + " |")
            count += 1

    PROCEDURES_PATH.write_text("\n".join(proc_lines) + "\n", encoding="utf-8")
    COMMANDS_PATH.write_text("\n".join(cmd_lines) + "\n", encoding="utf-8")
    if POD_CATALOG_PATH.is_file():
        generate_requirements_table()
    return count, len(proc_lines)


def _format_runtime_reqs(reqs: dict[str, Any]) -> str:
    hw = reqs["hardware"]
    parts: list[str] = [
        f"base=`{reqs['base_os']}` (`{reqs['libc']}`, arch `{','.join(reqs['architectures'])}`)"
    ]
    if hw.get("minimum_cpu_cores") or hw.get("recommended_ram_mb") or hw.get("gpu_required") or hw.get("gui_required") or hw.get("hardware_access"):
        hw_bits: list[str] = []
        if hw.get("minimum_cpu_cores"):
            hw_bits.append(f"{hw['minimum_cpu_cores']} vCPU")
        if hw.get("recommended_ram_mb"):
            hw_bits.append(f"{hw['recommended_ram_mb']} MB RAM")
        if hw.get("gpu_required") or hw.get("gpu_backend"):
            hw_bits.append(f"GPU({hw.get('gpu_backend') or 'required'})")
        if hw.get("gui_required"):
            hw_bits.append("GUI")
        if hw.get("hardware_access"):
            hw_bits.append(f"HW({','.join(hw['hardware_access'])})")
        parts.append("hw=" + "/".join(hw_bits))
    for dep in reqs.get("runtime_dependencies", []):
        if dep["kind"] == "oci_base":
            continue
        ver = dep.get("resolved_version") or dep.get("version_constraint") or "unpinned"
        parts.append(f"`{dep['kind']}:{dep['name']}@{ver}`")
    return "; ".join(parts)


def _format_size(sz: dict[str, Any]) -> str:
    dl = f"{sz['download_mb']} MB" if sz.get("download_mb") is not None else "n/a"
    inst = f"{sz['installed_mb']} MB" if sz.get("installed_mb") is not None else "n/a"
    img = f"{sz['container_image_mb']} MB" if sz.get("container_image_mb") is not None else "n/a"
    deps = f"{sz['dependency_overhead_mb']} MB" if sz.get("dependency_overhead_mb") is not None else "n/a"
    src = sz.get("measurement_source") or "unmeasured"
    return f"DL `{dl}` / Inst `{inst}` / Img `{img}` / Deps `{deps}` (`{sz.get('estimate_confidence', 'unknown')}`, `{src}`)"


def generate_requirements_table() -> int:
    pod_doc = json.loads(POD_CATALOG_PATH.read_text(encoding="utf-8"))
    lines = [
        "# Cuprum Master Tool Requirements, Installation Conditions, Sizes & Pod Schema Table",
        "",
        f"- **Authoritative Schema:** [tool-pod-spec.schema.json](../../registry/schema/tool-pod-spec.schema.json) (`schema_version={pod_doc['schema_version']}`, `schema_sha256={pod_doc['schema_sha256'][:12]}`)",
        f"- **Canonical Manifest:** [tool-pods.json](../../registry/catalog/tool-pods.json) (`total_tools={pod_doc['total_tools']}`)",
        "- **Rule:** Every pod Containerfile and requirement update is derived deterministically from this schema (`registry/validation/generate_pods_from_schema.py` & `sync_schema_updates.py`).",
        "",
        "| Tool ID | Name | Category | Version (`status`) | Running Requirements (All with Versions) | Installation Conditions | Size (DL / Inst / Img / Deps) | Repo / Upstream Link | Pod Image & Schema Hash |",
        "|---|---|---|---|---|---|---|---|---|",
    ]
    for tool in pod_doc.get("tools", []):
        tid = tool["tool_id"]
        ver = tool["version"]
        cond = tool["installation_conditions"]
        rl = tool["repo_link"]
        pod = tool["pod_spec"]

        ver_str = f"`{ver.get('latest_stable') or 'unpinned'}` (`{ver['verification_status']}`)"
        cond_bits = [
            f"method=`{cond['method']}`",
            f"isolation=`{cond['isolation_strategy']}`",
            f"license=`{_md_cell(cond.get('license'))}`",
            *cond.get("preconditions", []),
        ]
        if cond.get("blocked_reason"):
            cond_bits.append(f"**BLOCKED**: {_md_cell(cond['blocked_reason'])}")
        cond_str = "; ".join(cond_bits)

        repo_url = rl.get("repository") or rl.get("official_website") or rl.get("package_source") or "N/A"
        if str(repo_url).startswith(("http://", "https://")):
            repo_str = f"[{repo_url}]({repo_url})"
        else:
            repo_str = _md_cell(repo_url)

        pod_str = (
            f"`{pod['image_ref'] or 'manual-host'}` (`{pod['containerfile_path'] or 'none'}`, `sha:{pod['pod_spec_sha256'][:12]}`)"
        )
        row = [
            f"`{tid}`",
            _md_cell(tool["name"]),
            _md_cell(tool["category"]),
            ver_str,
            _md_cell(_format_runtime_reqs(tool["running_requirements"])),
            _md_cell(cond_str),
            _md_cell(_format_size(tool["size"])),
            repo_str,
            pod_str,
        ]
        lines.append("| " + " | ".join(row) + " |")

    REQUIREMENTS_TABLE_PATH.write_text("\n".join(lines) + "\n", encoding="utf-8")
    return len(pod_doc.get("tools", []))


if __name__ == "__main__":
    tools_written, lines_written = generate_docs()
    print(f"Generated installation-procedures.md & installation-commands.md for {tools_written} tools ({lines_written} procedure lines).")
