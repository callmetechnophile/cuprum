# Spec: PR #26 (M4) — Hardware Inventory and Connected-Device Registry

## Source Contract
- `docs/implementation/mutation/m4-device-discovery.md`
- Reuses `environment-engine` (`discover_hardware_inventory`, `discover_host_diagnostics`, `discover_architecture_report`, `linux_platform`) plus M0 (`projects`), M1 (`mutation_policy`), and M2 (`graph_context`).

## Requirements
1. **Typed Multi-Domain Probe & Data Quality (`ProbeValue<T>`)**
   - Define `ProbeValue<T>` (`Available(T)`, `Unavailable`, `NotExposed`, `PermissionDenied`, `Unknown`) with `source`, `timestamp`, `confidence`, and `freshness_seconds`. **Never substitute zero** when capacity, VRAM, speed, or topology is unavailable/denied.
   - Inventory covers all 7 required domains: Storage (`/proc/mounts` / `statvfs` / `/sys/block`), RAM (`/proc/meminfo` + DMI/sysfs technology & speed where readable without root), GPU (building on `environment-engine` + optional `nvidia-smi` free VRAM / DRM without assuming VRAM), CPU topology (`/proc/cpuinfo` model string, arch, cores/sockets/threads), OS (`linux_platform` + `uname`), Runtime (Podman/Buildah/Skopeo versions & rootless capabilities), and Network (`/sys/class/net` link state, scoped addresses, capabilities, avoiding unnecessary sensitive identifiers).
   - Separate physical capacity (`physical_*`) from currently available resources (`available_*`).
2. **Connected-Device Registry (SQLite v17) & ACL Filtering**
   - Persist local and authenticated remote devices in SQLite `connected_devices` (`device_id`, `scope`, `origin` = `local` vs `remote_authenticated`, `owner_user_id`, `project_id`, `device_fingerprint` deduplication, `capabilities_json`, `last_seen_at`, `expires_at`, `status`).
   - Enforce M0/M1 caller & project ACL filtering before returning remote devices; deduplicate device identities; expire stale devices cleanly.
   - Sync discovered devices (`GraphEntityKind::Device`, `Host`, `ran_on` / `attached_to`) into M2 `SqliteGraphContextStore` for active/specified project scope.
3. **CLI & IPC Contract**
   - `cuprum --device ls [--project <name>] [--json]` — list local & ACL-visible connected devices.
   - `cuprum --config [--human | --json]` — show local system configuration and field-level discovery status (`ProbeStatus` per domain/field, never silently coalescing unknown into `0`).
   - Preserve existing `cuprum config get|set ...` and other CLI flags with zero regressions.
4. **Tests & Documentation**
   - Fixture-driven unit/integration tests (`m4_device_discovery_tests.rs`) covering permission-denied, missing driver, partial sysfs/DMI telemetry, VRAM absence, x86_64/aarch64 architecture variants, device deduplication, stale expiry, ACL isolation, and M2 graph sync.
   - E2E CLI + UDS tests (`tests/test_mutation_m4_devices.py`) and architecture docs (`docs/architecture/device-discovery-registry.md`).
