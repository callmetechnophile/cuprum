# Independent Adversarial Verification Report

**Prepared by**: Agent 8 (`Independent Adversarial Reviewer`)
**Methodology**: Cross-examined every finding from Agents 1–7 and live Debian/Windows probes directly against source files in `d:\cuprum` and captured evidence logs ([raw-debian-probe.txt](file:///d:/cuprum/audit/local-environment/raw-debian-probe.txt), [live-debian-tests.txt](file:///d:/cuprum/audit/evidence/live-debian-tests.txt), [part-d-reproductions.txt](file:///d:/cuprum/audit/evidence/part-d-reproductions.txt)).

---

## 1. Production-Readiness Verdict

**VERDICT: NOT PRODUCTION-READY (BLOCKED).**
All Critical and High defects spanning runtime job execution (`D-01`..`D-04`), standalone release packaging (`ARCH-001`), backup integrity/SQLite path safety (`D-05`), container verification (`C-01`), OAuth/Drive/Colab bridge wiring (`PY-OAUTH-001`..`003`, `PY-DRV-001`), GPU/CUDA detection (`NEW-01`), and installer security (`SEC-01`..`SEC-03`, `SEC-06`, `SEC-08`) must be resolved before release.

---

## 2. Claims Confirmed With Verified Direct Evidence

- **Stubbed Execution & Synthetic Progress (`D-03`)**: Confirmed in [cuprum-core/src/lib.rs](file:///d:/cuprum/core/rust/crates/cuprum-core/src/lib.rs#L435-L509) (`run_local_podman_job` has `0` callers), [ipc-server/src/lib.rs](file:///d:/cuprum/core/rust/crates/ipc-server/src/lib.rs#L168-L263), and live output (`5` synthetic events without launching Podman).
- **Subprocess Pipe Deadlock (`D-01`) & Tokio Mutex Starvation (`D-02`)**: Confirmed in [container-manager/src/lib.rs](file:///d:/cuprum/core/rust/crates/container-manager/src/lib.rs#L73-L129) and [ipc-server/src/lib.rs](file:///d:/cuprum/core/rust/crates/ipc-server/src/lib.rs#L27-L273).
- **Standalone Tarball Unusable (`ARCH-001`)**: Confirmed in [package-release.sh](file:///d:/cuprum/distribution/common/package-release.sh#L46-L58) and [cuprum-version-check.service](file:///d:/cuprum/installer/systemd/cuprum-version-check.service#L9-L11).
- **False `"installed"` Tool State (`C-01`) & Proprietary Bypass**: Confirmed in [installation_resolver.rs](file:///d:/cuprum/core/rust/crates/tool-library/src/installation_resolver.rs#L99-L145) and [tool_metadata.rs](file:///d:/cuprum/core/rust/crates/tool-library/src/tool_metadata.rs#L14-L26).
- **DrvFs `0777` Token Exposure & OAuth/Drive/Colab Bugs**: Confirmed via live `stat` ([live-debian-tests.txt](file:///d:/cuprum/audit/evidence/live-debian-tests.txt#L234-L246)), live `colab -h` (`L160-L231`), and [external_adapter.py](file:///d:/cuprum/adapters/external_adapter.py#L76-L264).

---

## 3. Challenged, Reconciled & Downgraded Claims

| Claim Challenged | Original Classification | Independent Resolution | Evidence Basis |
|---|---|---|---|
| `backup.rs` tar traversal positive | Clean Positive (Agent 6) | **Rejected as Overstated** | Blocks tar symlinks, but Pass 1/2 skips extra unlisted entries, overwrites duplicate entries, follows pre-existing target symlinks (`canonicalize` omitted), and restores DB to `metadata/` instead of `registry/` (`D-05`). |
| `PY-COLAB-001` (`colab auth` invalid command) | Critical (Agent 3) | **Scoped -> High** | `cuprum-core/src/external_adapter.rs:235-246` already rejects `google_colab.authenticate` (`SECURITY_ERROR` reproduced live), protecting daemon callers until fixed and allowlisted together. |
| `export_tool_catalog.py` adapter mismatch | 1 tool (`python_sci_stack`) | **Expanded -> 5 tools** | `tool_metadata.rs:102-109` maps `python_sci_stack` (`"pypi"`) AND 4 `"debian_apt"` tools (`arm_gnu_toolchain`, `make`, `texlive`, `sqlite`) to `None`. |
| `version_resolver.rs` CalVer bug | Theoretical edge case | **Confirmed Buggy** | `version_resolver.rs:173-233` evaluates `"2025.09.10"` (`[2025, 9, 10]`) < `"20250910"` (`[20250910]`) due to mismatched segment counts. |
| `DEFAULT_REQUEST_TIMEOUT_MS = 15s` behavior | Cancels slow commands | **Clarified Non-Preemptive** | Because Tokio mutex holds synchronous blocking code without `spawn_blocking`, `timeout(15s)` returns caller error while the synchronous child/HTTP task keeps blocking `Arc<Mutex<CuprumEngine>>`. |

---

## 4. Seven Newly Discovered Gaps (Missed by Initial Agents)

1. **`NEW-01` (High — Live GPU/CUDA Blindness)**: [environment-engine/src/lib.rs](file:///d:/cuprum/core/rust/crates/environment-engine/src/lib.rs#L373-L428) fails under `systemd` (`gpu: null`) because `/usr/lib/wsl/lib` is absent from `PATH`, and searches `"CUDA Version:"` rather than `"CUDA UMD Version:"`, returning `cuda_version: null` on RTX 5050 (`615.78.05` / `CUDA UMD 13.4`).
2. **`NEW-02` (High — CI Workflow Defects)**: [release.yml](file:///d:/cuprum/.github/workflows/release.yml#L46-L162) runs `pytest tests -rs` expecting live `/run/cuprum/cuprum.sock` on bare `ubuntu-24.04` runners and suppresses missing signature failures via `gh release create ... *.sig || true`.
3. **`NEW-03` (High — `"debian-trixie"` Poisoned Version)**: [installer.rs](file:///d:/cuprum/core/rust/crates/cuprum-core/src/installer.rs#L282) and `installation_resolver.rs:134` write `"debian-trixie"` when `latest_stable` is `null`, causing all subsequent version checks to evaluate `Inconclusive`.
4. **`NEW-04` (High — Workload Analyzer Zeroed Estimates)**: Only `16` of `138` tools have workload profiles; `total_expected_storage_mb` uses `.unwrap_or(0.0)`, silently zeroing unknown container/install sizes; `gpu_required` is `false` for all `138` tools in `electronics-tools.json`.
5. **`NEW-05` (Medium — Notification Suppression)**: [cuprum-cli/src/main.rs](file:///d:/cuprum/core/rust/crates/cuprum-cli/src/main.rs#L14) suppresses notification printing on `cuprum notifications` unless `--banner` is explicitly supplied.
6. **`NEW-06` (Medium — Multi-Account DB Keying & Redaction Gap)**: [drive.rs](file:///d:/cuprum/core/rust/crates/cuprum-core/src/drive.rs#L147-L991) omits `account_email` from `drive_sync_entries` / `drive_sync_checkpoints` / conflict tables, and `ensure_no_secret_fields` omits `code_verifier`, `authorization_code`, `api_key`, and `picker_api_key`.
7. **`NEW-07` (Medium — Hardcoded Podman Storage Check)**: [environment-engine/src/lib.rs](file:///d:/cuprum/core/rust/crates/environment-engine/src/lib.rs#L322-L331) checks static `/mnt/d/Electronics/podman/storage` rather than querying `podman info --format '{{.Store.GraphRoot}}'`, missing that live rootless Podman uses C: VHDX.
