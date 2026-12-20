# Specification — Native Debian Host Lifecycle Qualification

## 1. Purpose

Perform complete native-host lifecycle qualification of Cuprum on the live Debian 13 (Trixie) `x86_64` execution host (`systemd` PID 1 under WSL2), covering:

`Fresh installation -> activation -> workload execution -> reboot -> daemon recovery -> crash recovery -> upgrade -> data-integrity verification -> uninstallation`

All qualification findings and defect classifications (`P0`/`P1`/`P2`/`P3`) must be backed by real command outputs executed on the live Debian host rather than container-only substitutes, mocked tests, or assumption-based claims. Any `P0` or `P1` defects discovered during qualification must be fixed in Rust/shell source code with automated regression tests and re-verified on the Debian host before track completion.

## 2. Safety & User-Data Isolation Boundaries

1. **Preserve pre-existing user installation & projects:** Before testing fresh installation, upgrades, crashes, or uninstallation on `/usr/local/bin` or `/etc/systemd/system`, create a verified snapshot/backup of pre-existing `/mnt/d/Electronics` metadata (`registry/*.sqlite`, `config/`, `~/.config/cuprum/`) and pre-existing `/usr/local/bin/{cuprum,cuprumd}` + `/etc/systemd/system/cuprum*` under `/mnt/d/Packages/cuprum-lifecycle-qual/pre-qual-backup/` so the workstation can be cleanly restored or kept intact at the end.
2. **Disposable qualification workspace & caches:** All qualification artifacts, disposable signed release bundles, ephemeral qualification keys/certs, disposable workspaces, and test DB corruption sandboxes must reside under `/mnt/d/Packages/cuprum-lifecycle-qual/` (`D:\Packages` storage rule).
3. **Protected paths:** Never mutate `/mnt/d/Electronics/projects/` or `~/.config/cuprum/secrets.env` during crash injection, corruption testing, `--purge-data` uninstallation tests, or workload failure tests.

## 3. Section 1 Baseline Findings (Observed)

1. **Host & Execution Environment:** Debian GNU/Linux 13 (`trixie`, `DEBIAN_VERSION_FULL=13.5`), kernel `6.18.64.2-microsoft-standard-WSL2 #1` `x86_64` (`dpkg --print-architecture` = `amd64`), `PID 1 = systemd` (`systemctl` active, `/etc/wsl.conf` has `[boot]\nsystemd=true`).
2. **Toolchain & Containers:** `rustc 1.100.1`, `cargo 1.100.1`, `podman 5.4.2`, `buildah 1.39.3`, `skopeo 1.18.0`; pre-cached local OCI images include `localhost/cuprum-icdesign:latest`, `localhost/cuprum-fpga:latest`, `localhost/cuprum-tool-symbiyosys:latest`, and verified tool containers (`verible`, `symbiyosys`, `esp_idf`, `zephyr_rtos`, `freertos`, `rust_cargo`).
3. **Repository Baseline:** `main` at commit `78eeb5421413b3d27aa2e6294e046d3cfe3d4924fe545363da3a273562fe881a`; clean working tree before creating `qualification/native-debian-lifecycle`.
4. **Installed Host Baseline:** `/usr/local/bin/cuprum`, `/usr/local/bin/cuprumd`, active systemd units `cuprumd.service` (`Restart=on-failure`, `RestartSec=2`, `RuntimeDirectory=cuprum`, `RuntimeDirectoryMode=0750`), `cuprum-version-check.service`, `cuprum-version-check.timer`, live Unix socket `/run/cuprum/cuprum.sock`.
5. **Initial Architectural Observations to Qualify & Potentially Remediate:**
   - **Shell integration (`install.sh` vs `uninstall.sh`):** `distribution/linux/uninstall.sh` removes `/etc/profile.d/cuprum.sh`, whereas `distribution/linux/install.sh` does not install `/etc/profile.d/cuprum.sh` (confirmed missing on host: `/etc/profile.d/cuprum.sh: No such file or directory`).
   - **SQLite integrity & pragma consistency across the 4 databases (`cuprum.sqlite`, `cuprum_jobs.sqlite`, `cuprum_drive.sqlite`, `cuprum_state.sqlite`):**
     - `cuprum-core/src/migrations.rs` runs `let _ = conn.execute_batch("PRAGMA busy_timeout = 5000; PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;");` without enforcing `PRAGMA foreign_keys = ON;` and without verifying `PRAGMA integrity_check` or rejecting corrupted `cuprum_state.sqlite` / future incompatible schema versions cleanly.
     - `scheduler-engine/src/lib.rs` (`SchedulerEngine::open`) and `registry-engine/src/lib.rs` (`RegistryStore::from_registry`) open SQLite connections without `PRAGMA journal_mode = WAL`, `PRAGMA busy_timeout = 5000`, `PRAGMA foreign_keys = ON`, or integrity validation on open.
   - **Upgrade rollback mechanism (`install.sh` / `update.sh`):** Verify whether failed/interrupted upgrades leave an incomplete checkpoint (`install-checkpoint.json`) and whether previous binaries/unit files/DBs are atomically backed up or restored on mid-upgrade failure or whether rollback is unsupported/requires implementation.

