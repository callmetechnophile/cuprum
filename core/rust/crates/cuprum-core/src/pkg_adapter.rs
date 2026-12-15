//! Distribution-specific Linux host package-manager adapters strictly for Cuprum prerequisites.
//!
//! Never executes `pip` or `npm`; never installs engineering tools onto host userspace when
//! they belong inside tool-specific OCI containers; always verifies BOTH distribution metadata
//! AND executable availability before invoking an adapter.

use container_manager::{execute_command_with_timeout, ContainerError};
use environment_engine::{LinuxDistroFamily, LinuxPlatformReport, PackageManagerKind};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::Duration;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum PackageManagerError {
    #[error("package manager `{0:?}` is unsupported on distribution family `{1:?}`")]
    UnsupportedForDistribution(PackageManagerKind, LinuxDistroFamily),
    #[error("required package manager executable `{0}` not found on host PATH")]
    ExecutableMissing(String),
    #[error(
        "explicit user privilege authorization is required before `{0}` package modifications"
    )]
    PrivilegeApprovalRequired(String),
    #[error("invalid package identifier `{0}`")]
    InvalidPackageName(String),
    #[error("package manager command `{cmd}` failed (exit {code}): {stderr}")]
    CommandFailed {
        cmd: String,
        code: i32,
        stderr: String,
    },
    #[error(transparent)]
    Container(#[from] ContainerError),
    #[error("host package manager operations are unavailable on Windows host; execute inside Linux/WSL2")]
    WindowsHostUnsupported,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PackageActionPlan {
    pub package_manager: PackageManagerKind,
    pub operation: String, // "install" | "upgrade" | "remove"
    pub packages: Vec<String>,
    pub command_preview: Vec<String>,
    pub requires_privilege: bool,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PackageActionResult {
    pub package_manager: PackageManagerKind,
    pub operation: String,
    pub packages: Vec<String>,
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    #[serde(default)]
    pub succeeded: Vec<String>,
    #[serde(default)]
    pub failed: Vec<(String, String)>,
    #[serde(default)]
    pub partial_failure: bool,
}

impl PackageActionResult {
    pub fn no_op(pm: PackageManagerKind, operation: &str) -> Self {
        Self {
            package_manager: pm,
            operation: operation.to_string(),
            packages: Vec::new(),
            exit_code: 0,
            stdout: "no-op: empty package list".to_string(),
            stderr: String::new(),
            succeeded: Vec::new(),
            failed: Vec::new(),
            partial_failure: false,
        }
    }
}

pub fn parse_package_version_output(pm: PackageManagerKind, stdout: &str) -> Option<String> {
    match pm {
        PackageManagerKind::Apt => stdout.lines().find_map(|l| {
            l.trim()
                .strip_prefix("Candidate:")
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty() && v != "(none)")
        }),
        PackageManagerKind::Dnf | PackageManagerKind::Pacman | PackageManagerKind::Zypper => {
            stdout.lines().find_map(|l| {
                let (k, v) = l.split_once(':')?;
                if k.trim().eq_ignore_ascii_case("Version") {
                    let val = v.trim();
                    (!val.is_empty()).then(|| val.to_string())
                } else {
                    None
                }
            })
        }
        PackageManagerKind::Apk => stdout.lines().find_map(|l| {
            let trimmed = l.trim();
            if trimmed.is_empty() || trimmed.ends_with("policy:") || trimmed.starts_with("lib/apk")
            {
                return None;
            }
            trimmed
                .trim_end_matches(':')
                .split_whitespace()
                .next()
                .filter(|tok| tok.chars().next().is_some_and(|c| c.is_ascii_digit()))
                .map(ToString::to_string)
        }),
        PackageManagerKind::Xbps => stdout.lines().find_map(|l| {
            let (k, v) = l.split_once(':')?;
            if k.trim().eq_ignore_ascii_case("pkgver") {
                let val = v.trim();
                (!val.is_empty()).then(|| val.to_string())
            } else {
                None
            }
        }),
        PackageManagerKind::Emerge => stdout.lines().find_map(|l| {
            let t = l.trim();
            if t.is_empty() || t.starts_with('*') || t.starts_with('/') {
                return None;
            }
            if let Some((k, v)) = t.split_once(':') {
                if k.trim().eq_ignore_ascii_case("version") {
                    let val = v.trim();
                    return (!val.is_empty()).then(|| val.to_string());
                }
                return None;
            }
            // Accept atom lines like `app-containers/podman-5.4.1` or bare version `5.4.1`
            t.chars().any(|c| c.is_ascii_digit()).then(|| t.to_string())
        }),
        PackageManagerKind::Nix => stdout
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .map(ToString::to_string),
        PackageManagerKind::Unknown => None,
    }
}

pub fn validate_pkg_names(pkgs: &[String]) -> Result<Vec<String>, PackageManagerError> {
    let mut out = Vec::with_capacity(pkgs.len());
    for raw in pkgs {
        let p = raw.trim();
        let valid = !p.is_empty()
            && !p.starts_with('-')
            && p.chars().all(|c| {
                c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.' | '_' | '/' | ':')
            });
        if !valid {
            return Err(PackageManagerError::InvalidPackageName(raw.clone()));
        }
        out.push(p.to_string());
    }
    Ok(out)
}

pub fn host_prerequisite_packages(pm: PackageManagerKind) -> Vec<&'static str> {
    match pm {
        PackageManagerKind::Apt => vec![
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
        ],
        PackageManagerKind::Dnf => vec![
            "podman",
            "buildah",
            "skopeo",
            "shadow-utils",
            "passt",
            "slirp4netns",
            "fuse-overlayfs",
            "sqlite",
            "python3",
            "python3-pip",
            "git",
            "curl",
            "ca-certificates",
        ],
        PackageManagerKind::Pacman => vec![
            "podman",
            "buildah",
            "skopeo",
            "shadow",
            "passt",
            "slirp4netns",
            "fuse-overlayfs",
            "sqlite",
            "python",
            "python-pip",
            "git",
            "curl",
            "ca-certificates",
        ],
        PackageManagerKind::Zypper => vec![
            "podman",
            "buildah",
            "skopeo",
            "shadow",
            "slirp4netns",
            "fuse-overlayfs",
            "sqlite3",
            "python3",
            "python3-pip",
            "git",
            "curl",
            "ca-certificates",
        ],
        PackageManagerKind::Apk => vec![
            "podman",
            "buildah",
            "skopeo",
            "shadow-uidmap",
            "slirp4netns",
            "fuse-overlayfs",
            "sqlite",
            "python3",
            "py3-pip",
            "git",
            "curl",
            "ca-certificates",
        ],
        PackageManagerKind::Emerge => vec![
            "app-containers/podman",
            "app-containers/buildah",
            "app-containers/skopeo",
            "sys-apps/shadow",
            "net-misc/slirp4netns",
            "sys-fs/fuse-overlayfs",
            "dev-db/sqlite",
            "dev-lang/python",
            "dev-vcs/git",
            "net-misc/curl",
            "app-misc/ca-certificates",
        ],
        PackageManagerKind::Xbps => vec![
            "podman",
            "buildah",
            "skopeo",
            "shadow",
            "slirp4netns",
            "fuse-overlayfs",
            "sqlite",
            "python3",
            "git",
            "curl",
            "ca-certificates",
        ],
        PackageManagerKind::Nix => vec![
            "podman",
            "buildah",
            "skopeo",
            "slirp4netns",
            "fuse-overlayfs",
            "sqlite",
            "python3",
            "git",
            "curl",
            "cacert",
        ],
        PackageManagerKind::Unknown => Vec::new(),
    }
}

