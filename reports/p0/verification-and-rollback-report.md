# P0 Verification, Transactional Staging, Rollback & Concurrency Report (P0-05, P0-06, P0-07, P0-08)

- **Date:** 2026-12-15
- **Track:** `p0-remediation-architecture-provisioning_20261215`
- **Status:** Implemented, Unit-Tested, Integration-Tested, and Verified Live with Rootless Podman & Buildah in WSL2 Debian 13

---

## 1. Mandatory 6-Axis Verification & Parsed Version Extraction (`tool-library`, `container-manager`)

- **Six Verification Axes (`VerificationAxes`):**
  1. `source` (`official_upstream` / provenance)
  2. `install` (`verified` after staged build + identity check)
  3. `version` (parsed from probe stdout/stderr via `extract_version_from_probe_output` and validated against requested version via `version_matches_target`)
  4. `runtime` (`verified_in_container`)
  5. `hardware` (`compatible` / `checked_per_host`)
  6. `compat` (`HostPlatform` + `ArchitecturePreflightGate`)
- **Zero Synthetic Fallbacks:** Removed fallback assignment to catalog `pinned_version` / `"latest"` / `"installed"`, removed raw `digest: Some("local-built")`, fixed substring `starts_with` digest/image matching, and captured untruncated verification output (`ContainerManager::verify_tool_in_image_full`).
- **Update Discovery Hardening (`tool-library/src/update_discovery.rs`):** Enforces `VersionComparison::Newer`, skips tools missing a non-empty `verification_command`, and gates commercial editions via `edition.requires_license`.

---

## 2. Transactional Staged Build, Immutable `sha256:` ID & Safe Rollback

1. **Pre-Mutation Concurrency Lock (`acquire_image_op_lock`):** Serializes concurrent operations on the same tool/image via in-process `Mutex` + filesystem PID lockfile (`<temp_dir>/cuprum-locks/<key>.lock`, stale timeout 1800s).
2. **Pre-Update Snapshot (`ContainerManager::snapshot_image_immutable`):** Verifies existing `:latest` image exists, extracts its immutable `sha256:` `image_id`, creates `:pre-update`, and confirms snapshot `image_id` equality — failing closed before touching `:latest` if snapshotting fails.
3. **Staged Build (`ContainerManager::build_image_for_arch_staged`):** Fixed real Buildah CLI conflict caught during live integration testing (`buildah bud` exit 125 when `--platform` was combined with `--os`/`--arch`; standardized on `--platform <oci_platform> --iidfile <path> --build-arg TARGETARCH=...`).
4. **Verify Before Promote:** Executes `verify_tool_in_image_full` inside `:staging-<uuid>` **before** promoting to `:latest` (`promote_staged_image`).
5. **Non-Destructive Rollback (`ContainerManager::restore_image_tag` / `restore_image_tag_for_arch`):**
   - Verifies platform/architecture compatibility of `:pre-update` prior to restoring (`ArchitectureMismatch` fails closed).
   - Preserves `:pre-update` backup tag intact if `podman tag` fails (never deletes the backup prematurely).
   - Removes failed initial `:latest` tags on initial install failure and preserves prior working SQLite rows untouched (`failed_preserved_prior` logged to `tool_update_history`).

---

## 3. Observed Live Podman/Buildah & Concurrency Test Evidence (WSL2 Debian 13)

- **Live Rootless Podman/Buildah Integration (`cargo test --locked -p container-manager --test p0_live_podman_rollback -- --ignored --nocapture`):** **PASSED (1/1 in 24.55s)** inside WSL2 Debian 13 using cached `docker.io/library/alpine:3.20@sha256:d9e853e87e55526f6b2917df91a2115c36dd7c696a35be12163d44e6e2a4b6bc`:
  - Confirmed `buildah bud --platform linux/amd64 --iidfile ...` returned canonical 71-char `sha256:...` ID (`v1`).
  - Confirmed `verify_tool_in_image_full` verified `cuprum-probe 2.4.1` inside `:staging-v1` prior to promotion.
  - Snapshot `v1 -> :pre-update`, built broken `:staging-v2` returning exit code `42`, verified `verify_tool_in_image_full` failed before promotion, confirmed cross-arch `Arm64` restore blocked with `ArchitectureMismatch`, restored `:pre-update -> :latest` cleanly with `v1` `image_id` intact, and verified failed `podman tag` onto an invalid target preserved `:pre-update` intact in Podman.
- **Concurrency & Version Mismatch Preservation (`cargo test --locked -p tool-library --test library_tests`):** **PASSED (12/12 in 0.23s)** including `p0_serializes_concurrent_tool_ops_and_preserves_prior_on_version_mismatch` (verified `max_active == 1` across synchronized competing threads and preserved prior `yosys` `0.52` row + `failed_preserved_prior` history on failure) and `p0_rejects_substring_image_reuse_synthetic_digests_and_stale_updates`.
