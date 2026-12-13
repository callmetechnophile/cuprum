# Cuprum Blocked & External-Dependency Items

The following items cannot be completed or live-verified end-to-end autonomously because they require interactive user credentials, cloud billing/quotas, or non-redistributable vendor software:

1. **`EXT-01` — Live Interactive Google OAuth2 / Drive Folder Integration (`BLOCKED_EXTERNAL_DEPENDENCY`)**
   - **Location:** `tests/integration/test_live_external_checks.py` (`test_live_google_drive_integration`)
   - **Reason:** Requires an interactive browser OAuth consent flow against a personal Google account and live `CUPRUM_GOOGLE_OAUTH_CLIENT` / `CUPRUM_TEST_DRIVE_FOLDER` configuration.
   - **Verified Locally:** PKCE generation, state validation, loopback callback parsing, Windows DPAPI + WSL2 bridge (`powershell.exe`), folder ID/URL parsing, read/write capability verification, bidirectional sync conflict (`keep_both`) preservation, and multi-account SQLite isolation all passed against local/mocked Drive v3 backends and Rust SQLite.

2. **`EXT-02` — Live Google Colab Cloud Runtime Execution (`BLOCKED_EXTERNAL_DEPENDENCY`)**
   - **Location:** `tests/integration/test_live_external_checks.py` (`test_live_google_colab_integration`)
   - **Reason:** `google-colab-cli 0.8.1` is verified installed inside Debian 13.5 WSL2 (`/opt/cuprum/venv/bin/colab`), and `colab --help` + subcommands are detected, but creating/running a live cloud Colab session requires interactive user browser login (`colab new` / cached user credentials).
   - **Verified Locally:** Version-aware command construction, `--help` capability & flag gating, auth-failure mapping, session interruption handling, and Rust `is_permitted_external_operation` boundary passed.

3. **`EXT-03` — Upstream Source-Build Tools Not Packaged in Debian 13 Trixie Main**
   - **Affected Tools:** `elmer_fem` (`elmerfem-csc` absent from Debian 13 main apt), `magic_vlsi` (`magic` has no Debian 13 main installation candidate), plus `moose`, `sky130_pdk`, `gf180mcu_pdk`, `asap7_pdk`, `openroad_flow_scripts`, `prjxray`, `flatcam`, `freertos`, `openvaf`, `surelog`.
   - **Status:** Marked honestly as `requires_validation` with `install_command: null` rather than shipping failing `apt-get` commands.

4. **`EXT-04` — Externally Managed & Proprietary Software**
   - **Excluded / External Tools:** `ansys`, `comsol` (explicitly excluded externally managed), `saleae_logic`, `vscode_server`, and Pro tiers of `ovito` (`redistribution_allowed: false`). Blocked from container redistribution by `ContainerManager`.
