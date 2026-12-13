# Cuprum Full-System Remediation Plan

- **Branch:** `fix/full-system-remediation` (branched cleanly from `main` @ `abab33c`)
- **Governance:** Bounded Ralph Loop (max 10 iterations), zero synthetic progress or fake success states, strict Rust core vs Python external-adapter ownership.

## Dependency-Ordered Tracks

1. **Workspace Lint & Formatting Baseline (`FMT-01`, `CLIPPY-01`)**
   - Resolve `clippy::identity_op`, `collapsible_if`, `if_same_then_else`, `cloned_ref_to_slice_refs`, `vec_init_then_push`, `io_other_error`, and `too_many_arguments` warnings across all 18 crates.
   - Enforce clean `cargo fmt --all -- --check` across workspace.
2. **Real Async Container Streaming, Cancellation Escalation & Daemon Signals (`STREAM-01`)**
   - Implement incremental line-by-line streaming (`spawn_pipe_reader_streaming`, `execute_command_with_timeout_streaming`, `ContainerManager::execute_podman_plan_streaming`) in `container-manager`.
   - Route live containerized `start_job` (`execute: true` / `command`) requests through real-time NDJSON `mpsc` channel flushing in `ipc-server` (`stream_podman_job_tx`, `handle_stream_rw`), preserving state-transition compatibility for bare `start_job`.
   - Upgrade `ContainerManager::terminate_pid` to `SIGTERM` -> `/proc/<pid>/stat` zombie-aware grace polling -> `SIGKILL` `-pgid` escalation, add `cleanup_local_container` (`podman rm -f`) on cancellation/error/timeout, preserve `Cancelled` state against exit race, and handle Unix `SIGTERM` in `cuprumd` (`main.rs`).
3. **Tool Library Unification, In-Container Verification & Workload Profiles (`TOOL-01`, `WLOAD-01`)**
   - Unify `ContainerManager::verify_tool_in_image` (`--network=none --cap-drop=ALL --security-opt=no-new-privileges`) with first-line version probe extraction and existing local category-image reuse before rebuilding via Buildah.
   - Unify `check_installation` RPC across `tool_installations` and `installed_tools` without letting non-installed rows masquerade as installed; sync `registry.set_installed_version` on updates.
   - Expand canonical `workloads/profiles/tool_profiles.json` from 16 to 138 unique tools across all 11 categories while keeping golden `devsim` calculations exact.
4. **Google Drive Multi-Account SQLite Scoping & Colab CLI Adapter (`DRIVE-01`, `COLAB-01`)**
   - Scope `drive_sync_entries` & `drive_sync_checkpoints` primary keys by normalized lowercase `account_email`, with idempotent SQLite schema migration and cross-account / legacy-migration unit tests.
   - Add `google_colab.authenticate` parity across `external_adapter.rs` and `adapters/external_adapter.py`, plus `colab <subcommand> --help` flag introspection (`--timeout`, `--env`, `--lines`, `--type`, `--all`) in `colab_cli_adapter.py`.
5. **Debian 13 Containerfile Accuracy, Distribution Line Endings & CLI Pipe Hygiene (`CONT-01`, `PACK-01`)**
   - Audit all Containerfile apt packages inside real `debian:trixie-slim` containers; fix invalid/removed package names (`berkeley-abc` -> `yosys-abc`, `prjtrellis` -> `fpga-trellis`, `mlir-tools` -> `mlir-19-tools`, remove missing `magic` and `elmerfem-csc` and reflect source builds in `electronics-tools.json` + regenerated catalog).
   - Enforce LF line endings via `.gitattributes` and normalize `.sh`, `Containerfile`, `Containerfile.optional`.
   - Prevent `BrokenPipe` panics on stdout pipelines in `cuprum-cli` (`write_stdout_line`).
6. **Live Standalone Packaging, Section 14 Debian E2E, Cross-Platform Tests & Adversarial Review (`E2E-01`)**
   - Validate Buildah build of `localhost/cuprum-fpga:latest` on Debian 13, signed standalone tarball install (`install.sh` without `.git`), full 9-stage live Debian E2E (`yosys` + `ghdl` verification, real Yosys synthesis NDJSON stream, cancellation + cleanup, daemon restart SQLite persistence), Windows + Debian test runs, and Agent 9 independent review.
