# Plan: PR #14 (H2) — OpenPBS Single-Host Adapter and Lab

- [x] **0. Baseline & Branch Alignment**
  - Merge H1 (`PR #13`, `05c3c3c`) into `main`.
  - Recreate `hpc/h2-openpbs-single-host` cleanly onto `main` preserving `docs/implementation/hpc/h2-openpbs-single-host.md`.

- [x] **1. Author Version-Pinned OpenPBS Parser Fixtures & Single-Host Lab Definition**
  - Create pinned OpenPBS 23.06 fixtures under `tests/fixtures/hpc/h2/`: `qstat_version.txt`, `qstat_queues.json`, `pbsnodes_single_host.json`, `qstat_jobs_lifecycle.json`, `qstat_finished_failed.json`, `qmgr_print_server.txt`, `malformed_qstat.json`, and `ambiguous_timeout_reconcile.json`.
  - Add reproducible single-host lab files under `labs/openpbs-single-host/`: `Containerfile`, `pbs.conf.template`, `run-lab-smoke.sh`, and `README.md`.

- [x] **2. Implement Safe OpenPBS `SchedulerAdapter` (`scheduler-engine::openpbs`)**
  - Add `hpc-contracts = { path = "../hpc-contracts" }` to `core/rust/crates/scheduler-engine/Cargo.toml` and export `pub mod openpbs` in `scheduler-engine/src/lib.rs` (preserving the existing local SQLite `SchedulerEngine` intact).
  - Implement `OpenPbsAdapter<R: PbsCommandRunner>` with `ProcessPbsCommandRunner` (safe arg vectors, bounded timeout, non-shell execution), strict argument/identity validation (per-user enforcement, no root/shared privileged submission identity), pinned JSON/text parsers, PBS state normalization (`HpcJobState`), timeout & ambiguous-submit recovery via `CUPRUM_IDEMPOTENCY_KEY`, scheduler restart reconciliation, and read-only `qmgr` helpers.
  - Add comprehensive Rust unit tests covering capability/version detection, submit/query/cancel/allocation/reconcile, all raw->normalized state mappings, injection rejection, permission/identity mismatch, timeout recovery, restart recovery, and malformed parser outputs.

- [x] **3. Wire CLI (`cuprum hpc scheduler`) & Document Limits**
  - Add `cuprum hpc scheduler <capabilities|queues|nodes|jobs>` subcommands to `core/rust/crates/cuprum-cli/src/lib.rs` delegating safely to `OpenPbsAdapter`.
  - Write `docs/architecture/hpc-openpbs-adapter.md` documenting pinned OpenPBS versions, security boundaries, failure modes, and operational limits.

- [x] **4. Add Python Verification, Update PR #14 & Verify CI**
  - Add `tests/test_hpc_h2_openpbs.py` verifying fixtures, lab artifacts, CLI integration, and OpenPBS state/JSON contracts.
  - Update `conductor/tracks.md` and `plan.md`.
  - Run `cargo fmt --check`, `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`, `cargo test --locked --workspace`, `validate_registry.py`, and `pytest -ra tests/test_hpc_h0_contracts.py tests/test_hpc_h1_inventory.py tests/test_hpc_h2_openpbs.py`.
  - Retarget PR `#14` to `main`, mark ready, commit & push `hpc/h2-openpbs-single-host`, and verify GitHub CI passes before moving to PR `#15` (`H3`).
