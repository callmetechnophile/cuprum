//! Non-destructive Rust orchestrator for distribution-agnostic Linux and WSL2 provisioning
//! and capability verification.
//!
//! Uses structured argument arrays exclusively (`std::process::Command::new`) without shell concatenation.

use crate::config::WorkspaceLayoutConfig;
use crate::pkg_adapter::{
    host_prerequisite_packages, select_adapter_for_platform, PackageManagerError,
};
use container_manager::{execute_command_with_timeout, ContainerError, ContainerManager};
use environment_engine::{
    discover_host_diagnostics, HostDiagnosticsReport, InitSystemKind, LinuxPlatformReport,
    PackageManagerKind,
};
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
    #[error(transparent)]
    PackageManager(#[from] PackageManagerError),
    #[error("provisioning blocked by policy: {0}")]
    Policy(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackageStatus {
    pub name: String,
    pub installed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LinuxProvisionStatus {
    pub execution_mode: String, // "native_linux" | "wsl2_linux" | "windows_host"
    pub wsl_state: String,
    pub debian_status: String,
    pub linux_platform: LinuxPlatformReport,
    pub package_manager: PackageManagerKind,
    pub init_system: InitSystemKind,
    pub systemd_available: bool,
    pub scheduler_fallback: String,
    pub host: HostDiagnosticsReport,
    pub required_packages: Vec<PackageStatus>,
    pub missing_packages: Vec<String>,
    pub storage_conf_preview: String,
    pub privileged_action_required: bool,
    pub non_destructive_notes: Vec<String>,
}

/// Backward-compatible type alias retained for existing callers.
pub type DebianProvisionStatus = LinuxProvisionStatus;

pub fn inspect_linux_provision_status(
    repo_root: &Path,
    layout: &WorkspaceLayoutConfig,
) -> Result<LinuxProvisionStatus, ProvisionError> {
    let host = discover_host_diagnostics(Some(&layout.workspace_root));
    let execution_mode = if cfg!(windows) {
        "windows_host".to_string()
    } else if host.is_wsl2 {
        "wsl2_linux".to_string()
    } else {
        "native_linux".to_string()
    };

    let plat = host.linux_platform.clone();
    let pm = plat.package_manager;
    let prereq_names = host_prerequisite_packages(pm);
    let mut pkg_statuses = Vec::new();
    let mut missing = Vec::new();
    if !cfg!(windows) {
        if let Ok(adapter) =
            select_adapter_for_platform(&plat, &layout.workspace_root.join("cache"), false)
        {
            for pkg in prereq_names {
                let installed = adapter.is_installed(pkg);
                if !installed {
                    missing.push(pkg.to_string());
                }
                pkg_statuses.push(PackageStatus {
                    name: pkg.to_string(),
                    installed,
                });
            }
        }
    } else if plat.host_kind == "wsl2_linux" {
        if let Some(distro) = plat.wsl_distro_name.as_deref() {
            if !prereq_names.is_empty() {
                let query_cmd = match pm {
                    PackageManagerKind::Apt => {
                        let mut parts = Vec::new();
                        for p in &prereq_names {
                            parts.push(format!(
                                "dpkg-query -W -f='${{Status}}' -- {p} 2>/dev/null | grep -q 'install ok installed' && echo 'OK:{p}' || echo 'MISS:{p}'"
                            ));
                        }
                        parts.join("; ")
                    }
                    PackageManagerKind::Dnf | PackageManagerKind::Zypper => {
                        prereq_names
                            .iter()
                            .map(|p| format!("rpm -q -- {p} >/dev/null 2>&1 && echo 'OK:{p}' || echo 'MISS:{p}'"))
                            .collect::<Vec<_>>()
                            .join("; ")
                    }
                    PackageManagerKind::Pacman => {
                        prereq_names
                            .iter()
                            .map(|p| format!("pacman -Q -- {p} >/dev/null 2>&1 && echo 'OK:{p}' || echo 'MISS:{p}'"))
                            .collect::<Vec<_>>()
                            .join("; ")
                    }
                    PackageManagerKind::Apk => {
                        prereq_names
                            .iter()
                            .map(|p| format!("apk info -e -- {p} >/dev/null 2>&1 && echo 'OK:{p}' || echo 'MISS:{p}'"))
                            .collect::<Vec<_>>()
                            .join("; ")
                    }
                    _ => String::new(),
                };
                if !query_cmd.is_empty() {
                    if let Ok(out) = execute_command_with_timeout(
                        "wsl.exe",
                        &[
                            "-d".into(),
                            distro.into(),
                            "--".into(),
                            "sh".into(),
                            "-c".into(),
                            query_cmd,
                        ],
                        None,
                        &[],
                        Duration::from_secs(10),
                    ) {
                        if out.exit_code == 0 {
                            let mut seen = std::collections::HashMap::new();
                            for line in out.stdout.lines() {
                                if let Some(p) = line.strip_prefix("OK:") {
                                    seen.insert(p.trim().to_string(), true);
                                } else if let Some(p) = line.strip_prefix("MISS:") {
                                    seen.insert(p.trim().to_string(), false);
                                }
                            }
                            for pkg in &prereq_names {
                                let installed = seen.get(*pkg).copied().unwrap_or(false);
                                if !installed {
                                    missing.push((*pkg).to_string());
                                }
                                pkg_statuses.push(PackageStatus {
                                    name: (*pkg).to_string(),
                                    installed,
                                });
                            }
                        }
                    }
                }
            }
        }
    }

    let systemd_available = plat.init_system == InitSystemKind::Systemd;
    let scheduler_fallback = if systemd_available {
        "systemd user timer (`cuprum-version-check.timer` @ 14d)".to_string()
    } else {
        format!(
            "non-systemd scheduler fallback (`cron` / daemon 336h check interval; detected init `{:?}`)",
            plat.init_system
        )
    };

    let storage_conf_preview =
        ContainerManager::render_storage_conf(repo_root, &layout.workspace_root)?;
    let mut notes = vec![
        "Rust orchestrates Linux/WSL2 provisioning non-destructively across Debian, Ubuntu, Fedora, RHEL/Rocky/AlmaLinux, Arch, openSUSE, Alpine, and Gentoo; existing WSL distros are never overwritten.".to_string(),
        "Direct ISO import into WSL2 is blocked; only verified Linux rootfs tarballs/WSL bundles are permitted.".to_string(),
        "Host package managers install only Cuprum runtime prerequisites; engineering tools execute inside per-tool OCI images.".to_string(),
    ];
    if execution_mode == "native_linux" {
        notes.push("Native Linux host detected; WSL2 provisioning steps skipped.".to_string());
    }
    if !systemd_available {
        notes.push(format!(
            "Systemd is not running as PID 1; using {scheduler_fallback}."
        ));
    }

    Ok(LinuxProvisionStatus {
        execution_mode,
        wsl_state: host.wsl.state.clone(),
        debian_status: host.wsl.debian_status.clone(),
        linux_platform: plat,
        package_manager: pm,
        init_system: host.linux_platform.init_system,
        systemd_available,
        scheduler_fallback,
        host,
        required_packages: pkg_statuses,
        missing_packages: missing.clone(),
        storage_conf_preview,
        privileged_action_required: !missing.is_empty(),
        non_destructive_notes: notes,
    })
}

pub fn inspect_provision_status(
    repo_root: &Path,
    layout: &WorkspaceLayoutConfig,
) -> Result<LinuxProvisionStatus, ProvisionError> {
    inspect_linux_provision_status(repo_root, layout)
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

/// Installs missing host Cuprum runtime prerequisites via the detected distribution's package-manager adapter.
pub fn install_missing_host_prerequisites(
    missing_packages: &[String],
    packages_cache_root: &Path,
    explicit_privilege_approval: bool,
) -> Result<serde_json::Value, ProvisionError> {
    if cfg!(windows) {
        return Err(ProvisionError::Policy(
            "Linux package installation must execute inside Linux/WSL2, not directly on Windows."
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
            "Explicit user privilege approval is required before installing host runtime prerequisites."
                .to_string(),
        ));
    }

    let host = discover_host_diagnostics(None);
    let adapter = select_adapter_for_platform(&host.linux_platform, packages_cache_root, true)?;
    let res = adapter.install(missing_packages, explicit_privilege_approval)?;
    Ok(serde_json::json!({
        "package_manager": format!("{:?}", res.package_manager),
        "installed": res.packages,
        "exit_code": res.exit_code,
        "stdout": res.stdout,
        "stderr": res.stderr,
    }))
}

/// Backward-compatible wrapper delegating to `install_missing_host_prerequisites`.
pub fn install_missing_debian_packages(
    missing_packages: &[String],
    packages_cache_root: &Path,
    explicit_privilege_approval: bool,
) -> Result<serde_json::Value, ProvisionError> {
    install_missing_host_prerequisites(
        missing_packages,
        packages_cache_root,
        explicit_privilege_approval,
    )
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
    let user = std::env::var("USER")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| {
            execute_command_with_timeout("id", &["-un".into()], None, &[], Duration::from_secs(2))
                .ok()
                .filter(|r| r.exit_code == 0)
                .map(|r| r.stdout.trim().to_string())
        })
        .unwrap_or_default();
    let uid = execute_command_with_timeout("id", &["-u".into()], None, &[], Duration::from_secs(2))
        .ok()
        .filter(|r| r.exit_code == 0)
        .map(|r| r.stdout.trim().to_string())
        .unwrap_or_default();
    let Ok(contents) = std::fs::read_to_string(path) else {
        return false;
    };
    contents.lines().map(str::trim).any(|line| {
        if line.is_empty() || line.starts_with('#') {
            return false;
        }
        let mut cols = line.split(':');
        let (Some(owner), Some(start), Some(count)) = (cols.next(), cols.next(), cols.next())
        else {
            return false;
        };
        let matches = (!user.is_empty() && owner == user) || (!uid.is_empty() && owner == uid);
        matches
            && start.trim().parse::<u64>().is_ok()
            && count.trim().parse::<u64>().is_ok_and(|c| c > 0)
    })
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
                "Rootless Podman executes inside Linux/WSL2, not directly on Windows.".to_string(),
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

    let buildah_unshare_ok = if buildah_ver.is_some() {
        execute_command_with_timeout(
            "buildah",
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
    if buildah_ver.is_some() && !buildah_unshare_ok {
        notes.push(
            "`buildah unshare id` failed; verify user namespaces and subuid/subgid.".to_string(),
        );
    }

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
            "`podman unshare id` failed; verify /etc/subuid, /etc/subgid, uidmap/shadow, and user namespaces."
                .to_string(),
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
            "Missing /etc/subuid or /etc/subgid rootless UID/GID range allocation for active user."
                .to_string(),
        );
    }

    let healthy = podman_ver.is_some()
        && buildah_ver.is_some()
        && buildah_unshare_ok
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
    fn required_host_prerequisites_cover_all_package_managers() {
        assert_eq!(REQUIRED_DEBIAN_PACKAGES.len(), 14);
        for pm in [
            PackageManagerKind::Apt,
            PackageManagerKind::Dnf,
            PackageManagerKind::Pacman,
            PackageManagerKind::Zypper,
            PackageManagerKind::Apk,
            PackageManagerKind::Emerge,
            PackageManagerKind::Xbps,
            PackageManagerKind::Nix,
        ] {
            let pkgs = host_prerequisite_packages(pm);
            assert!(pkgs.iter().any(|p| p.contains("podman")), "{pm:?}");
            assert!(pkgs.iter().any(|p| p.contains("buildah")), "{pm:?}");
            assert!(pkgs.iter().any(|p| p.contains("skopeo")), "{pm:?}");
        }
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
