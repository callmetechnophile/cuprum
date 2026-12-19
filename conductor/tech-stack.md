# Technology Stack: Cuprum

| Component | Target Technology | Host Discovery Status (2026-12-13) |
|---|---|---|
| Build & Execution Target | Linux only (`target_os = "linux"`) | Cuprum builds and runs solely inside Linux (never native Windows or macOS binaries) |
| Optional Windows Host Layer | Windows 11 + WSL2 (Debian 13 / Linux guest) | Windows only hosts WSL2 and runs the PowerShell bootstrapper/launcher |
| Installation Root | `D:\Electronics` | Not yet created (~251.7 GiB free on `D:`) |
| Package & Cache Root | `D:\Packages` | Exists (`uv`, `pip`, `npm-cache`, `conda`, `downloads`, etc.) |
| Core Engine | Rust (`1.100+`, Cargo workspace, Linux-only) | Compiled natively for Linux targets (`x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu`) |
| API & CLI | Python | Linux runtime venv (`/opt/cuprum/venv/bin/python`) for external cloud adapters |
| WSL2 Host Bootstrapper | PowerShell (`5.1+`) | Windows host-only helper to provision and launch Linux inside WSL2 |
| Container Runtime / Build | Podman + Buildah | Installed and executed rootlessly inside Linux |
| Registry Database | SQLite | Available via Rust (`rusqlite` or `sqlite3`) and Python stdlib |
| Registry Manifests | JSON + JSON Schema Draft 2020-12 | `registry/schema/tool-registry.schema.json` |
| Configuration Format | YAML | Structured YAML configs |
| Remote Compute | Google Colab (official CLI / supported APIs) | Requires runtime/auth integration |
| Cloud Synchronization | Google Drive API (OAuth2) | Requires OAuth2 credentials & integration |
| Core IPC | Unix Domain Socket (`/run/cuprum/cuprum.sock`) | Linux-only `SO_PEERCRED`-authenticated UDS (no Windows Named Pipes) |
| Version Control | Git (`2.56.1`) | Installed |
