# Cuprum Consolidated Risk Register

| Risk ID | Defect Ref | Severity | Area | Concise Risk Description | Production Gate |
|---|---|---|---|---|---|
| **R-01** | `D-03` | Critical | Job Execution | `start_job` does not launch Podman; streaming returns synthetic fake progress | Blocker |
| **R-02** | `D-01` | Critical | Subprocess I/O | `container-manager` & `external_adapter` deadlock on >64KB stdout/stderr pipes | Blocker |
| **R-03** | `D-02` | Critical | Daemon / Async | Tokio mutex held over synchronous Buildah/HTTP/tar I/O; 15s timeout aborts discovery | Blocker |
| **R-04** | `ARCH-001` | Critical | Packaging | Release tarball omits `Cargo.toml`, `adapters/`, `interfaces/`, `Containerfile`s & hardcodes `devgenius` | Blocker |
| **R-05** | `C-01` | Critical | Tool Library | Coarse category builds ignore target tool/version & mark `22+` absent tools `"installed"` | Blocker |
| **R-06** | `PY-OAUTH-001/002/003`, `SEC-08` | Critical | Google OAuth | `TypeError` refresh call, discarded PKCE/state/port `0`, & `0777` DrvFs plaintext tokens | Blocker |
| **R-07** | `PY-DRV-001` | Critical | Google Drive | `external_adapter.py` constructs stateless `DriveAdapter`, breaking live sync (`DriveFolderNotFoundError`) | Blocker |
| **R-08** | `D-05`, `SEC-06` | High | Backup & Security | Optional SHA-256, unverified extra tar entries, pre-existing target symlinks, wrong SQLite restore dir | Blocker |
| **R-09** | `SEC-01`, `SEC-02`, `NEW-02` | High | Installer / CI | Unverified `install.sh` download in `install.ps1`, empty `PINNED_RELEASE_CERT_PEM`, CI `\|\| true` masking | Blocker |
| **R-10** | `SEC-03` | High | Windows Launcher | Unescaped `$DebianWorkspaceRoot`/`$ws` in `bash -lc` & `.cmd` `%*` quoting risk | Blocker |
| **R-11** | `SEC-09`, `NEW-06` | High | Multi-User Isolation | `"default"` token profile overwrite & missing `account_email` scoping in `drive.rs` sync tables | Blocker |
| **R-12** | `D-04` | High | Job Control | `cancel_job` updates SQLite only and leaves active PIDs/children alive | Blocker |
| **R-13** | `D-06` | High | Subprocess Safety | Un-timeouted `git ls-remote` without `--`, untimed probes, & orphan child process groups | Blocker |
| **R-14** | `D-07`, `SEC-05` | High | Daemon / IPC | Banner-before-bind startup race & missing Windows Named Pipe remote-reject/DACL | Blocker |
| **R-15** | `ARCH-002`, `NEW-03` | High | Tool Registry | Split-brain install tables & `"debian-trixie"` version string blocking upgrade comparisons | Blocker |
| **R-16** | `PY-COLAB-001`..`004` | High | Google Colab | `colab auth` invalid command, missing `--timeout`, Rich box table parsing bug, `"default"` ID bug | Blocker |
| **R-17** | `PY-DRV-002/003/004` | High | Drive v3 API | Two-step PATCH non-atomicity, caller-SHA spoof return, Picker inline `ACCESS_TOKEN` without `no-store` | Blocker |
| **R-18** | `NEW-01`, `NEW-07` | High | GPU / Environment | Systemd PATH omits `/usr/lib/wsl/lib` (`gpu: null`), `"CUDA UMD Version"` missed, Podman `GraphRoot` unprobed | Blocker |
| **R-19** | `C-02`, `C-03`, `SEC-07` | High | Containers | Unpinned `trixie-slim`, root UID `0`, shared `:latest` tag drift, zero Containerfile runtime tests | Pre-Release |
| **R-20** | `NEW-04` | High | Workload Analyzer | Only `16/138` tools profiled; `.unwrap_or(0.0)` hides unknown sizes; `gpu_required: false` everywhere | Pre-Release |
| **R-21** | GitHub Rate Limit | High | Discovery | `116/138` tools exceed unauthenticated GitHub `60/hr` limit without token/conditional fallback | Pre-Release |
| **R-22** | `ARCH-004`, `ARCH-005` | Medium | Config / Storage | Silent in-memory DB fallback & `storage.conf.template` `/var/lib/containers/storage` replacement bug | Post-Blocker |
| **R-23** | `D-08`..`D-10`, `SEC-04`, `SEC-10`, `SEC-11`, `NEW-05` | Medium | Hardening / UX | Unchecked apt exit codes, unbounded IPC lines, `/favicon.ico` DoS, redaction gaps, `--banner` flag bug | Post-Blocker |
| **R-24** | `D-11`, `ARCH-007`, `PY-BND-003`, `SEC-12` | Low | Cleanup / Hygiene | Dead `adapters/podman/__init__.py`, orphaned `__pycache__`, 9 `scheduler-engine` unwraps, `devgenius` unit file | Cleanup |
