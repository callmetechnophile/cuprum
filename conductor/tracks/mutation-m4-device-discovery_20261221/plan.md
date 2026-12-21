# Plan: PR #26 (M4) — Hardware Inventory and Connected-Device Registry

- [x] **0. Baseline & Branch Alignment**
  - Squash-merged M3 (`PR #25`) into `main` (`fcc32d5`).
  - Rebased `mutation/m4-device-discovery` onto `main` preserving `docs/implementation/mutation/m4-device-discovery.md`.

- [x] **1. Implement `cuprum-core::device_registry` & SQLite Schema v17**
  - Bump `CURRENT_SCHEMA_VERSION = 17` in `core/rust/crates/cuprum-core/src/migrations.rs` adding `connected_devices` and `device_inventory_snapshots` tables.
  - Create `core/rust/crates/cuprum-core/src/device_registry.rs` implementing:
    - `ProbeValue<T>` / `ProbeStatus` (`Available`, `Unavailable`, `NotExposed`, `PermissionDenied`, `Unknown`) with provenance (`source`, `timestamp`, `confidence`, `freshness_seconds`).
    - Pluggable `SystemProbeSource` trait + Linux host probe implementation composing `environment-engine` + `/proc` + `/sys` + rootless Podman runtime telemetry (Storage, RAM, GPU, CPU, OS, Runtime, Network — cleanly separating physical vs available resources and never substituting zero for unavailable fields).
    - Local vs `remote_authenticated` device registry CRUD (`register_remote_device`, `refresh_local_device`, `list_visible_devices`, `prune_stale_devices`) with fingerprint deduplication, M0/M1 ACL checks, and M2 `SqliteGraphContextStore` sync.
  - Export M4 types and `CuprumEngine` helpers in `cuprum-core/src/lib.rs`.

- [x] **2. Wire IPC (`ipc-server`) & CLI (`cuprum --device ls`, `cuprum --config`)**
  - Add IPC operations in `ipc-server/src/lib.rs`: `device_list`, `device_config_inspect`, `device_register_remote`, `device_sync_graph`, `device_prune_stale`.
  - Add `parse_device_cli_args` in `cuprum-cli/src/lib.rs` handling `cuprum --device ls [--project <name>] [--human]` and `cuprum --config [--human]` without disturbing `cuprum config get|set ...`, update `usage_text()`, and add parser unit tests.

- [x] **3. Add Fixture/Adversarial Tests & Documentation**
  - Add `core/rust/crates/cuprum-core/tests/m4_device_discovery_tests.rs` using mock/fixture probe outputs verifying missing permissions, absent GPU drivers/VRAM, partial DMI/RAM telemetry, `x86_64`/`aarch64` variants, device identity deduplication, stale expiry, project ACL isolation, and M2 graph sync.
  - Add `tests/test_mutation_m4_devices.py` exercising compiled `cuprum --device ls` and `cuprum --config` against live `cuprumd`.
  - Create `docs/architecture/device-discovery-registry.md` documenting schema v17, `ProbeValue` guarantees, and ACL rules.

- [x] **4. Verify Locally, Push & Complete PR #26**
  - Update `conductor/tracks.md` and `plan.md`.
  - Run `cargo fmt --check`, `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`, `cargo test --locked -p cuprum-core -p ipc-server -p cuprum-cli --lib`, `validate_registry.py`, and `pytest`.
  - Mark PR `#26` ready, push `mutation/m4-device-discovery`, verify 15/15 GitHub CI checks pass, and squash-merge `#26` into `main` before proceeding to PR `#27` (`M5`).
