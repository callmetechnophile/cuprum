# Plan: PR #13 (H1) — Host Inventory and Read-Only Preflight

- [x] **0. Baseline & Branch Alignment**
  - Merge H0 (`PR #12`, `2283db2`) into `main`.
  - Recreate `hpc/h1-host-inventory-preflight` cleanly onto `main` preserving `docs/implementation/hpc/h1-host-inventory-preflight.md`.

- [x] **1. Author Versioned H1 Schema & Supported Linux/Arch Fixture Matrix**
  - Add `registry/schema/hpc/host-inventory.schema.json` (Draft 2020-12, `schema_version = "hpc.v1"`).
  - Add fixture matrix under `tests/fixtures/hpc/h1/`: Debian 13 (`amd64` and `arm64`), Ubuntu 24.04 (`amd64`), Rocky 9 (`selinux`), Fedora 41, Arch Linux, Alpine Linux (`musl`), plus adversarial fixtures (missing commands, `EACCES` permission denial, stale probe timestamp, unsupported rootless user-ns / NFS controller DB storage).

- [x] **2. Implement Pure Read-Only Host Inventory & Preflight Engine (`environment-engine::hpc_preflight`)**
  - Depend on `hpc-contracts` in `core/rust/crates/environment-engine/Cargo.toml` (reusing `MeasuredQuantity`, `ResourceQuality`, `CpuArch`, `HostRole`, `PROTOCOL_VERSION`).
  - Implement `core/rust/crates/environment-engine/src/hpc_preflight.rs` with pure `evaluate_host_preflight(&HostPreflightProbeInput, role, max_age_secs, now)` and live `collect_host_preflight_read_only(role, now)` reusing existing `environment_engine` OS/arch/hardware/runtime probes with zero host writes or privilege escalation.
  - Enforce fail-closed diagnostics for unsupported cgroups, missing user namespaces, unavailable rootless Podman, NFS/network FS on controller SQLite DB path, missing OpenPBS prerequisites, `PermissionDenied`, missing commands, and stale timestamps.
  - Add Rust unit tests covering all x86_64/ARM64 distro fixtures, missing commands, permission denial, stale data, unsupported host capabilities, and verifying zero filesystem mutation.

- [x] **3. Expose CLI (`cuprum hpc inventory` & `cuprum hpc preflight`) & Docs**
  - Wire read-only `cuprum hpc inventory [--json] [--role control|execution|login]` and `cuprum hpc preflight [--json] [--role control|execution|login]` in `core/rust/crates/cuprum-cli/src/lib.rs` (preserving existing CLI/IPC commands cleanly).
  - Document supported versions, diagnostics, failure behavior, and operational limits in `docs/architecture/hpc-host-preflight.md`.

- [x] **4. Add Python Schema/CLI Verification, Update PR #13 & Verify CI**
  - Add `tests/test_hpc_h1_inventory.py` validating Draft 2020-12 schema and H1 fixture matrix.
  - Update Conductor track metadata (`conductor/tracks.md` and `plan.md`).
  - Run `cargo fmt --check`, `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`, `cargo test --locked --workspace`, `validate_registry.py`, and `pytest -ra tests/test_hpc_h0_contracts.py tests/test_hpc_h1_inventory.py`.
  - Push `hpc/h1-host-inventory-preflight`, retarget PR `#13` base to `main`, mark ready (`gh pr ready 13`), and confirm all GitHub CI checks pass before moving to PR `#14` (`H2`).
