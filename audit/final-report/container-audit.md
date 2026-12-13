# Cuprum Container Architecture & Lifecycle Audit

**Scope**: Rootless Podman (`5.4.2`), Buildah (`1.39.3`), Skopeo (`1.18.0`), all `16` files under `d:\cuprum\environments\`, `container-manager`, `storage-manager`, and `tool-library/src/installation_resolver.rs`.

---

## 1. Container Lifecycle & Tool Execution Flow

```mermaid
flowchart TD
    Req["User: cuprum tool install / job run"] --> Policy["ExecutionPolicy & Registry Check"]
    Policy --> PropCheck{"Proprietary Flag? (BUG: Ignored by library_tool_install & container_build)"}
    PropCheck -->|"Check Existing"| InspectImg["Inspect Local Podman Images (podman images --format json)"]
    InspectImg -->|"Missing / Outdated"| BuildImg["Buildah bud on environments/<cat>/Containerfile (Unpinned trixie-slim, Root UID 0)"]
    BuildImg --> TagImg["Tag localhost/<category_image>:latest (Overwrites sibling digest!)"]
    InspectImg -->|"Present"| PlanRun["Plan Podman Run (--cpus, --memory only; Missing --pids-limit/--cap-drop/no-new-privs)"]
    TagImg --> MarkSQLite["Record SQLite (BUG: Marks 22+ absent tools installed; Never runs verification_command)"]
    PlanRun -->|"Wait: start_job doesn't even invoke this!"| Exec["Dead Code: run_local_podman_job()"]
```

---

## 2. Live Podman & Buildah Probe Results

- Verified inside `/tmp/cuprum-audit-ws` ([live-debian-tests.txt](file:///d:/cuprum/audit/evidence/live-debian-tests.txt#L117-L159)):
  - Rootless `podman pull docker.io/library/alpine:3.20` and `podman run --rm` succeeded under UID `1000` (`devgenius`, `subuid`/`subgid` `100000:65536`), automatically falling back to `--cgroup-manager=cgroupfs` due to absent user systemd D-Bus session.
  - `buildah bud` on an isolated 3-line probe `Containerfile` built `localhost/cuprum-audit-probe:test`, executed cleanly, and removed the probe image afterward.

---

## 3. Container Architecture Defects

### C-01 (Critical): Coarse Category Containerfiles Falsely Mark Absent Tools Installed
- **Files**: [installation_resolver.rs](file:///d:/cuprum/core/rust/crates/tool-library/src/installation_resolver.rs#L99-L145), `d:\cuprum\environments\*\Containerfile`
- **Root Cause**: `LiveContainerProvisioner::build_and_verify_tool` runs `buildah bud` on the coarse category `Containerfile` without passing `tool_id` or `target_version`, never runs `tool.execution.verification_command`, and writes `"installed"` into `tool_installations`.
- **Impact**: `22+` tools lacking packages in category Containerfiles (e.g., `moose`, `openroad`, `opensta`, `renode`, `llama_cpp`, `typst`, `saleae_logic`, `vscode_server`, PDKs) are falsely marked installed while missing inside the built image.

### C-02 (High): Mutable Base Images, Root UID 0 & Shared `:latest` Tag Drift
- **Files**: All `11` base `environments/*/Containerfile` + `5` `Containerfile.optional` files, [container-manager/src/lib.rs](file:///d:/cuprum/core/rust/crates/container-manager/src/lib.rs)
- **Root Cause**: All Dockerfiles start with `FROM docker.io/library/debian:trixie-slim` (or unpinned tags) without `@sha256:` digest pins and drop no `USER` directive (running as container `UID 0`). Installing or updating a second tool retags shared `localhost/<category_image>:latest`, breaking digest tracking for sibling tools (`container_images` vs `tool_installations` drift), and `tool-library` never updates `container_images`.

### C-03 (High): `start_job` Unwired & Zero Engineering Containerfile Integration Tests
- **Files**: [cuprum-core/src/lib.rs](file:///d:/cuprum/core/rust/crates/cuprum-core/src/lib.rs#L443-L509), [ipc-server/src/lib.rs](file:///d:/cuprum/core/rust/crates/ipc-server/src/lib.rs#L657-L666)
- **Root Cause**: `CuprumEngine::run_local_podman_job` has `0` callers; `start_job` skips container execution completely. All `11` category Containerfiles are checked only by static text assertions in `tests/integration/test_end_to_end_pipeline.py` — none are built in tests.

### C-04 (Medium): Incomplete Container Security & Mount Isolation
- **Files**: [container-manager/src/lib.rs](file:///d:/cuprum/core/rust/crates/container-manager/src/lib.rs#L195-L356), [storage.conf.template](file:///d:/cuprum/adapters/podman/storage.conf.template#L7-L8)
- **Root Cause**:
  - `plan_podman_run` sets only `--memory` and `--cpus`; it omits `--pids-limit`, `--cap-drop=ALL`, `--security-opt=no-new-privileges`, `--network=none` (default), `--device` passthrough flags, and does not enforce `enforce_hardware_access` inside `plan_podman_run` itself.
  - `tool.container.volumes` is ignored, `project_host_dir` is not validated against `:` injection, and `inspect_local_images` fails to skip `<none>` intermediate layers.
  - `storage.conf.template` replacement misses `/var/lib/containers/storage`, leaving host rootless Podman storing images in `C:` VHDX rather than `D:\Electronics`.
