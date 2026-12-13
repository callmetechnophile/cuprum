# Agent 8 — Independent Adversarial Verification Report

All findings from Agents 1–7 and live probes (`raw-debian-probe.txt`, `live-debian-tests.txt`, `part-d-reproductions.txt`) were challenged against actual source files in `d:\cuprum`.

## 1. Confirmed Critical & High Findings
- **D-03 / Stubbed Execution**: `start_job` only mutates SQLite state (`cuprum-core/src/lib.rs:435-437`); `run_local_podman_job` (`L443-509`) has zero callers; `process_request_stream` (`ipc-server/src/lib.rs:168-263`) emits 5 static fabricated events after synchronous execution (`part-d-reproductions.txt:13`).
- **D-01 / Pipe Deadlock**: `container_manager::execute_command_with_timeout` (`L73-129`) and `SubprocessPythonAdapter::invoke` (`external_adapter.rs:138-197`) pipe `stdout`/`stderr` and read them only *after* `child.try_wait()` exits.
- **D-02 / Tokio Mutex Starvation & Non-Preempting Timeout**: `ipc-server/src/lib.rs:270-273` holds `tokio::sync::MutexGuard<CuprumEngine>` across synchronous subprocesses (`buildah bud` 600s), blocking `ureq` + `git` + `sleep` discovery loops, and tar I/O without `spawn_blocking`. `DEFAULT_REQUEST_TIMEOUT_MS = 15_000` (`L27, 161`) cannot abort blocking work mid-flight.
- **ARCH-001 / Broken Standalone Release**: `package-release.sh:46-58` omits `core/rust/Cargo.toml`, `adapters/`, `interfaces/python/`, and `environments/*/Containerfile`, breaking `cuprum doctor`, `drive`, `colab`, and `container_build` in standalone installs; `installer/systemd/cuprum-version-check.service:9-11` packages hardcoded `User=devgenius` and `CUPRUM_HOME=/mnt/d/cuprum`.
- **Agent 5 / Coarse Category Builds & Proprietary Bypass**: `LiveContainerProvisioner::build_and_verify_tool` (`installation_resolver.rs:99-145`) runs category `buildah bud` ignoring `target_version`, skips `verification_command`, marks 22+ absent tools `"installed"`, and `CatalogToolRecord` (`tool_metadata.rs:14-26`) drops `proprietary_restrictions`.
- **Agent 3 & 6 / OAuth, Drive & Colab Live Failures**: `external_adapter.py:171` (`refresh_access_token` `TypeError`), `L144-157` (`build_auth_url` discards PKCE/state/uses port 0), `L191` (stateless `DriveAdapter` -> `sync_bidirectional` always fails `L753`), `L76-82` (`0777` DrvFs plaintext fallback in WSL2), and `colab_cli_adapter.py:142-202` (runs non-existent `colab auth`).
- **D-04, D-05, D-07, SEC-01/02/03/05/06/08/09**: Non-functional `cancel_job` (`active_pids` never populated); `backup.rs` optional `expected_sha256` + unverified extra entries + pre-existing target symlinks + wrong restore DB path (`metadata/` vs `registry/`); `cuprumd` stdout-before-bind race & missing Windows Named Pipe ACLs; `install.ps1` downloading `install.sh` without checking `install.sh.sig`; empty `PINNED_RELEASE_CERT_PEM`; unescaped `bash -lc` & `cuprum.cmd` quoting; cross-user `"default"` profile collision.

## 2. Challenged & Refined Findings
- **SEC Clean Claim on `backup.rs` Rejected**: Agent 6 credited `backup.rs` for blocking tar symlinks, but Pass 1/Pass 2 omits extra entry rejection, overwrites duplicate entries, follows pre-existing target symlinks, and restores `cuprum_state.sqlite` to the wrong directory (`D-05` confirmed).
- **`PY-COLAB-001` Scoped (`CRITICAL -> HIGH`)**: While `colab auth` breaks direct Python invocations, `cuprum-core/src/external_adapter.rs:235-246` already rejects `google_colab.authenticate` at the Rust boundary (`part-d-reproductions.txt:18`), preventing daemon execution until allowlisted and repaired together.
- **`python_sci_stack` Adapter Mismatch Expanded**: Not 1, but **5** tools fail adapter mapping in `tool_metadata.rs:102-109` (`python_sci_stack` emits `"pypi"` plus 4 tools emitting `"debian_apt"` in `export_tool_catalog.py:24-27`).
- **CalVer Comparator Confirmed Buggy**: `version_resolver.rs:173-233` compares `"2025.09.10"` (`[2025, 9, 10]`) < `"20250910"` (`[20250910]`) because numeric slices differ in segmentation.

## 3. Newly Discovered Gaps (Missed by Agents 1–7)
1. **NEW-01 (HIGH)**: `environment-engine/src/lib.rs:373-428` misses `/usr/lib/wsl/lib` in systemd PATH (`gpu: null` under `cuprumd.service`) AND searches `"CUDA Version:"` rather than `"CUDA UMD Version:"` (`cuda_version: null` on RTX 5050 driver 615+).
2. **NEW-02 (HIGH)**: `.github/workflows/release.yml:46, 162` fails Linux CI `pytest tests -rs` (`test_live_unix_socket_daemon_integration` assumes `/run/cuprum/cuprum.sock`) and silently masks `gh release create` failures when `*.sig` fails to expand (`|| true`).
3. **NEW-03 (HIGH)**: Installing any tool with `latest_stable: null` records `installed_version = "debian-trixie"` (`installer.rs:282`, `installation_resolver.rs:134`), causing every future `compare_versions("debian-trixie", ...)` to return `Inconclusive` and blocking future updates forever.
4. **NEW-04 (HIGH)**: `workload-analyzer` profiles cover only 16 of 138 tools; `total_expected_storage_mb` uses `.unwrap_or(0.0)` silently zeroing unpopulated container/install sizes; `gpu_required` is `false` for all 138 tools in `electronics-tools.json`.
5. **NEW-05 (MEDIUM)**: `cuprum-cli/src/main.rs:14` disables `--banner` printing on `cuprum notifications` unless `--banner` is also passed.
6. **NEW-06 (MEDIUM)**: `cuprum-core/src/drive.rs:267-289, 697-705, 946-991` omits `account_email` scoping from `drive_sync_entries` / `drive_sync_checkpoints` / conflict tables, and `ensure_no_secret_fields` (`L147-172`) omits `code_verifier`, `authorization_code`, `api_key`, `picker_api_key`.
7. **NEW-07 (MEDIUM)**: `environment-engine/src/lib.rs:322-331` checks hardcoded `/mnt/d/Electronics/podman/storage` rather than `podman info --format '{{.Store.GraphRoot}}'`, missing that live rootless Podman writes to `/home/devgenius/.local/share/containers/storage` on C:.

## 4. Production-Readiness Verdict
**NOT PRODUCTION-READY (BLOCKED)**. Requires remediation of all Critical and High execution, packaging, OAuth/Drive/Colab wiring, backup/restore, and installer-security defects before release.