pub trait PackageManagerAdapter: Send + Sync {
    fn kind(&self) -> PackageManagerKind;
    fn binary_name(&self) -> &'static str;
    fn is_installed(&self, pkg: &str) -> bool;
    fn available_version(&self, pkg: &str) -> Option<String>;
    fn dependency_available(&self, pkg: &str) -> bool {
        self.is_installed(pkg) || self.available_version(pkg).is_some()
    }
    fn refresh(&self, authorized: bool) -> Result<PackageActionResult, PackageManagerError>;
    fn plan_install(&self, pkgs: &[String]) -> Result<PackageActionPlan, PackageManagerError>;
    fn install(
        &self,
        pkgs: &[String],
        authorized: bool,
    ) -> Result<PackageActionResult, PackageManagerError>;
    fn upgrade(
        &self,
        pkgs: &[String],
        authorized: bool,
    ) -> Result<PackageActionResult, PackageManagerError>;
    fn remove(
        &self,
        pkgs: &[String],
        authorized: bool,
    ) -> Result<PackageActionResult, PackageManagerError>;
}

fn find_exec(name: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path_var).any(|d| d.join(name).is_file())
}

fn run_pkg_cmd(
    bin: &str,
    args: &[String],
    envs: &[(&str, &str)],
    timeout_secs: u64,
    pm: PackageManagerKind,
    operation: &str,
    pkgs: &[String],
) -> Result<PackageActionResult, PackageManagerError> {
    if cfg!(windows) {
        return Err(PackageManagerError::WindowsHostUnsupported);
    }
    let env_pairs: Vec<(String, String)> = envs
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect();
    let res = execute_command_with_timeout(
        bin,
        args,
        None,
        &env_pairs,
        Duration::from_secs(timeout_secs),
    )?;
    if res.exit_code != 0 {
        return Err(PackageManagerError::CommandFailed {
            cmd: format!("{bin} {}", args.join(" ")),
            code: res.exit_code,
            stderr: res.stderr,
        });
    }
    Ok(PackageActionResult {
        package_manager: pm,
        operation: operation.to_string(),
        packages: pkgs.to_vec(),
        exit_code: res.exit_code,
        stdout: res.stdout,
        stderr: res.stderr,
        succeeded: pkgs.to_vec(),
        failed: Vec::new(),
        partial_failure: false,
    })
}

pub struct AptAdapter {
    pub cache_root: PathBuf,
}

