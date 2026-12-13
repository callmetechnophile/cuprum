# Technology Stack: Cuprum

| Component | Target Technology | Host Discovery Status (2026-12-13) |
|---|---|---|
| Host OS | Windows 11 | Active |
| Linux Environment | WSL2 (Debian 13 Minimal) | `wsl.exe` present in System32, `C:\Program Files\WSL` absent, `wsl -l -v` errors; only `docker-desktop` in Lxss registry (no Debian 13 installed yet) |
| Installation Root | `D:\Electronics` | Not yet created (~251.7 GiB free on `D:`) |
| Package & Cache Root | `D:\Packages` | Exists (`uv`, `pip`, `npm-cache`, `conda`, `downloads`, etc.) |
| Core Engine | Rust (`1.100.0`, Cargo workspace) | `rustc 1.100.0` / `cargo 1.100.0` installed (`x86_64-pc-windows-gnu` target active, MinGW gcc on PATH) |
| API & CLI | Python | System `python`/`py` broken (`C:\Python314` missing); `uv 0.11.14` installed; Conda Python `3.11.18` at `D:\conda\envs\quantum-lab\python.exe` |
| Installer & Launcher | PowerShell (`5.1+`) | Active |
| Container Runtime / Build | Podman + Buildah | Not installed on Windows host (targeted inside Debian 13 WSL2) |
| Registry Database | SQLite | Available via Rust (`rusqlite` or `sqlite3`) and Python stdlib |
| Registry Manifests | JSON + JSON Schema Draft 2020-12 | `registry/schema/tool-registry.schema.json` |
| Configuration Format | YAML | Structured YAML configs |
| Remote Compute | Google Colab (official CLI / supported APIs) | Requires runtime/auth integration |
| Cloud Synchronization | Google Drive API (OAuth2) | Requires OAuth2 credentials & integration |
| Core IPC | Unix Domain Socket (`/run/cuprum/cuprum.sock`) | Linux/WSL2 UDS (with Windows named-pipe or WSL-bridge strategy documented for cross-host calls) |
| Version Control | Git (`2.56.1`) | Installed |
