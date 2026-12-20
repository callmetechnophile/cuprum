# Implementation Plan: Enforce Linux-Only Build & Execution Target

## Phase 1 — Linux-Only Rust Core & IPC Cleanup
- [x] **1.1** Remove `WindowsNamedPipe`, `DEFAULT_WINDOWS_PIPE`, `serve_windows_named_pipe_with_shutdown`, `GetNamedPipeClientProcessId` FFI, and Windows Named Pipe unit/DACL tests from `core/rust/crates/ipc-server/src/{lib.rs,main.rs}`.
- [x] **1.2** Simplify `ClientEndpoint` in `core/rust/crates/cuprum-cli/src/lib.rs` to Unix Domain Socket only (`UnixSocket(PathBuf)`), and remove `#[cfg(windows)]` branches from `core/rust/crates/cuprum-cli/src/{activation.rs,terminal/identity.rs}` and `core/rust/crates/cuprum-cli/tests/activation_tests.rs`.
- [x] **1.3** Remove `windows-sys` from `core/rust/crates/environment-engine/Cargo.toml` (and update `Cargo.lock`), and remove `#[cfg(windows)]` blocks from:
  - `core/rust/crates/environment-engine/src/{architecture.rs,lib.rs}`
  - `core/rust/crates/container-manager/src/lib.rs`
  - `core/rust/crates/cuprum-core/src/{admin_config.rs,pkg_adapter.rs}`
  - `core/rust/crates/registration-server/src/lib.rs`
  - `core/rust/crates/security-manager/src/keystore.rs` (remove native `#[cfg(windows)]` `WindowsDpapi` execution paths while keeping Linux-side `Wsl2WindowsDpapiBridge`)
  - `core/rust/crates/version-discovery-engine/src/scheduler.rs`
- [x] **1.4** Add `#[cfg(not(target_os = "linux"))] compile_error!("Cuprum builds exclusively for Linux systems...");` guards to `cuprum-core`, `ipc-server`, and `cuprum-cli`.

## Phase 2 — CI Workflow & Bootstrapper Separation
- [x] **2.1** Update `.github/workflows/ci.yml` (`windows-bootstrap-tests`) and `.github/workflows/release.yml` (`verify-windows-before-build`) to remove `cargo build` / `cargo test` on `windows-latest`, keeping only PowerShell AST parsing and Python WSL2 bootstrapper/launcher tests (`test_windows_admin_installer.py` + PowerShell tests in `test_distribution_installer.py`).
- [x] **2.2** Review `tests/integration/test_windows_admin_installer.py` and `tests/security/test_adversarial_readiness.py` to ensure no native Windows Rust binary execution is required or expected.

## Phase 3 — Documentation, Conductor Context & Qualification Alignment
- [x] **3.1** Update `conductor/product.md`, `conductor/tech-stack.md`, `README.md`, and `docs/architecture/ipc-protocol.md` to declare Linux as the sole build and execution target (with Windows/macOS strictly acting as host machines running Linux via WSL2/VMs/remote Linux).
- [x] **3.2** Update `reports/terminal-compatibility/debian-qualification-report.md` to remove the native Windows 11 Rust test section (`6B`) so the qualification artifact reflects Linux-only builds accurately.

## Phase 4 — Linux Verification & GitHub Delivery
- [x] **4.1** Run full verification inside Debian 13 (`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked`, and `pytest -ra tests interfaces/python/tests`).
- [x] **4.2** Confirm `cargo check --manifest-path core/rust/Cargo.toml --target x86_64-pc-windows-gnu` (from Windows/cross) triggers the expected `compile_error!` message rather than attempting a Windows build.
- [x] **4.3** Mark track complete in `conductor/tracks.md`, push branch updates / PR as directed, and report verified outputs.
