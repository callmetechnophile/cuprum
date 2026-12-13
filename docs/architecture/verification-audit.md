# Verification Audit & Known Limitations

## Verified Components (Tested in This Workspace)

| Component | Verification Method | Observed Status |
|---|---|---|
| JSON Schema Draft 2020-12 (`tool-registry.schema.json`) | `validate_registry.py` + `pytest` (`test_registry_schema.py`) | **Verified** — 11 categories, 138 unique tools, ANSYS/COMSOL excluded |
| 15-Crate Rust Workspace (`core/rust/`) | `cargo test --workspace` (including `e2e_pipeline.rs`) | **Verified** — compiles with 0 warnings, all Rust unit & E2E tests pass |
| Python IPC Framing, Serialization & `CuprumClient` | `pytest` (`test_client_and_roundtrip.py`) | **Verified** with `MockRustTransport` |
| OAuth2 Credential Store & Log Redaction | `pytest` (`test_auth_redaction.py`) | **Verified** |
| Google Drive Sync Guards (Checksums, Retries, Conflicts, No Binaries) | `pytest` (`test_drive_sync.py`) | **Verified** with `MockDriveBackend` |
| Simulation Footprint Analyzer & YAML Profiles | `pytest` (`test_footprint_analyzer.py`) | **Verified** |
| Compute Router Confirmation Gate & Hybrid Workflow Validation | `pytest` (`test_colab_and_routing.py`) | **Verified** with `RoutingMockTransport` |
| Google Colab CLI Adapter Lifecycle & Bootstrap Guards | `pytest` (`test_colab_and_routing.py`) | **Verified** with `MockColabCliRunner` |
| Modular Category Containerfiles (`environments/*/Containerfile`) | `pytest` (`test_end_to_end_pipeline.py`) | **Verified** file presence, Debian base, and non-proprietary constraints |

## Unverified / Pending Live Runtime Integrations

1. **Debian 13 Minimal WSL2 Distribution**: On the host inspected on 2026-12-13, `wsl -l -v` fails (`The system cannot find the path specified.`) and only `docker-desktop` is present in `HKCU:\Software\Microsoft\Windows\CurrentVersion\Lxss`. Live `configure-wsl.ps1` / `install.ps1` execution inside Debian 13 WSL2 has not been run yet.
2. **Linux Unix Domain Socket (`cuprumd` at `/run/cuprum/cuprum.sock`)**: `serve_unix_socket` is gated with `#[cfg(unix)]` and `test_unix_socket_transport_if_supported` skipped on Windows; live Python-to-Rust UDS communication requires running `cuprumd` inside WSL2 Linux.
3. **Live Podman & Buildah Container Builds**: `podman` and `buildah` are not installed on the Windows host; building and running the 9 `environments/*/Containerfile` images requires WSL2 Debian 13 with Podman/Buildah installed.
4. **Live Google Drive OAuth2 HTTP Calls**: Tested against `MockDriveBackend`; live Google OAuth2 client ID/secret flow and Drive REST upload/download require user OAuth client credentials.
5. **Live Google Colab CLI Execution**: Tested against `MockColabCliRunner`; live Colab runtime provisioning, GPU/TPU detection, and artifact transfer require an authenticated Google Colab CLI session.
6. **Tool Upstream Version Tags & Binary Sizes**: `latest_stable` and `size.*_mb` fields in `electronics-tools.json` remain `null` (`requires_validation`) until measured inside live Debian/Podman containers.

## Known Limitations

- **PowerShell Scripts**: Syntax and structure were authored for Windows PowerShell 5.1+, but live execution (`install.ps1`, `configure-wsl.ps1`) is pending WSL2 Debian 13 availability on the host.
- **Native Windows Python Shim**: The host's default `C:\Python314` shim is broken; local Windows tests run via Conda Python `3.11.18` (`D:\conda\envs\quantum-lab\python.exe`).