## 4. Qualification Scope & Classification Policy

Every check across Sections 2–9 must record an explicit status from `{PASS, FAIL, BLOCKED, NOT TESTED}`:

- **Fresh Installation:** Signed release bundle via `distribution/common/package-release.sh` -> `distribution/linux/install.sh` -> verify architecture, binary paths/permissions, runtime & persistent dirs, 4 SQLite DBs, systemd units, IPC socket, shell integration, `cuprum --version`, `cuprum --activate`, `cuprum status`, `cuprum doctor`, non-root/scoped sudo scope.
- **Daemon & IPC Qualification:** Start/shutdown, idempotent repeated activation, concurrent activation lock race, IPC connect/disconnect, stale socket/PID cleanup after `SIGKILL`, `0600` socket permissions, `0750` `/run/cuprum` permissions, systemd `Restart=on-failure` restart, offline client error handling, multi-CLI concurrency against `cuprumd`.
- **Reboot Recovery:** Real cold boot (`wsl --terminate Debian` + fresh `PID 1 = systemd` check via `uptime -s`), verify `cuprumd.service` & `cuprum-version-check.timer` return active, `/run/cuprum/cuprum.sock` recreated, DBs & persisted projects/tools/jobs/config intact.
- **Crash & Recovery Testing:** `SIGKILL` daemon + restart; interrupt running Podman-backed job + verify terminal job status & zero orphaned containers; abrupt CLI disconnect mid-IPC; interrupted install (`CUPRUM_TEST_FAIL` / kill mid-install) + `--repair`; incomplete upgrade simulation; stale lock/socket/PID files; interrupted SQLite transaction/migration rollback.
- **SQLite & Persistent Data Integrity:** Verify `WAL`, `foreign_keys`, transaction rollback, lock contention, `PRAGMA integrity_check` across all 4 DBs, `cuprum backup create`/`restore` (`cuprum.backup` SHA-256 + integrity verification), future/incompatible schema version rejection, corrupted DB safe rejection without silent overwrite.
- **Workload Execution:** Execute real RTL workloads (simulation, lint, synthesis, formal verification — reusing `workloads/examples/rtl_verification` + `run-through-cuprum.py` with disposable project, plus an embedded workload e.g. `rust_cargo` / `esp_idf` if tool containers are ready) via live `cuprumd` + rootless Podman, plus explicit failure propagation test.
- **Upgrade & Rollback:** Signed upgrade from `vN` to `vN+1`, verify preserved config/projects/registry/tool state, schema migration, corrupted/unsigned archive rejection before binary replacement, interrupted upgrade safety, and actual upgrade rollback verification.
- **Uninstallation:** `distribution/linux/uninstall.sh` safe mode (preserving `projects/`, `registry/`, `metadata/`, `backups/`, `results/` and unrelated files) plus clean purge mode against disposable workspace only.
- **Defect Remediation:** Triage findings into `P0`–`P3`, implement fixes for all `P0` and `P1` defects with Cargo regression tests, rebuild/re-package/re-qualify, generate `reports/qualification/native-debian-lifecycle-report.md`, push branch `qualification/native-debian-lifecycle`, and open PR to `main`.
