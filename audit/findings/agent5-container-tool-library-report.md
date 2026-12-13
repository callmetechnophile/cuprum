# Agent 5 Audit Report: Container & Tool Library

## 1. Tool Catalog Findings
- **Verified baseline**: `138` unique tools across `11` categories (`141` category mappings deduplicated via `verilator`, `iverilog`, `git`); `ANSYS`/`COMSOL` excluded; source verification `0` verified, `130` partially_verified, `8` requires_validation; all `138` lack `latest_available_version`, `installed_version`, and size estimates.
- **[HIGH] Proprietary Restriction Dropped in Catalog Export**: `registry/data/electronics-tools.json` marks `ovito`, `saleae_logic`, and `vscode_server` as proprietary non-redistributable, but `export_tool_catalog.py:85-123` and `tool-library/src/tool_metadata.rs:14-26` omit `proprietary_restrictions`, allowing `library_tool_install` to bypass `ProprietaryRedistributionBlocked`.
- **[HIGH] `python_sci_stack` Invalid PyPI URL & Unmatched Adapter**: `export_tool_catalog.py:24-25` emits `discovery_adapter = "pypi"` and space-containing URL `https://pypi.org/project/numpy scipy sympy matplotlib pandas/`, while `tool_metadata.rs:102-109` expects `"package_metadata"`, mapping `python_sci_stack` to `None`.
- **[MEDIUM] Broken `package_name` Parsing & Mercurial Repo as Git**: `export_tool_catalog.py:80` corrupts 45 compound `package_name` strings; `gnu_octave` uses Mercurial URL `https://hg.octave.org/octave` classified as `git_tags`.
- **[LOW] Inflated Coverage Metric in `verification-report.json`**: `generate_verification_report.py:98-104` uses substring grep across comments and generic words (`"git"`, `"rust"`).

## 2. Containerfiles & Tool Install Findings
- **[CRITICAL] `cuprum tool install <tool> --execute` Builds Coarse Category Containerfiles & Falsely Marks Absent Tools Installed**: `LiveContainerProvisioner::build_and_verify_tool` (`installation_resolver.rs:99-145`) runs `buildah bud` on category Containerfiles, ignores `target_version`, never installs 22+ absent tools (`moose`, `openroad`, `opensta`, `renode`, `llama_cpp`, `typst`, `saleae_logic`, `vscode_server`, PDKs, etc.), and marks them `"installed"` in `tool_installations`.
- **[HIGH] Verification Commands Never Executed Inside Container**: Neither `LiveContainerProvisioner` nor `cuprum-core::installer` runs `tool.execution.verification_command` via `podman run`.
- **[HIGH] Mutable Base Image Tags & Root Container UID 0**: All 11 base `Containerfile`s (`FROM docker.io/library/debian:trixie-slim`) and 5 `Containerfile.optional` files omit `@sha256:` digest pins and `USER` directives; `container-manager` ignores digest warnings.
- **[HIGH] `container_images` vs `tool_installations` Drift**: Shared `localhost/<category_image>:latest` tag mutates when installing/updating one tool, breaking sibling digests; `tool-library` never updates `container_images`; `inspect_local_images` fails to filter `<none>`.

## 3. Rootless Podman & Buildah Hardening
- **[MEDIUM] Missing Container Isolation Controls**: `plan_podman_run` / `create_container` (`container-manager/src/lib.rs`) enforce `--memory` and `--cpus` only, omitting `--pids-limit`, `--cap-drop=ALL`, `--security-opt=no-new-privileges`, `--network=none`, `--device` flags, and `enforce_hardware_access` directly inside `plan_podman_run`. `tool.container.volumes` is ignored and `project_host_dir` lacks mount allowlist validation.

## 4. Version Discovery & Update Findings
- **Metadata-only invariant verified**: `version-discovery-engine` has zero dependency on `container-manager`, `scheduler-engine`, or `execution-policy`, and only writes `tool_version_state` / `version_discovery_runs`.
- **[CRITICAL] `ipc-server` 15s Request Timeout Aborts `update check`, `tool install`, and `update all`**: `DEFAULT_REQUEST_TIMEOUT_MS = 15_000` wraps synchronous `dispatch_operation` holding `engine.lock()`.
- **[HIGH] Unauthenticated GitHub Rate Limit Exhaustion (116 vs 60 req/hr)** and **Blocking `git_ls_remote_tags` ignoring `timeout_secs`**.
- **[HIGH] `update_execute_all` Coarse Category Rebuilds**: Loops `buildah bud` once per tool on the shared category `:latest` tag without passing `available_version` or verifying binaries.
- **[MEDIUM] Minor Discovery Edge Cases**: `VendorMetadata` calls `fetch_package_release` twice (`release_checker.rs:206-213`); mixed CalVer formats (`2025.09.10` vs `20250910`) compare inconsistently.