impl PackageManagerAdapter for AptAdapter {
    fn kind(&self) -> PackageManagerKind {
        PackageManagerKind::Apt
    }
    fn binary_name(&self) -> &'static str {
        "apt-get"
    }
    fn is_installed(&self, pkg: &str) -> bool {
        if cfg!(windows) {
            return false;
        }
        let Ok(valid) = validate_pkg_names(&[pkg.to_string()]) else {
            return false;
        };
        execute_command_with_timeout(
            "dpkg-query",
            &[
                "-W".into(),
                "-f=${Status}".into(),
                "--".into(),
                valid[0].clone(),
            ],
            None,
            &[],
            Duration::from_secs(15),
        )
        .is_ok_and(|r| r.exit_code == 0 && r.stdout.contains("install ok installed"))
    }
    fn available_version(&self, pkg: &str) -> Option<String> {
        if cfg!(windows) {
            return None;
        }
        let valid = validate_pkg_names(&[pkg.to_string()]).ok()?;
        let out = execute_command_with_timeout(
            "apt-cache",
            &["policy".into(), "--".into(), valid[0].clone()],
            None,
            &[],
            Duration::from_secs(20),
        )
        .ok()?;
        parse_package_version_output(PackageManagerKind::Apt, &out.stdout)
    }
    fn refresh(&self, authorized: bool) -> Result<PackageActionResult, PackageManagerError> {
        if !authorized {
            return Err(PackageManagerError::PrivilegeApprovalRequired(
                "apt-get update".into(),
            ));
        }
        let cache_arg = format!(
            "Dir::Cache::Archives={}",
            self.cache_root.join("apt-cache").join("archives").display()
        );
        run_pkg_cmd(
            "apt-get",
            &["-o".into(), cache_arg, "update".into()],
            &[("DEBIAN_FRONTEND", "noninteractive")],
            120,
            PackageManagerKind::Apt,
            "refresh",
            &[],
        )
    }
    fn plan_install(&self, pkgs: &[String]) -> Result<PackageActionPlan, PackageManagerError> {
        let valid = validate_pkg_names(pkgs)?;
        let cache_arg = format!(
            "Dir::Cache::Archives={}",
            self.cache_root.join("apt-cache").join("archives").display()
        );
        let mut preview = vec![
            "apt-get".into(),
            "-o".into(),
            cache_arg,
            "install".into(),
            "-y".into(),
            "--no-install-recommends".into(),
            "--".into(),
        ];
        preview.extend(valid.iter().cloned());
        Ok(PackageActionPlan {
            package_manager: PackageManagerKind::Apt,
            operation: "install".into(),
            packages: valid,
            command_preview: preview,
            requires_privilege: true,
            warnings: Vec::new(),
        })
    }
    fn install(
        &self,
        pkgs: &[String],
        authorized: bool,
    ) -> Result<PackageActionResult, PackageManagerError> {
        if !authorized {
            return Err(PackageManagerError::PrivilegeApprovalRequired(
                "apt-get install".into(),
            ));
        }
        let valid = validate_pkg_names(pkgs)?;
        if valid.is_empty() {
            return Ok(PackageActionResult::no_op(
                PackageManagerKind::Apt,
                "install",
            ));
        }
        let cache_arg = format!(
            "Dir::Cache::Archives={}",
            self.cache_root.join("apt-cache").join("archives").display()
        );
        run_pkg_cmd(
            "apt-get",
            &["-o".into(), cache_arg.clone(), "update".into()],
            &[("DEBIAN_FRONTEND", "noninteractive")],
            120,
            PackageManagerKind::Apt,
            "update",
            &[],
        )?;
        let mut args = vec![
            "-o".into(),
            cache_arg,
            "install".into(),
            "-y".into(),
            "--no-install-recommends".into(),
            "--".into(),
        ];
        args.extend(valid.iter().cloned());
        run_pkg_cmd(
            "apt-get",
            &args,
            &[("DEBIAN_FRONTEND", "noninteractive")],
            300,
            PackageManagerKind::Apt,
            "install",
            &valid,
        )
    }
    fn upgrade(
        &self,
        pkgs: &[String],
        authorized: bool,
    ) -> Result<PackageActionResult, PackageManagerError> {
        if !authorized {
            return Err(PackageManagerError::PrivilegeApprovalRequired(
                "apt-get upgrade".into(),
            ));
        }
        let valid = validate_pkg_names(pkgs)?;
        if valid.is_empty() {
            return Ok(PackageActionResult::no_op(
                PackageManagerKind::Apt,
                "upgrade",
            ));
        }
        let cache_arg = format!(
            "Dir::Cache::Archives={}",
            self.cache_root.join("apt-cache").join("archives").display()
        );
        let mut args = vec![
            "-o".into(),
            cache_arg,
            "install".into(),
            "--only-upgrade".into(),
            "-y".into(),
            "--".into(),
        ];
        args.extend(valid.iter().cloned());
        run_pkg_cmd(
            "apt-get",
            &args,
            &[("DEBIAN_FRONTEND", "noninteractive")],
            300,
            PackageManagerKind::Apt,
            "upgrade",
            &valid,
        )
    }
    fn remove(
        &self,
        pkgs: &[String],
        authorized: bool,
    ) -> Result<PackageActionResult, PackageManagerError> {
        if !authorized {
            return Err(PackageManagerError::PrivilegeApprovalRequired(
                "apt-get remove".into(),
            ));
        }
        let valid = validate_pkg_names(pkgs)?;
        if valid.is_empty() {
            return Ok(PackageActionResult::no_op(
                PackageManagerKind::Apt,
                "remove",
            ));
        }
        let mut args = vec!["remove".into(), "-y".into(), "--".into()];
        args.extend(valid.iter().cloned());
        run_pkg_cmd(
            "apt-get",
            &args,
            &[("DEBIAN_FRONTEND", "noninteractive")],
            180,
            PackageManagerKind::Apt,
            "remove",
            &valid,
        )
    }
}

pub struct DnfAdapter {
    pub bin_name: &'static str,
}

impl Default for DnfAdapter {
    fn default() -> Self {
        Self { bin_name: "dnf" }
    }
}

impl DnfAdapter {
    pub fn from_available_bins(bins: &[String]) -> Self {
        let bin_name = if bins.iter().any(|b| b == "dnf5") {
            "dnf5"
        } else if bins.iter().any(|b| b == "dnf") {
            "dnf"
        } else if bins.iter().any(|b| b == "microdnf") {
            "microdnf"
        } else if bins.iter().any(|b| b == "yum") {
            "yum"
        } else {
            "dnf"
        };
        Self { bin_name }
    }
}

