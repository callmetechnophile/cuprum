# Verification Audit & Known Limitations

## Verified Components (Tested in This Workspace)

| Component | Verification Method | Observed Status |
|---|---|---|
| JSON Schema Draft 2020-12 (`tool-registry.schema.json`, `tool.schema.json`) | `validate_registry.py` + `pytest` | **Verified** — 11 categories, 137 unique canonical tools (`ANSYS`, `COMSOL`, and host-managed `vscode_server` excluded), synchronized `installation-procedures.md` & `installation-commands.md`, zero `pip install` / `npm install` routes |
| Rootless Podman & Buildah Tool Images (`environments/*/tools/*.Containerfile`) | Live `buildah bud --network=host` + offline `podman run --rm --cgroup-manager=cgroupfs --network=none --cap-drop=ALL --security-opt=no-new-privileges` in WSL2 Debian 13 | **Verified (30 of 32 previously partially-verified tools + `ovito-basic`)** — see `reports/dependency-audit/tool-installation-verification-report.md` |
| Rust Core Workspace (`core/rust/`) | `cargo test --workspace` | **Verified** — compiles cleanly, OVITO edition/license workflow (`schema v7`), batch upgrade topological ordering & `:pre-update` rollback pass |
| Python IPC Framing, Serialization & `CuprumClient` | `pytest` (`test_client_and_roundtrip.py`) | **Verified** with `MockRustTransport` |
| OAuth2 Credential Store & Log Redaction | `pytest` (`test_auth_redaction.py`) | **Verified** |
| Google Drive Sync Guards (Checksums, Retries, Conflicts, No Binaries) | `pytest` (`test_drive_sync.py`) | **Verified** with `MockDriveBackend` |
| Simulation Footprint Analyzer & YAML Profiles | `pytest` (`test_footprint_analyzer.py`) | **Verified** |
| Compute Router Confirmation Gate & Hybrid Workflow Validation | `pytest` (`test_colab_and_routing.py`) | **Verified** with `RoutingMockTransport` |
| Google Colab CLI Adapter Lifecycle & Bootstrap Guards | `pytest` (`test_colab_and_routing.py`) | **Verified** with `MockColabCliRunner` |

## Honest Blockers & Externally Managed / Host-Only Software

1. **`openvaf` (`PARTIALLY VERIFIED`)**: Official `pascalkuthe/OpenVAF` tag `OpenVAF-v23.5.0` ships source-only archives requiring `llvm/Transforms/IPO/PassManagerBuilder.h` (removed after LLVM 16), whereas Debian 13 Trixie provides `llvm-17-dev` through `llvm-22-dev` (tested failing against `LLVM_VERSION_MAJOR=19`).
2. **`pcb_tools` (`PARTIALLY VERIFIED`)**: Upstream `curtacircuitos/pcb-tools` `0.1.6` is PyPI-only without a Debian 13 APT or `conda-forge` package and is incompatible with Python 3.13 / NumPy 2.x (`CONFLICT-05`), while `pip install` is prohibited.
3. **`devsim`, `cace`, `kikit`, `gerbonara`, `openhtf`, `litert`, `apache_tvm` (`requires_validation`)**: PyPI/source-only upstreams with no Debian 13 APT or `conda-forge` binary package available without prohibited `pip install`.
4. **`saleae_logic` (`LICENSE RESTRICTED`)**: `Saleae Logic 2` is distributed as a free-of-charge proprietary binary (`https://www.saleae.com/downloads`) with `redistribution_allowed: false`; never bundled into OCI images, and live USB hardware probes cannot run in offline CI without physical Saleae hardware.
5. **Host Remote-WSL (`vscode_server`)**: Removed from Cuprum's installable/updatable catalog (`138 -> 137`). VS Code manages its server automatically when connecting from Windows via the Remote-WSL extension.
6. **Live Google Drive / Google Colab Network Integrations**: External API unit tests run offline via mocks; live OAuth2/Drive/Colab HTTP calls require user credentials.
