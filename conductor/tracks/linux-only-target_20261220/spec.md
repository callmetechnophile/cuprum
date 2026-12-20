# Specification: Linux-Only Build & Execution Target

## 1. Objective

Align the entire Cuprum codebase, CI pipelines, documentation, and Conductor project context with the non-negotiable architectural rule:

> **Cuprum is built exclusively for Linux systems (`target_os = "linux"`).** Non-Linux devices (such as Windows 11 or macOS machines) never run native Windows or macOS Cuprum binaries; they only host or connect to a Linux execution environment (e.g., WSL2 on Windows, or a Linux VM/remote Linux workstation).

## 2. In-Scope Changes

1. **Strip Native Windows Rust Code, Named Pipe IPC, & Windows Crate Dependencies:**
   - Remove `ClientEndpoint::WindowsNamedPipe`, `DEFAULT_WINDOWS_PIPE`, `serve_windows_named_pipe_with_shutdown`, `GetNamedPipeClientProcessId` FFI, and Windows Named Pipe DACL/activation tests from `ipc-server`, `cuprum-cli`, `activation_tests.rs`, and `docs/architecture/ipc-protocol.md`.
   - Remove all native `#[cfg(windows)]` runtime execution/path/browser/keystore/process/disk branches from:
     - `core/rust/crates/container-manager/src/lib.rs`
     - `core/rust/crates/cuprum-cli/src/{activation.rs,lib.rs,terminal/identity.rs}` & `tests/activation_tests.rs`
     - `core/rust/crates/cuprum-core/src/{admin_config.rs,pkg_adapter.rs}`
     - `core/rust/crates/environment-engine/{Cargo.toml,src/architecture.rs,src/lib.rs}` (drop `windows-sys` dependency and `GetDiskFreeSpaceExW`/`IsWow64Process2` branches)
     - `core/rust/crates/ipc-server/src/{lib.rs,main.rs}`
     - `core/rust/crates/registration-server/src/lib.rs`
     - `core/rust/crates/security-manager/src/keystore.rs` (drop native `#[cfg(windows)]` `WindowsDpapi` execution branches while preserving Linux-side `Wsl2WindowsDpapiBridge` if running inside WSL2 Linux)
     - `core/rust/crates/version-discovery-engine/src/scheduler.rs`
   - Enforce a clean compile-time guard (`#[cfg(not(target_os = "linux"))] compile_error!(...)`) in core binaries/crates (`cuprum-core`, `ipc-server`, `cuprum-cli`) so native Windows/macOS builds fail fast with an explicit message explaining that Cuprum builds solely for Linux.
   - Keep `Cargo.lock` synced cleanly with `windows-sys` removed.

2. **Retain Host-Side WSL2 Bootstrapper & Launcher Only (No Native Windows Builds/Tests):**
   - Preserve `distribution/windows/{install.ps1,uninstall.ps1,update.ps1}`, `installer/{configure-wsl.ps1,install.ps1,uninstall.ps1}`, `installer/windows/*.ps1`, `launcher/cuprum.ps1`, and their PowerShell bootstrapper tests (`tests/integration/test_windows_admin_installer.py` and the PowerShell launcher/manifest-verify tests in `tests/integration/test_distribution_installer.py`) strictly as host-side helpers for provisioning and launching Linux (`WSL2`).
   - Remove `cargo build` / `cargo test` on `windows-latest` from `.github/workflows/ci.yml` (`windows-bootstrap-tests`) and `.github/workflows/release.yml` (`verify-windows-before-build`), keeping only PowerShell AST validation and Python WSL2 bootstrapper tests on `windows-latest` (or non-Rust host bootstrapper validation).

3. **Update Documentation, Conductor Context, & Qualification Report:**
   - Update `conductor/product.md`, `conductor/tech-stack.md`, `README.md`, and `docs/architecture/ipc-protocol.md` to explicitly state that Cuprum targets Linux exclusively and never ships native Windows or macOS binaries.
   - Remove the Windows native Rust test section (`6B`) from `reports/terminal-compatibility/debian-qualification-report.md` (and update PR #6 or document the cleanup cleanly).

## 3. Out-of-Scope / Preserved

- Do not delete Linux functionality, Podman/Buildah OCI management, or Debian 13 / multi-distro support.
- Do not delete the Windows-side WSL2 bootstrapper scripts (`distribution/windows/`, `installer/windows/`, `launcher/cuprum.ps1`).
- Do not commit binaries, secrets, or user data.

## 4. Acceptance Criteria

1. Zero `#[cfg(windows)]`, `WindowsNamedPipe`, or `windows-sys` dependencies remain in `core/rust`.
2. Attempting `cargo check` on non-Linux targets (`--target x86_64-pc-windows-gnu` or macOS) fails cleanly with a descriptive `compile_error!`, while Linux builds (`x86_64-unknown-linux-gnu` and workspace tests inside Debian 13) pass completely.
3. `.github/workflows/ci.yml` and `.github/workflows/release.yml` no longer compile or run Rust binaries natively on `windows-latest`, while continuing to validate PowerShell WSL2 bootstrapper scripts cleanly.
4. `conductor/product.md`, `conductor/tech-stack.md`, `README.md`, `docs/architecture/ipc-protocol.md`, and `reports/terminal-compatibility/debian-qualification-report.md` consistently state Linux-only build & execution architecture.