impl PackageManagerAdapter for DnfAdapter {
    fn kind(&self) -> PackageManagerKind {
        PackageManagerKind::Dnf
    }
    fn binary_name(&self) -> &'static str {
        self.bin_name
    }
    fn is_installed(&self, pkg: &str) -> bool {
        if cfg!(windows) {
            return false;
        }
        let Ok(valid) = validate_pkg_names(&[pkg.to_string()]) else {
            return false;
        };
        execute_command_with_timeout(
            "rpm",
            &["-q".into(), "--".into(), valid[0].clone()],
            None,
            &[],
            Duration::from_secs(5),
        )
        .is_ok_and(|r| r.exit_code == 0)
    }
    fn available_version(&self, pkg: &str) -> Option<String> {
        if cfg!(windows) {
            return None;
        }
        let valid = validate_pkg_names(&[pkg.to_string()]).ok()?;
        let args = if self.bin_name == "microdnf" {
            vec![
                "repoquery".into(),
                "--qf".into(),
                "Version: %{version}-%{release}\n".into(),
                valid[0].clone(),
            ]
        } else {
            vec![
                "info".into(),
                "--quiet".into(),
                "--".into(),
                valid[0].clone(),
            ]
        };
        let out =
            execute_command_with_timeout(self.bin_name, &args, None, &[], Duration::from_secs(10))
                .ok()?;
        if out.exit_code != 0 {
            return None;
        }
        parse_package_version_output(PackageManagerKind::Dnf, &out.stdout)
    }
    fn refresh(&self, authorized: bool) -> Result<PackageActionResult, PackageManagerError> {
        if !authorized {
            return Err(PackageManagerError::PrivilegeApprovalRequired(format!(
                "{} makecache",
                self.bin_name
            )));
        }
        run_pkg_cmd(
            self.bin_name,
            &["makecache".into()],
            &[],
            180,
            PackageManagerKind::Dnf,
            "refresh",
            &[],
        )
    }
    fn plan_install(&self, pkgs: &[String]) -> Result<PackageActionPlan, PackageManagerError> {
        let valid = validate_pkg_names(pkgs)?;
        let mut preview = vec![
            self.bin_name.to_string(),
            "install".into(),
            "-y".into(),
            "--".into(),
        ];
        preview.extend(valid.iter().cloned());
        Ok(PackageActionPlan {
            package_manager: PackageManagerKind::Dnf,
            operation: "install".into(),
            packages: valid,
            command_preview: preview,
            requires_privilege: true,
            warnings: Vec::new(),
        })
    }
    fn install(
        &self,
        pkgs: &[String],
        authorized: bool,
    ) -> Result<PackageActionResult, PackageManagerError> {
        if !authorized {
            return Err(PackageManagerError::PrivilegeApprovalRequired(format!(
                "{} install",
                self.bin_name
            )));
        }
        let valid = validate_pkg_names(pkgs)?;
        if valid.is_empty() {
            return Ok(PackageActionResult::no_op(
                PackageManagerKind::Dnf,
                "install",
            ));
        }
        let mut args = vec!["install".into(), "-y".into(), "--".into()];
        args.extend(valid.iter().cloned());
        run_pkg_cmd(
            self.bin_name,
            &args,
            &[],
            300,
            PackageManagerKind::Dnf,
            "install",
            &valid,
        )
    }
    fn upgrade(
        &self,
        pkgs: &[String],
        authorized: bool,
    ) -> Result<PackageActionResult, PackageManagerError> {
        if !authorized {
            return Err(PackageManagerError::PrivilegeApprovalRequired(format!(
                "{} upgrade",
                self.bin_name
            )));
        }
        let valid = validate_pkg_names(pkgs)?;
        if valid.is_empty() {
            return Ok(PackageActionResult::no_op(
                PackageManagerKind::Dnf,
                "upgrade",
            ));
        }
        let mut args = vec!["upgrade".into(), "-y".into(), "--".into()];
        args.extend(valid.iter().cloned());
        run_pkg_cmd(
            self.bin_name,
            &args,
            &[],
            300,
            PackageManagerKind::Dnf,
            "upgrade",
            &valid,
        )
    }
    fn remove(
        &self,
        pkgs: &[String],
        authorized: bool,
    ) -> Result<PackageActionResult, PackageManagerError> {
        if !authorized {
            return Err(PackageManagerError::PrivilegeApprovalRequired(format!(
                "{} remove",
                self.bin_name
            )));
        }
        let valid = validate_pkg_names(pkgs)?;
        if valid.is_empty() {
            return Ok(PackageActionResult::no_op(
                PackageManagerKind::Dnf,
                "remove",
            ));
        }
        let mut args = vec!["remove".into(), "-y".into(), "--".into()];
        args.extend(valid.iter().cloned());
        run_pkg_cmd(
            self.bin_name,
            &args,
            &[],
            180,
            PackageManagerKind::Dnf,
            "remove",
            &valid,
        )
    }
}

