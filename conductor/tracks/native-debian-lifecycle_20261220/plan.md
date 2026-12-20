# Implementation Plan — Native Debian Host Lifecycle Qualification

## Phase 1 — Baseline Preservation & Signed Qualification Bundles (Section 1 & Prep)
- [x] **1.1** Capture a timestamped, SHA-256-verified backup of existing `/mnt/d/Electronics` DBs/configs, `~/.config/cuprum/`, `/usr/local/bin/{cuprum,cuprumd}`, and `/etc/systemd/system/cuprum*` inside `/mnt/d/Packages/cuprum-lifecycle-qual/pre-qual-backup/`.
- [x] **1.2** Record full host, Git, systemd, Podman, and source-code baseline into `/mnt/d/Packages/cuprum-lifecycle-qual/evidence/baseline/`.
- [x] **1.3** Build release binaries (`cargo build --locked --release -p ipc-server --bin cuprumd -p cuprum-cli --bin cuprum`) and package two signed qualification bundles using `distribution/common/package-release.sh`:
  - `v0.1.3-qual.1` (initial install candidate)
  - `v0.1.3-qual.2` (upgrade candidate, plus a tampered archive for signature/checksum rejection).

## Phase 2 — Live Debian Lifecycle Qualification Execution (Sections 2–9)
- [x] **2.1 Fresh Installation (Section 2):** Run `distribution/linux/install.sh` cleanly into disposable `/mnt/d/Packages/cuprum-lifecycle-qual/ws-main` (`--non-interactive --skip-packages` or full package verify if apt packages already present, testing non-root + scoped sudo for `/usr/local/bin` & systemd units); verify binaries, permissions, directories, 4 SQLite DBs, systemd units, shell integration, and run `cuprum --version`, `cuprum --activate`, `cuprum status`, `cuprum doctor`.
- [x] **2.2 Daemon & IPC Qualification (Section 3):** Execute daemon start/shutdown, repeated `cuprum --activate`, concurrent `cuprum --activate` swarm (8 parallel), socket connect/disconnect, permission check (`0600` socket / `0750` dir), `SIGKILL` stale-socket recovery, systemd `Restart=on-failure`, offline CLI behavior, and concurrent RPC calls (`create_project`, `list_projects`, `get_status`).
- [x] **2.3 SQLite & Persistent Data Integrity (Section 6):** Verify `WAL`, `foreign_keys`, schema versions (`11`), lock contention, `PRAGMA integrity_check` across all 4 DBs, real `cuprum backup` & `restore` round-trip, plus sandboxed negative tests against corrupted bytes, future schema versions (`999`), and interrupted transactions/migrations.
- [x] **2.4 Workload Execution (Section 7):** Run RTL verification suite (`icarus_verilog` simulation, `verilator` lint, `yosys` synthesis, `symbiyosys` formal) + representative embedded workload (`freertos`) via `cuprumd` + rootless Podman on disposable qualification project; also test non-zero failing workload exit-code propagation & log/artifact capture.
- [x] **2.5 Real Debian Reboot Recovery (Section 4):** Snapshot pre-reboot metadata, persisted project/tool/job IDs, shut down WSL cleanly via `wsl --terminate Debian`, cold-boot Debian systemd, verify `cuprumd.service` + `cuprum-version-check.timer` active, IPC socket live, and all persisted registry/project/job/config records intact.
- [x] **2.6 Crash & Failure Injection Recovery (Section 5):** Execute `SIGKILL` during active daemon, interrupt active container job (`cancel_job`), kill CLI client mid-IPC request, simulate interrupted installation (`install-checkpoint.json` + `--repair`), incomplete upgrade recovery, stale `.sock`/`.pid`/`.lock` cleanup, and SQLite interrupted transaction rollback; assert zero orphaned containers and zero DB corruption.
- [x] **2.7 Upgrade & Rollback (Section 8):** Run `update.sh` / `install.sh --repair` from `v0.1.3-qual.1` -> `v0.1.3-qual.2` (and `qual.3 -> qual.4`); verify config/projects/DB preservation; test tampered release rejection before executable swap; test interrupted upgrade recovery and rollback behavior.
- [x] **2.8 Uninstallation (Section 9):** Run `distribution/linux/uninstall.sh` without `--purge-data` and verify binary/systemd/IPC/runtime/shell cleanup with preserved `projects/`, `registry/`, `metadata/`, `backups/`, `results/` and `~/.config/cuprum/secrets.env`; then verify `--purge-data --yes` cleanly inside disposable qualification workspace only, and restore pre-qualification state cleanly.

## Phase 3 — Defect Remediation & Re-Qualification (Section 10)
- [x] **3.1** Classify all defects discovered during Phase 2 (`P0`–`P3`) and present/confirm remediation scope if any P0/P1 architectural change goes beyond targeted bug fixes.
- [x] **3.2** Implement targeted fixes for every `P0`, `P1`, and `P2` defect (`F-01`..`F-08` including `F-02b`).
- [x] **3.3** Add automated unit and integration regression tests (`cargo test --locked`), rebuild signed qualification release (`v0.1.3-qual.3` & `v0.1.3-qual.4`), re-run affected native Debian host lifecycle gates to `PASS`.

## Phase 4 — Final Qualification Report & GitHub PR (Deliverables)
- [x] **4.1** Write `reports/qualification/native-debian-lifecycle-report.md` with exact commands, timestamps, commits, `PASS`/`FAIL`/`BLOCKED`/`NOT TESTED` tables, P0–P3 findings, fixes, and verification logs.
- [x] **4.2** Update `conductor/tracks/native-debian-lifecycle_20261220/{metadata.json,plan.md}` and `conductor/tracks.md`.
- [ ] **4.3** Run final local checks (`cargo fmt --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked`, `pytest`), commit clean changes on `qualification/native-debian-lifecycle`, push to GitHub, wait for CI, and open PR against `main` (without merging unless explicitly instructed).

## Model Routing & Fallback Note
- Context-heavy command transcripts remain saved in `/mnt/d/Packages/cuprum-lifecycle-qual/evidence/` so this plan can resume across sessions or quota shifts cleanly from Phase checkpoints.
