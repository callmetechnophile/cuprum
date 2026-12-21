# Plan: PR #17 (H5) — Cuprum Controller and Node Agents

- [x] **0. Baseline & Branch Alignment**
  - Merge H4 (`PR #16`, `21b40b4`) into `main`.
  - Recreate `hpc/h5-controller-node-agents` cleanly onto `main` preserving `docs/implementation/hpc/h5-controller-node-agents.md`.

- [x] **1. Author `hpc-control-plane` Crate (Controller Service, Node Agent, mTLS, SQLite Store, Bounded Spool)**
  - Register `crates/hpc-control-plane` in `core/rust/Cargo.toml` reusing existing workspace dependencies (`hpc-contracts`, `environment-engine`, `scheduler-engine`, `rusqlite`, `rustls`, `serde`, `serde_json`, `sha2`, `thiserror`, `tokio`, `uuid`, `jiff`).
  - Implement:
    - `store.rs`: Controller SQLite schema (`clusters`, `nodes`, `agent_identities`, `node_capabilities`, `heartbeats`, `command_idempotency`, `revocations`, `audit_events`) enforcing non-NFS `local_block` check, `WAL`, and `PRAGMA foreign_keys = ON`.
    - `mtls.rs`: Real X.509 mTLS transport (`rustls` server client-cert verifier + client identity binding, certificate fingerprint verification, CRL/revocation check, CSR/rotation validation).
    - `controller.rs`: Enrollment/rotation/revocation handlers, heartbeat ingestion, stale node detection (`stale` nodes excluded from allocatable capacity), allowlisted RPC command envelope dispatch with expiry & replay defense, and disconnect/restart state recovery leaving OpenPBS jobs untouched.
    - `agent.rs`: Separate node-agent loop + bounded SQLite telemetry/inventory spool (`MAX_SPOOL_ENTRIES`), reboot-safe `boot_id` + monotonic `sequence_number` tracking, reconnect with backoff, and strictly allowlisted `AgentRpcMethod` executor.
    - Binaries `src/bin/cuprum_controller.rs` and `src/bin/cuprum_agent.rs`.

- [x] **2. Author H5 Integration Tests (mTLS, Multiple Agents, Revocation, Outage, Reboot, Security)**
  - Add end-to-end integration tests in `core/rust/crates/hpc-control-plane/tests/h5_control_plane_tests.rs` testing:
    - Multiple agents authenticating over real loopback mTLS and reporting H1 inventory.
    - Disconnect/reconnect flushing bounded telemetry spool without loss/overflow.
    - Certificate rotation & immediate rejection of revoked/mismatched client certificates.
    - Stale node expiry (never reported allocatable) & node reboot resetting `boot_id` cleanly.
    - Controller restart & outage survival (active OpenPBS job keeps running undisturbed).
    - Rejection of non-allowlisted arbitrary command RPCs, expired envelopes, and replayed idempotency keys.

- [x] **3. Wire CLI Controller Inspection & H5 Documentation**
  - Expose read-only `cuprum hpc controller status` helper or binary `--help` / config validation, leaving workstation UDS IPC (`cuprumd`) untouched.
  - Document controller/agent architecture, mTLS trust model, failure modes, and operational limits in `docs/architecture/hpc-controller-agents.md`.

- [x] **4. Add Python Verification, Update PR #17 & Verify CI**
  - Add `tests/test_hpc_h5_control_plane.py` verifying built binaries (`cuprum_controller --help`, `cuprum_agent --help`), protocol schemas, and workstation UDS isolation.
  - Update `conductor/tracks.md` and `plan.md`.
  - Run `cargo fmt --check`, `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`, `cargo test --locked --workspace`, `validate_registry.py`, and `pytest`.
  - Retarget PR `#17` to `main`, mark ready, commit & push `hpc/h5-controller-node-agents`, and verify GitHub CI passes before moving to PR `#18` (`H6`).