macro_rules! simple_linux_pm_adapter {
    (
        $name:ident, $kind:expr, $bin:expr,
        is_installed: |$pkg_i:ident| $check_bin:expr, [$($check_arg:expr),*],
        avail_ver: |$pkg_v:ident| $ver_bin:expr, [$($ver_arg:expr),*],
        refresh_args: [$($ref_arg:expr),*],
        install_args: [$($inst_arg:expr),*],
        upgrade_args: [$($upg_arg:expr),*],
        remove_args: [$($rem_arg:expr),*]
    ) => {
        pub struct $name;
        impl PackageManagerAdapter for $name {
            fn kind(&self) -> PackageManagerKind { $kind }
            fn binary_name(&self) -> &'static str { $bin }
            fn is_installed(&self, $pkg_i: &str) -> bool {
                if cfg!(windows) { return false; }
                let Ok(_valid) = validate_pkg_names(&[$pkg_i.to_string()]) else {
                    return false;
                };
                let args: Vec<String> = vec![$($check_arg.to_string()),*];
                execute_command_with_timeout($check_bin, &args, None, &[], Duration::from_secs(5))
                    .is_ok_and(|r| r.exit_code == 0)
            }
            fn available_version(&self, $pkg_v: &str) -> Option<String> {
                if cfg!(windows) { return None; }
                let _valid = validate_pkg_names(&[$pkg_v.to_string()]).ok()?;
                let args: Vec<String> = vec![$($ver_arg.to_string()),*];
                let out = execute_command_with_timeout($ver_bin, &args, None, &[], Duration::from_secs(10)).ok()?;
                if out.exit_code != 0 { return None; }
                parse_package_version_output($kind, &out.stdout)
            }
            fn refresh(&self, authorized: bool) -> Result<PackageActionResult, PackageManagerError> {
                if !authorized {
                    return Err(PackageManagerError::PrivilegeApprovalRequired(format!("{} refresh", $bin)));
                }
                let args: Vec<String> = vec![$($ref_arg.to_string()),*];
                run_pkg_cmd($bin, &args, &[], 180, $kind, "refresh", &[])
            }
            fn plan_install(&self, pkgs: &[String]) -> Result<PackageActionPlan, PackageManagerError> {
                let valid = validate_pkg_names(pkgs)?;
                let mut preview: Vec<String> = vec![$bin.to_string(), $($inst_arg.to_string()),*, "--".into()];
                preview.extend(valid.iter().cloned());
                Ok(PackageActionPlan {
                    package_manager: $kind,
                    operation: "install".into(),
                    packages: valid,
                    command_preview: preview,
                    requires_privilege: true,
                    warnings: Vec::new(),
                })
            }
            fn install(&self, pkgs: &[String], authorized: bool) -> Result<PackageActionResult, PackageManagerError> {
                if !authorized {
                    return Err(PackageManagerError::PrivilegeApprovalRequired(format!("{} install", $bin)));
                }
                let valid = validate_pkg_names(pkgs)?;
                if valid.is_empty() {
                    return Ok(PackageActionResult::no_op($kind, "install"));
                }
                let mut args: Vec<String> = vec![$($inst_arg.to_string()),*, "--".into()];
                args.extend(valid.iter().cloned());
                run_pkg_cmd($bin, &args, &[], 300, $kind, "install", &valid)
            }
            fn upgrade(&self, pkgs: &[String], authorized: bool) -> Result<PackageActionResult, PackageManagerError> {
                if !authorized {
                    return Err(PackageManagerError::PrivilegeApprovalRequired(format!("{} upgrade", $bin)));
                }
                let valid = validate_pkg_names(pkgs)?;
                if valid.is_empty() {
                    return Ok(PackageActionResult::no_op($kind, "upgrade"));
                }
                let mut args: Vec<String> = vec![$($upg_arg.to_string()),*, "--".into()];
                args.extend(valid.iter().cloned());
                run_pkg_cmd($bin, &args, &[], 300, $kind, "upgrade", &valid)
            }
            fn remove(&self, pkgs: &[String], authorized: bool) -> Result<PackageActionResult, PackageManagerError> {
                if !authorized {
                    return Err(PackageManagerError::PrivilegeApprovalRequired(format!("{} remove", $bin)));
                }
                let valid = validate_pkg_names(pkgs)?;
                if valid.is_empty() {
                    return Ok(PackageActionResult::no_op($kind, "remove"));
                }
                let mut args: Vec<String> = vec![$($rem_arg.to_string()),*, "--".into()];
                args.extend(valid.iter().cloned());
                run_pkg_cmd($bin, &args, &[], 180, $kind, "remove", &valid)
            }
        }
    };
}

simple_linux_pm_adapter!(
    PacmanAdapter, PackageManagerKind::Pacman, "pacman",
    is_installed: |pkg| "pacman", ["-Q", "--", pkg],
    avail_ver: |pkg| "pacman", ["-Si", "--", pkg],
    refresh_args: ["-Sy"],
    install_args: ["-S", "--noconfirm", "--needed"],
    upgrade_args: ["-S", "--noconfirm"],
    remove_args: ["-R", "--noconfirm"]
);

simple_linux_pm_adapter!(
    ZypperAdapter, PackageManagerKind::Zypper, "zypper",
    is_installed: |pkg| "rpm", ["-q", "--", pkg],
    avail_ver: |pkg| "zypper", ["info", "--", pkg],
    refresh_args: ["--non-interactive", "refresh"],
    install_args: ["--non-interactive", "install", "--no-recommends"],
    upgrade_args: ["--non-interactive", "update"],
    remove_args: ["--non-interactive", "remove"]
);

simple_linux_pm_adapter!(
    ApkAdapter, PackageManagerKind::Apk, "apk",
    is_installed: |pkg| "apk", ["info", "-e", "--", pkg],
    avail_ver: |pkg| "apk", ["policy", "--", pkg],
    refresh_args: ["update"],
    install_args: ["add", "--no-cache"],
    upgrade_args: ["upgrade"],
    remove_args: ["del"]
);

simple_linux_pm_adapter!(
    EmergeAdapter, PackageManagerKind::Emerge, "emerge",
    is_installed: |pkg| "qlist", ["-I", pkg],
    avail_ver: |pkg| "equery", ["-q", "meta", pkg],
    refresh_args: ["--sync"],
    install_args: ["--noreplace"],
    upgrade_args: ["--update"],
    remove_args: ["--depclean"]
);

simple_linux_pm_adapter!(
    XbpsAdapter, PackageManagerKind::Xbps, "xbps-install",
    is_installed: |pkg| "xbps-query", [pkg],
    avail_ver: |pkg| "xbps-query", ["-R", pkg],
    refresh_args: ["-S"],
    install_args: ["-y"],
    upgrade_args: ["-u", "-y"],
    remove_args: ["-y"]
);

