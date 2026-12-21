# Cuprum M4 — Hardware Inventory & Connected-Device Registry Architecture

## 1. Typed Telemetry Quality (`ProbeField<T>`)

Every probed metric in [device_registry.rs](file:///d:/cuprum/core/rust/crates/cuprum-core/src/device_registry.rs) wraps its value in `ProbeField<T>` with:
- `status`: `available | unavailable | not_exposed | permission_denied | unknown`
- `source`, `timestamp`, `confidence`, `freshness_seconds`, and optional `note`.
- Unavailable, permission-gated (e.g., unprivileged SMBIOS/DMI RAM speed), or unexposed fields (e.g., GPU free VRAM without NVML/CUDA query) **never** default to `0`.

## 2. Inventory Domains & Resource Separation

1. **OS:** distribution, version/build, kernel release, CPU arch, WSL2 indicator.
2. **CPU:** model string, architecture, physical cores, logical cores, sockets topology.
3. **RAM:** `physical_total_bytes` vs `currently_available_bytes`, plus permission-checked DMI technology & MT/s speed.
4. **Storage:** mounted filesystems (`/proc/mounts` + `statvfs`) separating `physical_capacity_bytes` from `available_bytes`, device model, and SSD/HDD rotational detection.
5. **GPU:** vendor, full model name, `vram_physical_total_mb` vs `vram_currently_available_mb`, driver & CUDA versions (no unsupported VRAM claims when drivers are absent).
6. **Runtime:** container runtime (`podman`), version, and supported capabilities (`rootless_containers`, `buildah_oci_build`, `skopeo_inspect`, `cuda`, `vulkan`).
7. **Network:** sysfs interface names, link state, capabilities (omitting raw sensitive identifiers/MACs).

## 3. Connected-Device Registry (Schema v17), ACLs & Graph Sync

- `connected_devices` and `device_inventory_snapshots` (SQLite v17 in [migrations.rs](file:///d:/cuprum/core/rust/crates/cuprum-core/src/migrations.rs)) distinguish `local` probes from `remote_authenticated` registrations.
- Identities deduplicate by `(owner_user_id, project_scope, device_fingerprint)` and expire via `expires_at`.
- Project ACL checks (`get_project_for_actor`) filter remote devices before exposure and sync `Device` nodes + `targets_device` edges into the M2 project context graph (`sync_devices_to_graph`).
