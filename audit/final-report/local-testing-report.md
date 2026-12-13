# Cuprum Local Testing & 16-Subsystem Verification Report

**Audit Baseline Commit**: `main` @ `34071b2`
**Principle**: Skipped or mocked tests are NEVER counted as live verification. Only behavior executed against real binaries/OS probes on Windows 11 and Debian 13.5 WSL2 is marked verified live.

---

## 1. Automated Test Suite Baseline (`34071b2`)

| Test Run | Environment | Result | Notes & Skips |
|---|---|---|---|
| `cargo test --workspace` | Windows 11 (`x64`) | **43 passed, 0 failed** | `18` crates (`32` unit, `11` integration) |
| `cargo test --workspace` | Debian 13.5 (`x86_64`) | **43 passed, 0 failed** | Executed inside `/mnt/d/cuprum/core/rust` |
| `pytest tests -rs -v` | Windows 11 | **28 passed, 4 skipped** | Skipped: Linux installer sandbox, WSL2 DPAPI bridge, live Drive OAuth, live Colab |
| `pytest /mnt/d/cuprum/tests -rs -v` | Debian 13.5 | **28 passed, 4 skipped** | Skipped: Windows `.NET` signature check, Named Pipe check, live Drive OAuth, live Colab |
| `pytest interfaces/python/tests` | Unit Suite (`6` files) | **27 unit functions** | Mocked unit coverage for OAuth/Drive/Colab models |

### Test Reliability Hazards Identified (Agent 7)
1. `3` orphaned `.pyc` caches remain under `tests/unit/__pycache__/` with missing source `.py` files.
2. `cuprumd` ready-banner race (`ipc-server/src/main.rs:73-88`): integration tests connect without polling socket creation.
3. Hardcoded `/tmp/cuprum_pytest_podman` and shared `/run/cuprum/cuprum.sock` / `/mnt/d/Electronics/secrets/tokens` risk global state pollution across test runs.

---

## 2. Part D — 16-Subsystem Live & Code Verification Matrix

| # | Subsystem | Verification Status | Observed Evidence & Reproduced Result |
|---|---|---|---|
| 1 | **Windows host / WSL detection** | **Verified Live** | Windows `10.0.29716.0`, WSL `3.1.0.0`, `Debian` WSL2 registered on `C:` (`raw-debian-probe.txt`) |
| 2 | **Debian 13 verification** | **Verified Live** | `Debian GNU/Linux 13.5 (trixie)`, kernel `6.18.64.2-microsoft-standard-WSL2`, systemd active |
| 3 | **Workspace discovery & init** | **Verified Live** | `CUPRUM_HOME=/mnt/d/cuprum` valid; fails on standalone tarballs missing `.git`/`Cargo.toml` (`ARCH-001`) |
| 4 | **Rootless Podman execution** | **Verified Live (Direct CLI)** | `podman 5.4.2` pulled & ran `alpine:3.20` rootless (`live-debian-tests.txt`); **Defect**: image store on `C:` VHDX, and Rust `start_job` never invokes Podman |
| 5 | **Buildah container builds** | **Verified Live (Minimal Probe)** | `buildah 1.39.3` built 3-line probe image cleanly (`live-debian-tests.txt`); `11` engineering `environments/*/Containerfile` builds **Untested / Fail binary completeness (`C-01`)** |
| 6 | **On-demand tool installation & reuse** | **Partially Verified (Failed Invariant)** | Two split-brain paths (`ARCH-002`); `cuprum tool install` falsely marks `22+` absent tools installed & writes `"debian-trixie"` version (`NEW-03`) |
| 7 | **14-day version discovery (`systemd`)** | **Verified Partially** | `cuprum-version-check.timer` active (`14d`, `Persistent=true`); metadata-only invariant confirmed in code; live sweep hits 15s IPC timeout (`D-02`) & GitHub 60/hr limit |
| 8 | **Startup update notifications** | **Reproduced Defect** | `cuprum notifications` suppresses banner unless `--banner` flag supplied (`NEW-05`); `discovery_store.rs:94` queries wrong column |
| 9 | **Hardware & GPU detection** | **Reproduced Defect Live** | `nvidia-smi` confirms `RTX 5050` (`8151 MiB`, `CUDA UMD 13.4`); `cuprumd.service` reports `"gpu": null` without `/usr/lib/wsl/lib`, and `"cuda_version": null` (`NEW-01`) |
| 10 | **Workload analysis** | **Unit-Tested Only (Partial)** | Analyzes `16/138` tools; `.unwrap_or(0.0)` zeroes unpopulated estimates; `gpu_required: false` across all `138` catalog tools (`NEW-04`) |
| 11 | **Local vs Colab execution policy** | **Reproduced Stub Live** | Policy validation passes; `start_job` emits 5 instant synthetic stream events (`20->65->90->success`) without spawning containers (`D-03`) |
| 12 | **Job cancellation** | **Reproduced Defect Live** | `cancel_job` returns `"cancelled"` in SQLite (`part-d-reproductions.txt`), but never kills child PIDs (`D-04`) |
| 13 | **Session backup & restore** | **Verified Live (Isolated Sandbox) + Security Gaps** | Created & restored `cuprum_backup_*.tar.gz` in `/tmp/cuprum-partd-ws` (`part-d-reproductions.txt`); code audit revealed `D-05` / `SEC-06` SQLite path & integrity gaps |
| 14 | **Google OAuth & Drive access** | **Blocked (No Live OAuth Token)** + **Code Defects** | Daemon returned missing OAuth creds (`part-d-reproductions.txt`); static adapter calls fail (`TypeError`, stateless `DriveAdapter`, `0777` DrvFs fallback) |
| 15 | **Google Drive bidirectional sync** | **Blocked (No Live OAuth Token)** + **Code Defects** | `PY-DRV-001`..`005` prevent live bridge execution cleanly (`DriveFolderNotFoundError`, non-atomic PATCH, caller-SHA spoof) |
| 16 | **Google Colab CLI integration** | **Reproduced Offline / Blocked Live** | Live `google-colab-cli 0.8.1` lacks `auth` subcommand (`live-debian-tests.txt`); `google_colab.authenticate` rejected by Rust allowlist (`SECURITY_ERROR`) |