pub fn select_adapters_for_platform(
    platform: &LinuxPlatformReport,
    cache_root: &std::path::Path,
    verify_binary_on_host: bool,
) -> Vec<Box<dyn PackageManagerAdapter>> {
    let pms: Vec<PackageManagerKind> = if platform.package_managers.is_empty() {
        vec![platform.package_manager]
    } else {
        platform.package_managers.clone()
    };
    let mut out = Vec::new();
    for pm in pms {
        let adapter: Option<Box<dyn PackageManagerAdapter>> = match (platform.family, pm) {
            (
                LinuxDistroFamily::DebianLike
                | LinuxDistroFamily::RaspberryPiOs
                | LinuxDistroFamily::OtherLinux,
                PackageManagerKind::Apt,
            ) => Some(Box::new(AptAdapter {
                cache_root: cache_root.to_path_buf(),
            })),
            (
                LinuxDistroFamily::RhelFedora | LinuxDistroFamily::OtherLinux,
                PackageManagerKind::Dnf,
            ) => Some(Box::new(DnfAdapter::from_available_bins(
                &platform.available_package_bins,
            ))),
            (
                LinuxDistroFamily::ArchLike | LinuxDistroFamily::OtherLinux,
                PackageManagerKind::Pacman,
            ) => Some(Box::new(PacmanAdapter)),
            (
                LinuxDistroFamily::SuseLike | LinuxDistroFamily::OtherLinux,
                PackageManagerKind::Zypper,
            ) => Some(Box::new(ZypperAdapter)),
            (
                LinuxDistroFamily::AlpineMusl | LinuxDistroFamily::OtherLinux,
                PackageManagerKind::Apk,
            ) => Some(Box::new(ApkAdapter)),
            (LinuxDistroFamily::Gentoo, PackageManagerKind::Emerge) => {
                Some(Box::new(EmergeAdapter))
            }
            (LinuxDistroFamily::OtherLinux, PackageManagerKind::Xbps) => {
                Some(Box::new(XbpsAdapter))
            }
            _ => None,
        };
        if let Some(a) = adapter {
            if verify_binary_on_host && !cfg!(windows) && !find_exec(a.binary_name()) {
                continue;
            }
            out.push(a);
        }
    }
    out
}

/// Constructs a validated adapter ONLY when both distribution metadata AND binary presence match.
pub fn select_adapter_for_platform(
    platform: &LinuxPlatformReport,
    cache_root: &std::path::Path,
    verify_binary_on_host: bool,
) -> Result<Box<dyn PackageManagerAdapter>, PackageManagerError> {
    let mut adapters = select_adapters_for_platform(platform, cache_root, false);
    let Some(adapter) = adapters.drain(..).next() else {
        return Err(PackageManagerError::UnsupportedForDistribution(
            platform.package_manager,
            platform.family,
        ));
    };

    if verify_binary_on_host && !cfg!(windows) && !find_exec(adapter.binary_name()) {
        return Err(PackageManagerError::ExecutableMissing(
            adapter.binary_name().to_string(),
        ));
    }
    Ok(adapter)
}

#[cfg(test)]
mod tests {
    use super::*;
    use environment_engine::{
        default_tier1_tested_matrix, evaluate_linux_platform, InitSystemKind, KernelCapabilities,
        LibcInfo, RawLinuxPlatformProbe,
    };

    fn fake_kernel() -> KernelCapabilities {
        KernelCapabilities {
            kernel_name: "Linux".into(),
            kernel_release: Some("6.12.0".into()),
            kernel_version: None,
            user_namespaces_enabled: Some(true),
            mount_namespace_supported: Some(true),
            pid_namespace_supported: Some(true),
            ipc_namespace_supported: Some(true),
            uid_gid_mapping_ok: true,
            subuid_configured: true,
            subgid_configured: true,
            cgroup_version: Some("v2".into()),
            cgroup_controllers: vec!["memory".into()],
            cgroup_delegation_ok: true,
            seccomp_supported: Some(true),
            seccomp_mode: Some(0),
            netns_supported: Some(true),
            overlayfs_supported: Some(true),
            fuse_overlayfs_available: true,
            dev_fuse_accessible: true,
            storage_fs_type: Some("ext4".into()),
            storage_fs_compatible: true,
            lsm_mode: Some("none".into()),
            podman_available: true,
            buildah_available: true,
            skopeo_available: true,
            rootless_podman_ok: true,
            buildah_functional_ok: true,
            gpu_present: false,
            gui_display_available: false,
            usb_bus_present: false,
        }
    }

