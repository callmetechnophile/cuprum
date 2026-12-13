# Cuprum Remediation Roadmap

**Governance**: Zero production source changes were made during the audit phase. Execution below requires user approval before creating/switching to the remediation branch.

---

## Phase 0 — Security & Execution Blockers (Must Fix First)

1. **Subprocess & Async Concurrency Overhaul (`D-01`, `D-02`, `D-06`, `D-07`)**:
   - Drain `stdout`/`stderr` concurrently on OS reader threads in `container-manager` and `external_adapter.rs` (`D-01`).
   - Offload blocking subprocess/HTTP/tar operations in `ipc-server` to `tokio::task::spawn_blocking`, release `CuprumEngine` locks around slow external I/O, and lift the `15s` cap on `update_check` / `tool_install` / `container_build` (`D-02`).
   - Print `"cuprumd listening on ..."` *after* listener bind, verify socket liveness before unlinking, apply `0750`/`0600` before/at bind, and enable `reject_remote_clients(true)` + owner DACL on Windows Named Pipes (`D-07`, `SEC-05`).
   - Pass `--` + non-`-` URL validation + enforced timeout in `git_ls_remote_tags` and kill child process groups (`D-06`).
2. **Real Container Job Execution & PID Cancellation (`D-03`, `D-04`, `C-03`)**:
   - Wire `CuprumEngine::run_local_podman_job` into `"start_job"` and stream genuine child process output + exit status (`D-03`).
   - Register spawned child PIDs/process groups in `scheduler.active_pids` prior to wait so `cancel_job` kills active jobs reliably (`D-04`).
3. **Backup & Restore Integrity Hardening (`D-05`, `SEC-06`)**:
   - Make `expected_sha256` mandatory (or require signed manifests), reject duplicate or unlisted archive entries, check ancestor `symlink_metadata` / `canonicalize().starts_with()`, stream checksums with `Read::take`, snapshot SQLite via `VACUUM INTO`, and restore consistently to `registry/cuprum_state.sqlite`.
4. **Windows / Linux Installer & Launcher Security (`SEC-01`, `SEC-02`, `SEC-03`, `SEC-04`, `SEC-12`)**:
   - Verify `install.sh.sig` in `install.ps1`, embed non-empty pinned public certs during release builds, fail CI tagged releases cleanly without `|| true`, fix PowerShell-to-WSL quoting & `.cmd` `%*`, and eliminate predictable `/tmp` paths.

---

## Phase 1 — Core Runtime, Registry & Packaging Consolidation

5. **Standalone Packaging & Workspace Resolution (`ARCH-001`, `ARCH-004`, `ARCH-005`)**:
   - Package `adapters/`, `interfaces/python/`, `environments/*/Containerfile*`, and parameterized systemd templates inside release tarballs; decouple `discover_workspace_info` from `.git`/`Cargo.toml` in installed user workspaces.
   - Fix `storage.conf.template` replacement so rootless Podman stores images under `D:\Electronics`, remove dual `installer/` vs `distribution/` config drift, and prevent silent `open_in_memory()` fallbacks in `cuprumd`.
   - Enable SQLite `WAL` mode + `PRAGMA busy_timeout`, fix `discovery_store.rs:94` column query (`installed_version`), and validate `version-discovery.lock` PID liveness (`D-10`).
6. **Split-Brain Tool Library & Container Verification (`ARCH-002`, `C-01`, `C-02`, `C-04`, `NEW-03`)**:
   - Unify `cuprum-core::installer` and `tool-library` on one installation pipeline updating `installed_tools`, `tool_installations`, and `container_images` atomically.
   - Enforce `proprietary_restrictions` everywhere (`export_tool_catalog.py`, `tool_metadata.rs`, `container_build`), execute `tool.execution.verification_command` inside Podman before marking any tool `"installed"`, remove `"debian-trixie"` fallback versions, pin Containerfiles to `@sha256:` with non-root `USER`, and add `--pids-limit`, `--cap-drop=ALL`, `--security-opt=no-new-privileges`.
7. **Live Hardware & GPU Discovery (`NEW-01`, `NEW-07`)**:
   - Include `/usr/lib/wsl/lib` when probing `nvidia-smi` under systemd, parse both `"CUDA Version:"` and `"CUDA UMD Version:"`, detect WSLg X11/Wayland sockets, and query `podman info --format '{{.Store.GraphRoot}}'`.

---

## Phase 2 — Google OAuth, Drive v3 & Colab Live Integration

8. **OAuth2 & Credential Store Repair (`PY-OAUTH-001`..`005`, `SEC-08`, `SEC-09`, `SEC-10`, `SEC-11`, `NEW-06`)**:
   - Fix `external_adapter.py:171` `refresh_access_token` call signature and persist PKCE `code_verifier`/`state` across interactive RPC calls (`build_auth_url` -> `complete_auth`).
   - Disable `0777` DrvFs plaintext fallback (`SEC-08`), use `System32` absolute path for DPAPI bridge or ext4 `0700`/`0600` storage, reject `/favicon.ico` in callback handler, enforce `account_email` scoping across tokens + `drive.rs` tables, and expand token redaction rules.
9. **Google Drive v3 & Colab CLI Repair (`PY-DRV-001`..`005`, `PY-COLAB-001`..`005`, `ARCH-003`)**:
   - Pass connected folder/OAuth state cleanly to `DriveAdapter` (or implement single-file atomic multipart upload with server `sha256Checksum` verification directly in the bridge) and persist all Rust `drive_store` transitions (`authenticate`, `validate_folder`, `initialize_folder`, `sync_bidirectional`).
   - Update `colab_cli_adapter.py` for real `google-colab-cli 0.8.1` flags (`--auth`, `--timeout`, Rich border filtering, `colab new` stdout parsing), remove legacy `ColabAdapter` bypass, remove dead `adapters/podman/`, and clean stale `__pycache__` files.

---

## Phase 3 — Discovery Completeness, Workload Profiles & Verification Gates

10. **Discovery Adapters, GitHub Rate Limits & Notification Banner (`Tool Library` + `NEW-04`, `NEW-05`)**:
    - Fix the `5` `DiscoveryAdapterKind::None` mappings in `export_tool_catalog.py`, handle CalVer normalization, cache ETag/conditional GitHub headers + optional token support to respect `60/hr` limits, fix `cuprum notifications` banner flag, and populate workload/GPU/size metadata across all `138` tools.
11. **Live End-to-End CI & Regression Suite (`NEW-02`, Agent 7)**:
    - Restore isolated socket/temp fixtures for Linux CI, add Rust tests for pipe streaming (>128KB), process-group `cancel_job`, symlink/duplicate backup rejection, GPU parsing, and smoke-build representative `environments/*/Containerfile` recipes.
    - Complete live interactive OAuth tests with a real user account for Google Drive (`drive.file` + Picker + manual folder) and Google Colab (`colab exec`).
