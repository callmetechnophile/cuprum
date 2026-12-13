# Cuprum Final Cross-Platform Test Results (`fix/full-system-remediation`)

All test runs below were executed **after the final code edits** on `fix/full-system-remediation`:

| Check / Suite | Environment | Result | Scope & Notes |
|---|---|---|---|
| `cargo fmt --all -- --check` | Windows 11 | **PASS** (0 diffs) | Verified across all 18 workspace crates. |
| `cargo clippy --workspace --all-targets -- -D warnings` | Windows 11 | **PASS** (0 warnings) | Verified across all libs, binaries, and tests. |
| `cargo test --workspace` | Windows 11 | **49 passed, 0 failed** | All unit, integration (`e2e_pipeline`, `library_tests`, `discovery_tests`), CLI IPC, and SQLite legacy-migration tests. |
| `cargo test --workspace` | Debian 13.5 WSL2 | **50 passed, 0 failed** | Adds Unix-only `terminate_pid_escalates_from_sigterm_to_sigkill_on_trapped_process`; real `fork`/pipe/UDS execution. |
| `cargo build --release -p ipc-server -p cuprum-cli` | Debian 13.5 WSL2 | **PASS** | Produced `/mnt/d/Electronics/cache/rust-target-linux/release/{cuprumd,cuprum}`. |
| `pytest -ra tests` | Windows 11 (`quantum-lab` Py 3.11) | **29 passed, 4 skipped** | Skips: Debian curl sandbox (`OS`), WSL2 DPAPI bridge (`OS`), live Google Drive OAuth & live Colab login (`BLOCKED_EXTERNAL_DEPENDENCY`). |
| `pytest -ra tests` | Debian 13.5 WSL2 (Py 3.13.5) | **28 passed, 5 skipped** | Skips: Windows .NET crypto test (`OS`), Windows Named Pipe (`OS`), WSL2 DPAPI bridge w/o live token, live Google Drive OAuth & live Colab login (`BLOCKED_EXTERNAL_DEPENDENCY`). |
| `pytest -ra interfaces/python/tests` | Windows 11 (Py 3.11) | **28 passed, 1 skipped** | Skip: `AF_UNIX` unavailable on Windows (`test_client_and_roundtrip.py`). |
| `pytest -ra interfaces/python/tests` | Debian 13.5 WSL2 (Py 3.13.5) | **29 passed, 0 failed** | Includes live `AF_UNIX` round-trip client/server test. |
| `validate_registry.py` + `export_tool_catalog.py` | Windows 11 | **PASS** | 11 categories, 138 unique tools validated against Draft 2020-12 schemas. |
| `buildah bud` (`environments/fpga/Containerfile`) | Debian 13.5 WSL2 | **PASS** (`2m15s`) | Built `localhost/cuprum-fpga:latest` (`yosys 0.52-2`, `yosys-abc`, `iverilog 12.0`, `verilator 5.032`, `cocotb 2.1.0`). |
| Signed Standalone Tarball + `./install.sh` (without `.git`) | Debian 13.5 WSL2 | **PASS** | OpenSSL X.509 RSA-2048 signature + SHA-256 verification, isolated workspace `cuprum doctor` (`schema_version: 4`, `tools_loaded: 138`), `cuprum library list \| head -n 10` (`exit 0`). |
| Live Section 14 Debian Container E2E (`section14_live_e2e.py`) | Debian 13.5 WSL2 | **PASS (9/9 stages)** | Live `cuprumd` UDS (`0o600`), `doctor` (`podman 5.4.2`), `yosys` + `ghdl` in-container verification & image reuse (`sha256:257508d8...`), `yosys` Verilog synthesis streaming **136 live stdout NDJSON events (`dt=0.329s`)**, SQLite provenance verification (`cuprum-<job_id>`), running container cancellation + `podman ps` removal, and `SIGTERM` daemon restart state persistence. |