    #[test]
    fn microdnf_and_version_parsers_work_correctly() {
        let dnf_info = "Name         : podman\nVersion      : 5.2.5\nRelease      : 1.el9\n";
        assert_eq!(
            parse_package_version_output(PackageManagerKind::Dnf, dnf_info).as_deref(),
            Some("5.2.5")
        );
        let apt_pol = "podman:\n  Installed: 5.4.0+ds1-1\n  Candidate: 5.4.0+ds1-2\n";
        assert_eq!(
            parse_package_version_output(PackageManagerKind::Apt, apt_pol).as_deref(),
            Some("5.4.0+ds1-2")
        );
        let apk_pol = "podman policy:\n  5.3.1-r0:\n    lib/apk/db/installed\n";
        assert_eq!(
            parse_package_version_output(PackageManagerKind::Apk, apk_pol).as_deref(),
            Some("5.3.1-r0")
        );
        let plat_micro = evaluate_linux_platform(&RawLinuxPlatformProbe {
            host_kind: "native_linux".into(),
            is_wsl2: false,
            wsl_distro_name: None,
            os_release_raw: "ID=rocky\nVERSION_ID=9\n".into(),
            android_or_chromeos_marker: None,
            machine_arch: "x86_64".into(),
            package_arch: None,
            cpu_capabilities: Vec::new(),
            available_package_bins: vec!["microdnf".into()],
            libc: LibcInfo {
                kind: "glibc".into(),
                version: None,
                detection_method: "test".into(),
            },
            init_system: InitSystemKind::ContainerPid1,
            kernel: fake_kernel(),
            tier1_tested_matrix: default_tier1_tested_matrix(),
        });
        let a = select_adapter_for_platform(&plat_micro, &PathBuf::from("/tmp"), false).unwrap();
        assert_eq!(a.binary_name(), "microdnf");
        let plan = a.plan_install(&["podman".into()]).unwrap();
        assert!(plan.command_preview.contains(&"--".to_string()));
        assert!(a.install(&[], true).is_ok());
    }

    #[test]
    fn selects_right_adapter_for_all_families_and_gates_privileges() {
        let cases = [
            (
                "ID=fedora\nVERSION_ID=41\n",
                &["dnf"][..],
                PackageManagerKind::Dnf,
                "dnf",
            ),
            (
                "ID=arch\n",
                &["pacman"],
                PackageManagerKind::Pacman,
                "pacman",
            ),
            (
                "ID=\"opensuse-tumbleweed\"\n",
                &["zypper"],
                PackageManagerKind::Zypper,
                "zypper",
            ),
            ("ID=alpine\n", &["apk"], PackageManagerKind::Apk, "apk"),
            (
                "ID=gentoo\n",
                &["emerge"],
                PackageManagerKind::Emerge,
                "emerge",
            ),
            (
                "ID=ubuntu\nVERSION_ID=\"24.04\"\n",
                &["apt-get", "dpkg-query"],
                PackageManagerKind::Apt,
                "apt-get",
            ),
        ];
        for (os_raw, bins, exp_pm, exp_bin) in cases {
            let plat = evaluate_linux_platform(&RawLinuxPlatformProbe {
                host_kind: "native_linux".into(),
                is_wsl2: false,
                wsl_distro_name: None,
                os_release_raw: os_raw.into(),
                android_or_chromeos_marker: None,
                machine_arch: "x86_64".into(),
                package_arch: None,
                cpu_capabilities: Vec::new(),
                available_package_bins: bins.iter().map(|s| (*s).into()).collect(),
                libc: LibcInfo {
                    kind: "glibc".into(),
                    version: None,
                    detection_method: "test".into(),
                },
                init_system: InitSystemKind::Systemd,
                kernel: fake_kernel(),
                tier1_tested_matrix: default_tier1_tested_matrix(),
            });
            let adapter = select_adapter_for_platform(&plat, &PathBuf::from("/tmp/pkg"), false)
                .expect("adapter");
            assert_eq!(adapter.kind(), exp_pm);
            assert_eq!(adapter.binary_name(), exp_bin);

            let plan = adapter
                .plan_install(&["podman".into(), "buildah".into()])
                .unwrap();
            assert_eq!(plan.command_preview[0], exp_bin);
            assert!(plan.requires_privilege);
            assert!(matches!(
                adapter.install(&["podman".into()], false),
                Err(PackageManagerError::PrivilegeApprovalRequired(_))
            ));
            assert!(matches!(
                adapter.plan_install(&["--bad-flag".into()]),
                Err(PackageManagerError::InvalidPackageName(_))
            ));
        }
    }

