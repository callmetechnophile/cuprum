# Cuprum Rootless Container Runtime & Image Management

Cuprum runs engineering tools inside **isolated, per-tool rootless OCI containers** managed exclusively by Rust (`container-manager` + `tool-library`) using **Podman**, **Buildah**, and **Skopeo**.

## 1. Per-Tool OCI Image Isolation

Every containerized tool uses its own canonical image repository tag rather than mutating a shared category image:

```text
localhost/cuprum-tool-<tool_id>:latest
```

(`tool_id` underscores normalized to hyphens, e.g. `localhost/cuprum-tool-yosys:latest`, `localhost/cuprum-tool-librepcb:latest`). Category Containerfiles (`environments/<category>/Containerfile`) and tool-specific Containerfiles (`environments/<category>/tools/<tool>.Containerfile`) remain **digest-pinned** (`FROM ...@sha256:...`) and declare `ARG TARGETARCH` with fail-closed validation.

## 2. Staged Build & Immutable Identity

1. **Pre-build Lock**: Before mutating any image tag or `tool_installations` row, Rust acquires both an in-process mutex and an inter-process lockfile via `acquire_image_op_lock`.
2. **Snapshot**: If `<target>:latest` already exists locally, `ContainerManager::snapshot_image_immutable` records its immutable `sha256:` `image_id` and creates `<target>:pre-update`, failing closed if backup snapshot creation fails.
3. **Staged Build**: `ContainerManager::build_image_for_arch_staged` builds onto a temporary tag (`:staging-<uuid>`) passing `--platform`, `--arch`, `--os linux`, `--build-arg TARGETARCH=...`, and `--iidfile <path>`.
4. **Preflight Verification Inside Staged Image**: Before promoting `:staging-<uuid>` to `:latest`, Rust executes the tool's real probe command inside the staged image (`podman run --rm ...`), parses the emitted version token, and verifies OS/architecture metadata via `inspect_image_identity`.
5. **No Synthetic Digests**: Cuprum never writes `"local-built"` or `"local-untagged"`. Reuse and readiness checks reject empty or synthetic digests and reject substring image matches (`==` exact image name equality only).

## 3. Transactional Promotion & Rollback

- Only after staged verification passes does Rust run `ContainerManager::promote_staged_image` and commit the updated SQLite v10 row (persisting `image_id`, `manifest_digest`, `verified_version_output`, `verification_status_json`, `reconcile_needed = 0`).
- If build, architecture preflight, runtime probe, or SQLite commit fails:
  - Prior working `<target>:latest` is preserved intact via `ContainerManager::restore_image_tag_for_arch`.
  - If `podman tag` fails during recovery, `:pre-update` is **retained untouched** rather than deleted.
  - `tool_update_history` logs `failed_preserved_prior`.
- Podman cache pruning (`cleanup_cache_bucket("podman_cache")`) invokes real `podman image prune -f` rather than touching user images or returning fake zero reclaim metrics.
