//! Non-destructive Rust orchestrator for Debian 13 and WSL2 provisioning and dependency verification.
//!
//! Uses structured argument arrays exclusively (`std::process::Command::new`) without shell concatenation.

use crate::config::WorkspaceLayoutConfig;
use container_manager::{execute_command_with_timeout, ContainerError, ContainerManager};
use environment_engine::{discover_host_diagnostics, HostDiagnosticsReport};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::Duration;
use thiserror::Error;

pub const REQUIRED_DEBIAN_PACKAGES: [&str; 14] = [
    "podman",
    "buildah",
    "skopeo",
    "uidmap",
    "passt",
    "slirp4netns",
    "fuse-overlayfs",
    "sqlite3",
    "python3",
    "python3-venv",
    "python3-pip",
    "git",
    "curl",
    "ca-certificates",
];

#[derive(Debug, Error)]
pub enum ProvisionError {
    #[error("I/O error during provisioning: {0}")]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Container(#[from] ContainerError),
    #[error("provisioning blocked by policy: {0}")]
    Policy(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackageStatus {
    pub name: String,
    pub installed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DebianProvisionStatus {
    pub execution_mode: String, // "native_debian" | "wsl2_debian" | "windows_host"
    pub wsl_state: String,
    pub debian_status: String,
    pub host: HostDiagnosticsReport,
    pub required_packages: Vec<PackageStatus>,
    pub missing_packages: Vec<String>,
    pub storage_conf_preview: String,
    pub privileged_action_required: bool,
    pub non_destructive_notes: Vec<String>,
}

fn dpkg_installed(pkg: &str) -> bool {
    if cfg!(windows) {
        return false;
    }
    execute_command_with_timeout(
        "dpkg-query",
        &[
            "-W".to_string(),
            "-f=${Status}".to_string(),
            pkg.to_string(),
        ],
        None,
        &[],
        Duration::from_secs(5),
    )
    .map(|r| r.exit_code == 0 && r.stdout.contains("install ok installed"))
    .unwrap_or(false)
}

pub fn inspect_provision_status(
    repo_root: &Path,
    layout: &WorkspaceLayoutConfig,
) -> Result<DebianProvisionStatus, ProvisionError> {
    let host = discover_host_diagnostics(Some(&layout.workspace_root));
    let execution_mode = if cfg!(windows) {
        "windows_host".to_string()
    } else if host.is_wsl2 {
        "wsl2_debian".to_string()
    } else {
        "native_debian".to_string()
    };

    let mut pkg_statuses = Vec::new();
    let mut missing = Vec::new();
    if !cfg!(windows) {
        for pkg in REQUIRED_DEBIAN_PACKAGES {
            let installed = dpkg_installed(pkg);
            if !installed {
                missing.push(pkg.to_string());
            }
            pkg_statuses.push(PackageStatus {
                name: pkg.to_string(),
                installed,
            });
        }
    }

    let storage_conf_preview =
        ContainerManager::render_storage_conf(repo_root, &layout.workspace_root)?;
    let mut notes = vec![
        "Rust orchestrates Debian provisioning non-destructively; existing WSL distros are never overwritten.".to_string(),
        "ISO direct import into WSL2 is blocked; only verified Debian 13 rootfs archives are permitted.".to_string(),
    ];
    if execution_mode == "native_debian" {
        notes.push("Native Debian detected; WSL2 installation steps skipped.".to_string());
    }

    Ok(DebianProvisionStatus {
        execution_mode,
        wsl_state: host.wsl.state.clone(),
        debian_status: host.wsl.debian_status.clone(),
        host,
        required_packages: pkg_statuses,
        missing_packages: missing.clone(),
        storage_conf_preview,
        privileged_action_required: !missing.is_empty(),
        non_destructive_notes: notes,
    })
}

/// Validates a non-destructive rootfs import path (rejects `.iso` and missing files).
pub fn validate_rootfs_archive_for_wsl(rootfs_path: &Path) -> Result<(), ProvisionError> {
    let ext = rootfs_path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ext == "iso" {
        return Err(ProvisionError::Policy(format!(
            "Cannot import `{}`: direct ISO import into WSL2 is forbidden; provide a verified rootfs archive (.tar.gz / .tar.xz / .wsl).",
            rootfs_path.display()
        )));
    }
    if !rootfs_path.exists() {
        return Err(ProvisionError::Policy(format!(
            "Rootfs archive `{}` does not exist.",
            rootfs_path.display()
        )));
    }
    Ok(())
}

/// Installs missing Debian packages via safe argument array when explicitly authorized by the user.
pub fn install_missing_debian_packages(
    missing_packages: &[String],
    packages_cache_root: &Path,
    explicit_privilege_approval: bool,
) -> Result<serde_json::Value, ProvisionError> {
    if cfg!(windows) {
        return Err(ProvisionError::Policy(
            "Debian APT installation must execute inside Debian/WSL2, not directly on Windows."
                .to_string(),
        ));
    }
    if missing_packages.is_empty() {
        return Ok(
            serde_json::json!({ "installed": [], "skipped": true, "reason": "all_packages_present" }),
        );
    }
    if !explicit_privilege_approval {
        return Err(ProvisionError::Policy(
            "Explicit user privilege approval is required before installing Debian APT packages."
                .to_string(),
        ));
    }

    let cache_arg = format!(
        "Dir::Cache::Archives={}",
        packages_cache_root
            .join("apt-cache")
            .join("archives")
            .display()
    );
    let update_res = execute_command_with_timeout(
        "apt-get",
        &["-o".to_string(), cache_arg.clone(), "update".to_string()],
        None,
        &[("DEBIAN_FRONTEND".to_string(), "noninteractive".to_string())],
        Duration::from_secs(120),
    )?;
    if update_res.exit_code != 0 {
        return Err(ProvisionError::Policy(format!(
            "apt-get update failed (exit {}): {}",
            update_res.exit_code, update_res.stderr
        )));
    }

    let mut filtered_packages = Vec::new();
    for pkg in missing_packages {
        let t = pkg.trim();
        if t.is_empty() || t.starts_with('-') {
            return Err(ProvisionError::Policy(format!(
                "Invalid Debian package identifier `{pkg}`"
            )));
        }
        filtered_packages.push(t.to_string());
    }

    let mut args = vec![
        "-o".to_string(),
        cache_arg,
        "install".to_string(),
        "-y".to_string(),
        "--no-install-recommends".to_string(),
        "--".to_string(),
    ];
    args.extend(filtered_packages.iter().cloned());
    let install_res = execute_command_with_timeout(
        "apt-get",
        &args,
        None,
        &[("DEBIAN_FRONTEND".to_string(), "noninteractive".to_string())],
        Duration::from_secs(300),
    )?;
    if install_res.exit_code != 0 {
        return Err(ProvisionError::Policy(format!(
            "apt-get install failed (exit {}): {}",
            install_res.exit_code, install_res.stderr
        )));
    }
    Ok(serde_json::json!({
        "installed": filtered_packages,
        "exit_code": install_res.exit_code,
        "stdout": install_res.stdout,
        "stderr": install_res.stderr,
    }))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RootlessPodmanHealth {
    pub podman_available: bool,
    pub podman_version: Option<String>,
    pub buildah_available: bool,
    pub buildah_version: Option<String>,
    pub skopeo_available: bool,
    pub skopeo_version: Option<String>,
    pub podman_unshare_ok: bool,
    pub storage_driver: Option<String>,
    pub subuid_configured: bool,
    pub subgid_configured: bool,
    pub healthy: bool,
    pub notes: Vec<String>,
}

fn check_subid_file(path: &str) -> bool {
    let Ok(contents) = std::fs::read_to_string(path) else {
        return false;
    };
    contents
        .lines()
        .map(str::trim)
        .any(|line| !line.is_empty() && !line.starts_with('#') && line.contains(':'))
}

pub fn check_rootless_podman_health() -> RootlessPodmanHealth {
    check_rootless_podman_health_cached(None, None, None)
}

pub fn check_rootless_podman_health_cached(
    pre_podman_ver: Option<&str>,
    pre_buildah_ver: Option<&str>,
    pre_skopeo_ver: Option<&str>,
) -> RootlessPodmanHealth {
    if cfg!(windows) {
        return RootlessPodmanHealth {
            podman_available: false,
            podman_version: None,
            buildah_available: false,
            buildah_version: None,
            skopeo_available: false,
            skopeo_version: None,
            podman_unshare_ok: false,
            storage_driver: None,
            subuid_configured: false,
            subgid_configured: false,
            healthy: false,
            notes: vec![
                "Rootless Podman executes inside Debian 13 WSL2, not directly on Windows."
                    .to_string(),
            ],
        };
    }

    let mut notes = Vec::new();
    let podman_ver = pre_podman_ver.map(str::to_string).or_else(|| {
        execute_command_with_timeout(
            "podman",
            &["--version".to_string()],
            None,
            &[],
            Duration::from_secs(5),
        )
        .ok()
        .filter(|r| r.exit_code == 0)
        .map(|r| r.stdout.trim().to_string())
    });

    let buildah_ver = pre_buildah_ver.map(str::to_string).or_else(|| {
        execute_command_with_timeout(
            "buildah",
            &["--version".to_string()],
            None,
            &[],
            Duration::from_secs(5),
        )
        .ok()
        .filter(|r| r.exit_code == 0)
        .map(|r| r.stdout.trim().to_string())
    });

    let skopeo_ver = pre_skopeo_ver.map(str::to_string).or_else(|| {
        execute_command_with_timeout(
            "skopeo",
            &["--version".to_string()],
            None,
            &[],
            Duration::from_secs(5),
        )
        .ok()
        .filter(|r| r.exit_code == 0)
        .map(|r| r.stdout.trim().to_string())
    });

    let podman_unshare_ok = if podman_ver.is_some() {
        execute_command_with_timeout(
            "podman",
            &["unshare".to_string(), "id".to_string()],
            None,
            &[],
            Duration::from_secs(10),
        )
        .map(|r| r.exit_code == 0)
        .unwrap_or(false)
    } else {
        false
    };
    if podman_ver.is_some() && !podman_unshare_ok {
        notes.push(
            "`podman unshare id` failed; verify /etc/subuid, /etc/subgid, and uidmap.".to_string(),
        );
    }

    let storage_driver = if podman_ver.is_some() {
        execute_command_with_timeout(
            "podman",
            &[
                "info".to_string(),
                "--format".to_string(),
                "{{.Store.GraphDriverName}}".to_string(),
            ],
            None,
            &[],
            Duration::from_secs(10),
        )
        .ok()
        .filter(|r| r.exit_code == 0)
        .map(|r| r.stdout.trim().to_string())
        .filter(|s| !s.is_empty())
    } else {
        None
    };

    let subuid_configured = check_subid_file("/etc/subuid");
    let subgid_configured = check_subid_file("/etc/subgid");
    if !subuid_configured || !subgid_configured {
        notes.push(
            "Missing /etc/subuid or /etc/subgid rootless UID/GID range allocation.".to_string(),
        );
    }

    let healthy = podman_ver.is_some()
        && buildah_ver.is_some()
        && skopeo_ver.is_some()
        && podman_unshare_ok
        && subuid_configured
        && subgid_configured;

    RootlessPodmanHealth {
        podman_available: podman_ver.is_some(),
        podman_version: podman_ver,
        buildah_available: buildah_ver.is_some(),
        buildah_version: buildah_ver,
        skopeo_available: skopeo_ver.is_some(),
        skopeo_version: skopeo_ver,
        podman_unshare_ok,
        storage_driver,
        subuid_configured,
        subgid_configured,
        healthy,
        notes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn required_debian_packages_include_venv_and_container_runtime() {
        assert_eq!(REQUIRED_DEBIAN_PACKAGES.len(), 14);
        assert!(REQUIRED_DEBIAN_PACKAGES.contains(&"python3-venv"));
        assert!(REQUIRED_DEBIAN_PACKAGES.contains(&"python3-pip"));
        assert!(REQUIRED_DEBIAN_PACKAGES.contains(&"podman"));
        assert!(REQUIRED_DEBIAN_PACKAGES.contains(&"buildah"));
        assert!(REQUIRED_DEBIAN_PACKAGES.contains(&"skopeo"));
        assert!(REQUIRED_DEBIAN_PACKAGES.contains(&"uidmap"));
    }

    #[test]
    fn rootless_podman_health_reports_without_panic() {
        let report = check_rootless_podman_health();
        if cfg!(windows) {
            assert!(!report.healthy);
            assert!(!report.notes.is_empty());
        }
    }
}