    #[test]
    fn dnf_binary_preference_version_parsers_and_validation_boundaries() {
        // 1. DNF binary selection priority: dnf5 > dnf > microdnf > yum
        assert_eq!(
            DnfAdapter::from_available_bins(&["yum".into(), "microdnf".into(), "dnf5".into()])
                .bin_name,
            "dnf5"
        );
        assert_eq!(
            DnfAdapter::from_available_bins(&["yum".into(), "dnf".into()]).bin_name,
            "dnf"
        );
        assert_eq!(
            DnfAdapter::from_available_bins(&["yum".into(), "microdnf".into()]).bin_name,
            "microdnf"
        );
        assert_eq!(
            DnfAdapter::from_available_bins(&["yum".into()]).bin_name,
            "yum"
        );

        // 2. Package validation accepts valid Debian/Gentoo/RPM names and blocks shell metachars
        assert!(validate_pkg_names(&[
            "g++".into(),
            "libssl3t64:amd64".into(),
            "app-containers/podman".into(),
            "python3.13".into(),
        ])
        .is_ok());
        for bad in [
            "",
            " ",
            "-rf",
            "podman;id",
            "podman && ls",
            "pkg$(whoami)",
            "a`b`",
        ] {
            assert!(
                matches!(
                    validate_pkg_names(&[bad.into()]),
                    Err(PackageManagerError::InvalidPackageName(_))
                ),
                "expected InvalidPackageName for `{bad}`"
            );
        }

        // 3. Version parsing across all supported adapters + boundary cases
        assert_eq!(
            parse_package_version_output(
                PackageManagerKind::Apt,
                "podman:\n  Installed: (none)\n  Candidate: (none)\n"
            ),
            None
        );
        assert_eq!(
            parse_package_version_output(
                PackageManagerKind::Pacman,
                "Repository      : extra\nName            : podman\nVersion         : 5.4.1-1\n"
            )
            .as_deref(),
            Some("5.4.1-1")
        );
        assert_eq!(
            parse_package_version_output(
                PackageManagerKind::Zypper,
                "Information for package podman:\nVersion        : 5.3.2-1.1\n"
            )
            .as_deref(),
            Some("5.3.2-1.1")
        );
        assert_eq!(
            parse_package_version_output(
                PackageManagerKind::Xbps,
                "architecture: x86_64\npkgver: podman-5.4.0_1\n"
            )
            .as_deref(),
            Some("podman-5.4.0_1")
        );
        assert_eq!(
            parse_package_version_output(
                PackageManagerKind::Emerge,
                " * app-containers/podman\nLocation: /var/db/repos/gentoo\nHomepage: https://podman.io\napp-containers/podman-5.4.1\n"
            )
            .as_deref(),
            Some("app-containers/podman-5.4.1")
        );

        // 4. All privilege-gated operations fail closed when authorized=false & Nix/Unknown rejected
        let cache = PathBuf::from("/tmp/cuprum-pm-test");
        let adapters: Vec<Box<dyn PackageManagerAdapter>> = vec![
            Box::new(AptAdapter {
                cache_root: cache.clone(),
            }),
            Box::new(DnfAdapter { bin_name: "dnf5" }),
            Box::new(PacmanAdapter),
            Box::new(ZypperAdapter),
            Box::new(ApkAdapter),
            Box::new(EmergeAdapter),
            Box::new(XbpsAdapter),
        ];
        for ad in &adapters {
            assert!(matches!(
                ad.refresh(false),
                Err(PackageManagerError::PrivilegeApprovalRequired(_))
            ));
            assert!(matches!(
                ad.install(&["curl".into()], false),
                Err(PackageManagerError::PrivilegeApprovalRequired(_))
            ));
            assert!(matches!(
                ad.upgrade(&["curl".into()], false),
                Err(PackageManagerError::PrivilegeApprovalRequired(_))
            ));
            assert!(matches!(
                ad.remove(&["curl".into()], false),
                Err(PackageManagerError::PrivilegeApprovalRequired(_))
            ));
            let plan = ad.plan_install(&["curl".into()]).unwrap();
            assert!(plan.command_preview.contains(&"--".to_string()));
            assert!(plan.command_preview.contains(&"curl".to_string()));
        }

        let nix_plat = evaluate_linux_platform(&RawLinuxPlatformProbe {
            host_kind: "native_linux".into(),
            is_wsl2: false,
            wsl_distro_name: None,
            os_release_raw: "ID=nixos\n".into(),
            android_or_chromeos_marker: None,
            machine_arch: "x86_64".into(),
            package_arch: None,
            cpu_capabilities: Vec::new(),
            available_package_bins: vec!["nix".into()],
            libc: LibcInfo {
                kind: "glibc".into(),
                version: None,
                detection_method: "test".into(),
            },
            init_system: InitSystemKind::Systemd,
            kernel: fake_kernel(),
            tier1_tested_matrix: default_tier1_tested_matrix(),
        });
        assert!(matches!(
            select_adapter_for_platform(&nix_plat, &cache, false),
            Err(PackageManagerError::UnsupportedForDistribution(_, _))
        ));
    }

    #[test]
    fn run_pkg_cmd_propagates_errors_and_timeouts_and_probes_host_apt_when_debian() {
        #[cfg(unix)]
        {
            // Real non-zero subprocess failure propagation
            let err = run_pkg_cmd(
                "sh",
                &[
                    "-c".into(),
                    "echo 'simulated pm failure' >&2; exit 42".into(),
                ],
                &[],
                5,
                PackageManagerKind::Apt,
                "install",
                &["curl".into()],
            )
            .unwrap_err();
            assert!(
                matches!(err, PackageManagerError::CommandFailed { code: 42, .. }),
                "expected CommandFailed code 42, got: {err:?}"
            );

            // Timeout enforcement via real subprocess
            let timeout_err = run_pkg_cmd(
                "sh",
                &["-c".into(), "sleep 3".into()],
                &[],
                0,
                PackageManagerKind::Apt,
                "refresh",
                &[],
            )
            .unwrap_err();
            assert!(
                matches!(
                    timeout_err,
                    PackageManagerError::Container(ContainerError::Timeout(_))
                ),
                "expected ContainerError::Timeout, got: {timeout_err:?}"
            );

            // When running on a Debian/Ubuntu host, verify real apt-cache & dpkg-query behavior
            if find_exec("apt-cache") && find_exec("dpkg-query") {
                let apt = AptAdapter {
                    cache_root: std::env::temp_dir().join("cuprum-apt-probe"),
                };
                assert!(apt.is_installed("bash"));
                assert!(!apt.is_installed("cuprum-nonexistent-package-xyz"));
                let policy = execute_command_with_timeout(
                    "apt-cache",
                    &["policy".into(), "--".into(), "bash".into()],
                    None,
                    &[],
                    Duration::from_secs(20),
                )
                .expect("apt-cache policy bash");
                assert_eq!(policy.exit_code, 0);
                assert!(
                    policy.stdout.contains("bash:"),
                    "unexpected apt-cache policy output: {}",
                    policy.stdout
                );
                let bash_ver = apt.available_version("bash");
                if !policy.stdout.contains("Candidate: (none)") {
                    assert!(
                        bash_ver.is_some(),
                        "expected real apt-cache policy Candidate for bash"
                    );
                }
                assert!(find_exec("apt-get"));
            }
        }
        #[cfg(windows)]
        {
            let err = run_pkg_cmd(
                "cmd",
                &["/C".into(), "exit 1".into()],
                &[],
                5,
                PackageManagerKind::Apt,
                "install",
                &["curl".into()],
            )
            .unwrap_err();
            assert!(matches!(err, PackageManagerError::WindowsHostUnsupported));
        }
    }
}
