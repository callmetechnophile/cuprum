//! Local host, WSL2/Debian, architecture preflight, filesystem disk capacity, GPU, and container runtime discovery.

pub mod architecture;
pub mod linux_platform;
pub use architecture::*;
pub use linux_platform::*;

use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use thiserror::Error;

pub const REQUIRED_WORKSPACE_FILES: [&str; 2] = [
    "registry/data/electronics-tools.json",
    "registry/schema/tool-registry.schema.json",
];

fn run_output_with_timeout(
    bin: &str,
    args: &[&str],
    timeout_ms: u64,
) -> Option<std::process::Output> {
    use std::io::Read;
    let mut child = Command::new(bin)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .ok()?;
    let out_p = child.stdout.take();
    let err_p = child.stderr.take();
    let out_t = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut r) = out_p {
            let _ = r.by_ref().take(1024 * 1024).read_to_end(&mut buf);
        }
        buf
    });
    let err_t = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut r) = err_p {
            let _ = r.by_ref().take(1024 * 1024).read_to_end(&mut buf);
        }
        buf
    });
    let deadline =
        std::time::Instant::now() + std::time::Duration::from_millis(timeout_ms.max(250));
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let stdout = out_t.join().unwrap_or_default();
                let stderr = err_t.join().unwrap_or_default();
                return Some(std::process::Output {
                    status,
                    stdout,
                    stderr,
                });
            }
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = out_t.join();
                    let _ = err_t.join();
                    return None;
                }
                std::thread::sleep(std::time::Duration::from_millis(15));
            }
            Err(_) => return None,
        }
    }
}

#[derive(Debug, Error)]
pub enum WorkspaceError {
    #[error("Cuprum workspace not found: {0}")]
    NotFound(String),
    #[error("Cuprum workspace validation failed: {0}")]
    Validation(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CuprumWorkspaceInfo {
    pub root: PathBuf,
    pub source: String,
    pub valid: bool,
    pub missing_files: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PythonCandidateReport {
    pub path: String,
    pub is_windows_store_alias: bool,
    pub executable_works: bool,
    pub version: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UvDiagnostics {
    pub uv_available: bool,
    pub uv_version: Option<String>,
    pub config_path: Option<String>,
    pub config_valid: Option<bool>,
    pub config_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WslDistroInfo {
    pub name: String,
    pub version: Option<u32>,
    pub base_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WslDiagnostics {
    pub wsl_exe_present: bool,
    pub state: String,
    pub wsl_version_output: Option<String>,
    pub registered_distros: Vec<WslDistroInfo>,
    #[serde(default)]
    pub compatible_distros: Vec<String>,
    #[serde(default)]
    pub preferred_distro: Option<String>,
    pub debian_status: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostDiagnosticsReport {
    pub os_platform: String,
    pub architecture: String,
    pub is_wsl2: bool,
    pub debian_release: Option<String>,
    pub disk_total_bytes: Option<u64>,
    pub disk_available_bytes: Option<u64>,
    pub git_available: bool,
    pub git_version: Option<String>,
    pub podman_available: bool,
    pub podman_version: Option<String>,
    pub buildah_available: bool,
    pub buildah_version: Option<String>,
    pub skopeo_available: bool,
    pub skopeo_version: Option<String>,
    pub python_interpreters: Vec<PythonCandidateReport>,
    pub uv: UvDiagnostics,
    pub wsl: WslDiagnostics,
    pub architecture_report: ArchitectureReport,
    pub linux_platform: LinuxPlatformReport,
    pub host_platform: HostPlatform,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GpuInfo {
    pub name: String,
    pub vram_total_mb: Option<u64>,
    pub driver_version: Option<String>,
    pub cuda_available: bool,
    pub cuda_version: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FilesystemDiskInfo {
    pub path: String,
    pub total_bytes: Option<u64>,
    pub available_bytes: Option<u64>,
    pub total_mb: Option<u64>,
    pub available_mb: Option<u64>,
    pub is_wsl_windows_mount: bool,
    pub accessible: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalEnvironmentSnapshot {
    pub os_family: String,
    pub architecture: String,
    pub is_wsl2: bool,
    pub debian_release: Option<String>,
    pub logical_cpu_cores: usize,
    pub total_ram_mb: Option<u64>,
    pub available_ram_mb: Option<u64>,
    pub available_disk_mb: Option<u64>,
    pub workspace_disk: Option<FilesystemDiskInfo>,
    pub podman_storage_disk: Option<FilesystemDiskInfo>,
    pub podman_available: bool,
    pub podman_version: Option<String>,
    pub buildah_available: bool,
    pub gui_display_available: bool,
    pub gpu: Option<GpuInfo>,
    pub runtime_compatibility: Vec<String>,
}

/// Probes disk capacity for the exact filesystem containing `target_path`.
pub fn probe_filesystem_disk(target_path: &Path) -> FilesystemDiskInfo {
    let display_path = target_path.display().to_string();
    let is_wsl_mount = display_path.starts_with("/mnt/");

    // Walk up to an existing ancestor if the leaf directory hasn't been created yet.
    let mut existing = Some(target_path);
    while let Some(p) = existing {
        if p.exists() {
            return platform_disk_info(&display_path, p, is_wsl_mount);
        }
        existing = p.parent();
    }

    FilesystemDiskInfo {
        path: display_path,
        total_bytes: None,
        available_bytes: None,
        total_mb: None,
        available_mb: None,
        is_wsl_windows_mount: is_wsl_mount,
        accessible: false,
        error: Some("Target filesystem path or mount root does not exist.".to_string()),
    }
}

#[cfg(windows)]
fn platform_disk_info(
    display_path: &str,
    existing: &Path,
    is_wsl_mount: bool,
) -> FilesystemDiskInfo {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

    let mut wide: Vec<u16> = existing.as_os_str().encode_wide().collect();
    wide.push(0);

    let mut free_avail: u64 = 0;
    let mut total_bytes: u64 = 0;
    let mut total_free: u64 = 0;

    // SAFETY: `wide` is null-terminated UTF-16 and output pointers are valid stack locals.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free_avail,
            &mut total_bytes,
            &mut total_free,
        )
    };
    if ok == 0 {
        return FilesystemDiskInfo {
            path: display_path.to_string(),
            total_bytes: None,
            available_bytes: None,
            total_mb: None,
            available_mb: None,
            is_wsl_windows_mount: is_wsl_mount,
            accessible: false,
            error: Some(format!(
                "GetDiskFreeSpaceExW failed: {}",
                std::io::Error::last_os_error()
            )),
        };
    }

    FilesystemDiskInfo {
        path: display_path.to_string(),
        total_bytes: Some(total_bytes),
        available_bytes: Some(free_avail),
        total_mb: Some(total_bytes / (1024 * 1024)),
        available_mb: Some(free_avail / (1024 * 1024)),
        is_wsl_windows_mount: is_wsl_mount,
        accessible: true,
        error: None,
    }
}

#[cfg(unix)]
fn platform_disk_info(
    display_path: &str,
    existing: &Path,
    is_wsl_mount: bool,
) -> FilesystemDiskInfo {
    let existing_str = existing.display().to_string();
    let output = run_output_with_timeout("df", &["-Pk", &existing_str], 3000);
    let Some(out) = output else {
        return FilesystemDiskInfo {
            path: display_path.to_string(),
            total_bytes: None,
            available_bytes: None,
            total_mb: None,
            available_mb: None,
            is_wsl_windows_mount: is_wsl_mount,
            accessible: false,
            error: Some("Failed to invoke `df` for filesystem capacity.".to_string()),
        };
    };
    if !out.status.success() {
        return FilesystemDiskInfo {
            path: display_path.to_string(),
            total_bytes: None,
            available_bytes: None,
            total_mb: None,
            available_mb: None,
            is_wsl_windows_mount: is_wsl_mount,
            accessible: false,
            error: Some(String::from_utf8_lossy(&out.stderr).trim().to_string()),
        };
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let data_line = text.lines().nth(1).unwrap_or("");
    let nums: Vec<u64> = data_line
        .split_whitespace()
        .filter_map(|s| s.parse::<u64>().ok())
        .collect();
    if nums.len() < 3 {
        return FilesystemDiskInfo {
            path: display_path.to_string(),
            total_bytes: None,
            available_bytes: None,
            total_mb: None,
            available_mb: None,
            is_wsl_windows_mount: is_wsl_mount,
            accessible: false,
            error: Some("Could not parse `df -Pk` output.".to_string()),
        };
    }
    let total_bytes = nums[0].saturating_mul(1024);
    let avail_bytes = nums[2].saturating_mul(1024);
    FilesystemDiskInfo {
        path: display_path.to_string(),
        total_bytes: Some(total_bytes),
        available_bytes: Some(avail_bytes),
        total_mb: Some(total_bytes / (1024 * 1024)),
        available_mb: Some(avail_bytes / (1024 * 1024)),
        is_wsl_windows_mount: is_wsl_mount,
        accessible: true,
        error: None,
    }
}

pub fn discover_environment_for_paths(
    workspace_path: &Path,
    podman_storage_path: &Path,
) -> LocalEnvironmentSnapshot {
    let logical_cpu_cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);

    let (
        is_wsl2,
        debian_release,
        total_ram_mb,
        available_ram_mb,
        podman_version,
        buildah_available,
        gui_display_available,
        gpu,
        mut runtime_compatibility,
    ) = if cfg!(windows) {
        (
            false,
            None,
            None,
            None,
            None,
            false,
            false,
            None,
            vec!["windows_bootstrap_host".to_string()],
        )
    } else {
        let is_wsl2 = std::env::var_os("WSL_DISTRO_NAME").is_some()
            || std::fs::read_to_string("/proc/version")
                .map(|v| v.to_ascii_lowercase().contains("microsoft"))
                .unwrap_or(false);
        let debian_release = read_debian_release();
        let (total_ram_mb, available_ram_mb) = read_meminfo_mb();
        let podman_version = probe_command_version("podman", &["--version"]);
        let buildah_available = probe_command_version("buildah", &["--version"]).is_some();
        let wslg_x11 = Path::new("/mnt/wslg/.X11-unix/X0").exists();
        let wslg_wayland = Path::new("/mnt/wslg/runtime-dir/wayland-0").exists();
        let gui_display_available = std::env::var_os("DISPLAY").is_some()
            || std::env::var_os("WAYLAND_DISPLAY").is_some()
            || wslg_x11
            || wslg_wayland;
        let gpu = probe_nvidia_smi();
        let mut compat = vec!["local_cpu".to_string()];
        if podman_version.is_some() {
            compat.push("local_podman".to_string());
        }
        if buildah_available {
            compat.push("local_buildah".to_string());
        }
        if gpu.as_ref().is_some_and(|g| g.cuda_available) {
            compat.push("local_cuda".to_string());
        }
        if gui_display_available {
            compat.push("local_gui".to_string());
        }
        if Path::new("/dev/bus/usb").exists() {
            compat.push("usb_bus".to_string());
        } else {
            compat.push("usb_unavailable".to_string());
        }
        if std::fs::read_link("/proc/self/ns/net").is_ok() {
            compat.push("local_netns".to_string());
        } else {
            compat.push("netns_unavailable".to_string());
        }
        (
            is_wsl2,
            debian_release,
            total_ram_mb,
            available_ram_mb,
            podman_version,
            buildah_available,
            gui_display_available,
            gpu,
            compat,
        )
    };

    let workspace_disk = probe_filesystem_disk(workspace_path);
    let podman_storage_disk = probe_filesystem_disk(podman_storage_path);
    let available_disk_mb = podman_storage_disk
        .available_mb
        .or(workspace_disk.available_mb);
    let _ = &mut runtime_compatibility;

    LocalEnvironmentSnapshot {
        os_family: std::env::consts::OS.to_string(),
        architecture: std::env::consts::ARCH.to_string(),
        is_wsl2,
        debian_release,
        logical_cpu_cores,
        total_ram_mb,
        available_ram_mb,
        available_disk_mb,
        workspace_disk: Some(workspace_disk),
        podman_storage_disk: Some(podman_storage_disk),
        podman_available: podman_version.is_some(),
        podman_version,
        buildah_available,
        gui_display_available,
        gpu,
        runtime_compatibility,
    }
}

pub fn discover_local_environment() -> LocalEnvironmentSnapshot {
    let ws = std::env::var("CUPRUM_WORKSPACE_ROOT")
        .or_else(|_| std::env::var("CUPRUM_HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let podman_path = std::env::var("CUPRUM_PODMAN_STORAGE")
        .map(PathBuf::from)
        .ok()
        .or_else(|| {
            probe_command_version("podman", &["info", "--format", "{{.Store.GraphRoot}}"])
                .map(|s| PathBuf::from(s.trim()))
                .filter(|p| !p.as_os_str().is_empty())
        })
        .unwrap_or_else(|| {
            if cfg!(windows) {
                PathBuf::from(r"D:\Electronics\podman\storage")
            } else if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
                let rootless_dir = PathBuf::from(home)
                    .join(".local")
                    .join("share")
                    .join("containers")
                    .join("storage");
                if rootless_dir.exists() || !Path::new("/mnt/d/Electronics").exists() {
                    rootless_dir
                } else {
                    PathBuf::from("/mnt/d/Electronics/podman/storage")
                }
            } else {
                PathBuf::from("/var/tmp/cuprum/podman/storage")
            }
        });
    discover_environment_for_paths(&ws, &podman_path)
}

fn read_debian_release() -> Option<String> {
    let content = std::fs::read_to_string("/etc/os-release").ok()?;
    for line in content.lines() {
        if let Some(val) = line.strip_prefix("PRETTY_NAME=") {
            return Some(val.trim_matches('"').to_string());
        }
    }
    None
}

fn read_meminfo_mb() -> (Option<u64>, Option<u64>) {
    let Ok(content) = std::fs::read_to_string("/proc/meminfo") else {
        return (None, None);
    };
    let mut total_kb: Option<u64> = None;
    let mut avail_kb: Option<u64> = None;
    for line in content.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            total_kb = rest.split_whitespace().next().and_then(|s| s.parse().ok());
        } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
            avail_kb = rest.split_whitespace().next().and_then(|s| s.parse().ok());
        }
    }
    (total_kb.map(|k| k / 1024), avail_kb.map(|k| k / 1024))
}

fn probe_command_version(bin: &str, args: &[&str]) -> Option<String> {
    let output = run_output_with_timeout(bin, args, 2000)?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

fn find_nvidia_smi_bin() -> &'static str {
    if !cfg!(windows) && Path::new("/usr/lib/wsl/lib/nvidia-smi").exists() {
        "/usr/lib/wsl/lib/nvidia-smi"
    } else {
        "nvidia-smi"
    }
}

fn parse_cuda_version_from_smi(smi_out: &str) -> Option<String> {
    for needle in ["CUDA Version:", "CUDA UMD Version:"] {
        if let Some(idx) = smi_out.find(needle) {
            let after = &smi_out[idx + needle.len()..];
            if let Some(ver) = after.split_whitespace().next() {
                if !ver.is_empty() && ver != "N/A" {
                    return Some(ver.to_string());
                }
            }
        }
    }
    None
}

fn probe_cuda_version() -> Option<String> {
    let smi_bin = find_nvidia_smi_bin();
    if let Some(smi_out) = probe_command_version(smi_bin, &[]) {
        if let Some(ver) = parse_cuda_version_from_smi(&smi_out) {
            return Some(ver);
        }
    }
    if let Some(nvcc_out) = probe_command_version("nvcc", &["--version"]) {
        for part in nvcc_out.split(',') {
            let trimmed = part.trim();
            if let Some(ver) = trimmed.strip_prefix("release ") {
                let tok = ver.split_whitespace().next().unwrap_or(ver).trim();
                if !tok.is_empty() {
                    return Some(tok.to_string());
                }
            }
        }
    }
    None
}

fn probe_nvidia_smi() -> Option<GpuInfo> {
    let smi_bin = find_nvidia_smi_bin();
    let output = run_output_with_timeout(
        smi_bin,
        &[
            "--query-gpu=name,memory.total,driver_version",
            "--format=csv,noheader,nounits",
        ],
        3000,
    )?;
    if !output.status.success() {
        return None;
    }
    let line = String::from_utf8_lossy(&output.stdout)
        .lines()
        .next()?
        .trim()
        .to_string();
    let parts: Vec<&str> = line.split(',').map(|s| s.trim()).collect();
    if parts.is_empty() || parts[0].is_empty() {
        return None;
    }
    let vram_total_mb = parts.get(1).and_then(|s| s.parse::<u64>().ok());
    let driver_version = parts.get(2).map(|s| (*s).to_string());
    let cuda_version = probe_cuda_version();
    Some(GpuInfo {
        name: parts[0].to_string(),
        vram_total_mb,
        driver_version,
        cuda_available: true,
        cuda_version,
    })
}

pub fn discover_workspace_info(
    explicit_root: Option<&Path>,
    start_dir: Option<&Path>,
    validate_files: bool,
) -> Result<CuprumWorkspaceInfo, WorkspaceError> {
    let (root, source) = if let Some(exp) = explicit_root {
        if !exp.exists() {
            return Err(WorkspaceError::NotFound(format!(
                "Configured Cuprum workspace `{}` does not exist.",
                exp.display()
            )));
        }
        (exp.to_path_buf(), "explicit".to_string())
    } else if let Some(env_home) = std::env::var_os("CUPRUM_HOME").filter(|v| !v.is_empty()) {
        let p = PathBuf::from(env_home);
        if !p.exists() {
            return Err(WorkspaceError::NotFound(format!(
                "CUPRUM_HOME points to missing directory `{}`.",
                p.display()
            )));
        }
        (p, "CUPRUM_HOME".to_string())
    } else {
        let base = start_dir
            .map(Path::to_path_buf)
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
        let git_root = Command::new("git")
            .args([
                "-C",
                &base.display().to_string(),
                "rev-parse",
                "--show-toplevel",
            ])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim()))
            .filter(|p| p.exists());

        if let Some(gr) = git_root {
            (gr, "git_root".to_string())
        } else {
            let mut found = None;
            let mut cur = Some(base.as_path());
            while let Some(d) = cur {
                if d.join(".git").exists()
                    && d.join("core").join("rust").join("Cargo.toml").exists()
                {
                    found = Some(d.to_path_buf());
                    break;
                }
                if d.join("registry")
                    .join("data")
                    .join("electronics-tools.json")
                    .exists()
                {
                    found = Some(d.to_path_buf());
                    break;
                }
                cur = d.parent();
            }
            if found.is_none() {
                if let Some(ws_root) =
                    std::env::var_os("CUPRUM_WORKSPACE_ROOT").filter(|v| !v.is_empty())
                {
                    let wp = PathBuf::from(ws_root);
                    if wp.exists() {
                        found = Some(wp);
                    }
                }
            }
            if found.is_none() {
                if let Some(bundle_root) = std::env::current_exe()
                    .ok()
                    .and_then(|p| p.parent().and_then(|b| b.parent()).map(Path::to_path_buf))
                {
                    if bundle_root
                        .join("registry")
                        .join("data")
                        .join("electronics-tools.json")
                        .exists()
                    {
                        found = Some(bundle_root);
                    }
                }
            }
            if found.is_none() {
                let cfg_file = std::env::var_os("XDG_CONFIG_HOME")
                    .filter(|v| !v.is_empty())
                    .map(PathBuf::from)
                    .or_else(|| {
                        std::env::var_os("HOME")
                            .filter(|v| !v.is_empty())
                            .map(|h| PathBuf::from(h).join(".config"))
                    })
                    .map(|c| c.join("cuprum").join("workspace_root"));
                if let Some(ptr) = cfg_file {
                    if let Ok(raw) = std::fs::read_to_string(ptr) {
                        let wp = PathBuf::from(raw.trim());
                        if !raw.trim().is_empty()
                            && wp
                                .join("registry")
                                .join("data")
                                .join("electronics-tools.json")
                                .exists()
                        {
                            found = Some(wp);
                        }
                    }
                }
            }
            match found {
                Some(p) => {
                    let src = if p.join(".git").exists() {
                        "git_root"
                    } else {
                        "standalone_workspace"
                    };
                    (p, src.to_string())
                }
                None => {
                    return Err(WorkspaceError::NotFound(
                        "Unable to locate existing Cuprum workspace or repository; set CUPRUM_HOME or CUPRUM_WORKSPACE_ROOT.".to_string(),
                    ));
                }
            }
        }
    };

    let missing: Vec<String> = REQUIRED_WORKSPACE_FILES
        .iter()
        .filter(|rel| !root.join(rel).exists())
        .map(|s| (*s).to_string())
        .collect();
    if validate_files && !missing.is_empty() {
        return Err(WorkspaceError::Validation(format!(
            "Workspace `{}` is missing required files: {}",
            root.display(),
            missing.join(", ")
        )));
    }
    Ok(CuprumWorkspaceInfo {
        root,
        source,
        valid: missing.is_empty(),
        missing_files: missing,
    })
}

pub fn validate_workspace_relative_path(
    workspace_root: &Path,
    rel: &Path,
) -> Result<PathBuf, WorkspaceError> {
    if rel.is_absolute() {
        return Ok(rel.to_path_buf());
    }
    for comp in rel.components() {
        if matches!(
            comp,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        ) {
            return Err(WorkspaceError::Validation(format!(
                "Path `{}` escapes Cuprum workspace `{}`.",
                rel.display(),
                workspace_root.display()
            )));
        }
    }
    Ok(workspace_root.join(rel))
}

pub fn probe_python_executable(path: &Path) -> PythonCandidateReport {
    let p_str = path.display().to_string();
    let is_alias =
        p_str.contains("Microsoft\\WindowsApps") || p_str.contains("Microsoft/WindowsApps");
    if !path.exists() {
        return PythonCandidateReport {
            path: p_str,
            is_windows_store_alias: is_alias,
            executable_works: false,
            version: None,
            error: Some("Executable path does not exist on disk".to_string()),
        };
    }
    match Command::new(path).arg("--version").output() {
        Ok(out) if out.status.success() => {
            let ver = String::from_utf8_lossy(&out.stdout).trim().to_string();
            PythonCandidateReport {
                path: p_str,
                is_windows_store_alias: is_alias,
                executable_works: !is_alias && !ver.is_empty(),
                version: if ver.is_empty() { None } else { Some(ver) },
                error: if is_alias {
                    Some("Windows Store alias skipped".to_string())
                } else {
                    None
                },
            }
        }
        Ok(out) => PythonCandidateReport {
            path: p_str,
            is_windows_store_alias: is_alias,
            executable_works: false,
            version: None,
            error: Some(String::from_utf8_lossy(&out.stderr).trim().to_string()),
        },
        Err(e) => PythonCandidateReport {
            path: p_str,
            is_windows_store_alias: is_alias,
            executable_works: false,
            version: None,
            error: Some(e.to_string()),
        },
    }
}

pub fn inspect_uv_configuration(uv_config_path: Option<&Path>) -> UvDiagnostics {
    let uv_ver = probe_command_version("uv", &["--version"]);
    let uv_available = uv_ver.is_some();

    let default_cfg = if cfg!(windows) {
        std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .map(|p| p.join("uv").join("uv.toml"))
    } else {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .map(|p| p.join(".config").join("uv").join("uv.toml"))
    };
    let cfg_path = uv_config_path.map(Path::to_path_buf).or(default_cfg);
    let Some(cfg) = cfg_path.filter(|p| p.exists()) else {
        return UvDiagnostics {
            uv_available,
            uv_version: uv_ver,
            config_path: None,
            config_valid: None,
            config_error: None,
        };
    };

    let cfg_display = cfg.display().to_string();
    let raw = match std::fs::read_to_string(&cfg) {
        Ok(s) => s,
        Err(e) => {
            return UvDiagnostics {
                uv_available,
                uv_version: uv_ver,
                config_path: Some(cfg_display),
                config_valid: Some(false),
                config_error: Some(e.to_string()),
            };
        }
    };

    match raw.parse::<toml::Table>() {
        Ok(tbl) => {
            if tbl.contains_key("python-install-dir") {
                UvDiagnostics {
                    uv_available,
                    uv_version: uv_ver,
                    config_path: Some(cfg_display),
                    config_valid: Some(false),
                    config_error: Some(
                        "Unsupported key `python-install-dir` in uv.toml (use UV_PYTHON_INSTALL_DIR).".to_string(),
                    ),
                }
            } else {
                UvDiagnostics {
                    uv_available,
                    uv_version: uv_ver,
                    config_path: Some(cfg_display),
                    config_valid: Some(true),
                    config_error: None,
                }
            }
        }
        Err(e) => UvDiagnostics {
            uv_available,
            uv_version: uv_ver,
            config_path: Some(cfg_display),
            config_valid: Some(false),
            config_error: Some(format!("TOML parse error: {e}")),
        },
    }
}

pub fn inspect_wsl_state() -> WslDiagnostics {
    if !cfg!(windows) {
        let os_id = std::fs::read_to_string("/etc/os-release")
            .ok()
            .map(|r| parse_os_release(&r).id)
            .unwrap_or_else(|| "linux".to_string());
        let debian_ok = Path::new("/etc/debian_version").exists() || os_id == "debian";
        return WslDiagnostics {
            wsl_exe_present: false,
            state: "not_applicable".to_string(),
            wsl_version_output: None,
            registered_distros: Vec::new(),
            compatible_distros: vec![os_id.clone()],
            preferred_distro: Some(os_id),
            debian_status: if debian_ok {
                "compatible"
            } else {
                "non_debian_linux"
            }
            .to_string(),
            detail: "Running directly inside Linux environment.".to_string(),
        };
    }

    let wsl_path = Path::new(r"C:\Windows\System32\wsl.exe");
    let has_wsl = wsl_path.exists() || probe_command_version("where.exe", &["wsl.exe"]).is_some();
    if !has_wsl {
        return WslDiagnostics {
            wsl_exe_present: false,
            state: "not_installed".to_string(),
            wsl_version_output: None,
            registered_distros: Vec::new(),
            compatible_distros: Vec::new(),
            preferred_distro: None,
            debian_status: "missing".to_string(),
            detail: "wsl.exe not found on Windows host.".to_string(),
        };
    }

    let mut distros = Vec::new();
    if let Ok(out) = Command::new("reg")
        .args([
            "query",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Lxss",
            "/s",
        ])
        .output()
    {
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout);
            let mut cur_name: Option<String> = None;
            let mut cur_ver: Option<u32> = None;
            let mut cur_base: Option<String> = None;
            for line in text.lines() {
                let trimmed = line.trim();
                if trimmed.starts_with("HKEY_") {
                    if let Some(n) = cur_name.take() {
                        distros.push(WslDistroInfo {
                            name: n,
                            version: cur_ver.take(),
                            base_path: cur_base.take(),
                        });
                    }
                    cur_ver = None;
                    cur_base = None;
                } else if trimmed.starts_with("DistributionName") {
                    cur_name = trimmed.split("REG_SZ").nth(1).map(|s| s.trim().to_string());
                } else if trimmed.starts_with("BasePath") {
                    cur_base = trimmed.split("REG_SZ").nth(1).map(|s| s.trim().to_string());
                } else if trimmed.starts_with("Version") {
                    if let Some(hex) = trimmed.split("REG_DWORD").nth(1) {
                        let s = hex.trim().trim_start_matches("0x");
                        cur_ver = u32::from_str_radix(s, 16).ok();
                    }
                }
            }
            if let Some(n) = cur_name {
                distros.push(WslDistroInfo {
                    name: n,
                    version: cur_ver,
                    base_path: cur_base,
                });
            }
        }
    }

    let compatible_distros: Vec<String> = distros
        .iter()
        .filter(|d| {
            let low = d.name.to_ascii_lowercase();
            d.version == Some(2)
                && !low.starts_with("docker-desktop")
                && !low.starts_with("podman-machine")
        })
        .map(|d| d.name.clone())
        .collect();
    let preferred_distro = compatible_distros
        .iter()
        .find(|n| n.to_ascii_lowercase().starts_with("debian"))
        .or_else(|| compatible_distros.first())
        .cloned();

    let debian_status = if distros
        .iter()
        .any(|d| d.name.to_ascii_lowercase().starts_with("debian") && d.version == Some(2))
    {
        "compatible"
    } else if !compatible_distros.is_empty() {
        "non_debian_wsl2_available"
    } else if distros
        .iter()
        .any(|d| d.name.to_ascii_lowercase().starts_with("debian"))
    {
        "incompatible"
    } else {
        "missing"
    }
    .to_string();

    match Command::new(if wsl_path.exists() {
        "C:\\Windows\\System32\\wsl.exe"
    } else {
        "wsl.exe"
    })
    .args(["-l", "-v"])
    .output()
    {
        Ok(out) => {
            let clean_out = String::from_utf8_lossy(&out.stdout)
                .replace('\0', "")
                .trim()
                .to_string();
            let clean_err = String::from_utf8_lossy(&out.stderr)
                .replace('\0', "")
                .trim()
                .to_string();
            if out.status.success() {
                WslDiagnostics {
                    wsl_exe_present: true,
                    state: "ready".to_string(),
                    wsl_version_output: if clean_out.is_empty() {
                        None
                    } else {
                        Some(clean_out)
                    },
                    registered_distros: distros,
                    compatible_distros,
                    preferred_distro,
                    debian_status,
                    detail: "WSL command responded normally.".to_string(),
                }
            } else {
                let combined = format!("{clean_out} {clean_err}").to_ascii_lowercase();
                WslDiagnostics {
                    wsl_exe_present: true,
                    state: if combined.contains("cannot find the path") {
                        "installed_uninitialized"
                    } else {
                        "error"
                    }
                    .to_string(),
                    wsl_version_output: Some(if clean_out.is_empty() {
                        clean_err.clone()
                    } else {
                        clean_out.clone()
                    }),
                    registered_distros: distros,
                    compatible_distros,
                    preferred_distro,
                    debian_status,
                    detail: if clean_err.is_empty() {
                        clean_out
                    } else {
                        clean_err
                    },
                }
            }
        }
        Err(e) => WslDiagnostics {
            wsl_exe_present: true,
            state: "error".to_string(),
            wsl_version_output: None,
            registered_distros: distros,
            compatible_distros,
            preferred_distro,
            debian_status,
            detail: e.to_string(),
        },
    }
}

pub fn discover_host_diagnostics(anchor_path: Option<&Path>) -> HostDiagnosticsReport {
    discover_host_and_env(anchor_path).0
}

pub fn discover_host_and_env(
    anchor_path: Option<&Path>,
) -> (HostDiagnosticsReport, LocalEnvironmentSnapshot) {
    let anchor = anchor_path
        .map(Path::to_path_buf)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let disk = probe_filesystem_disk(&anchor);
    let snap = discover_local_environment();
    let git_ver = probe_command_version("git", &["--version"]);

    let mut py_candidates = Vec::new();
    if let Some(exp) = std::env::var_os("CUPRUM_PYTHON").filter(|v| !v.is_empty()) {
        py_candidates.push(PathBuf::from(exp));
    }
    if Path::new("/opt/cuprum/venv/bin/python").exists() {
        py_candidates.push(PathBuf::from("/opt/cuprum/venv/bin/python"));
    }
    if let Ok(which_out) = Command::new(if cfg!(windows) { "where.exe" } else { "which" })
        .arg(if cfg!(windows) { "python" } else { "python3" })
        .output()
    {
        if which_out.status.success() {
            for line in String::from_utf8_lossy(&which_out.stdout).lines() {
                let t = line.trim();
                if !t.is_empty() {
                    py_candidates.push(PathBuf::from(t));
                }
            }
        }
    }
    py_candidates.sort();
    py_candidates.dedup();
    let python_interpreters = py_candidates
        .iter()
        .map(|p| probe_python_executable(p))
        .collect();

    let wsl = inspect_wsl_state();
    let mut arch_report = discover_architecture_report(false);
    let linux_platform = discover_linux_platform(
        wsl.preferred_distro.as_deref(),
        false,
        false,
        false,
        &arch_report.cpu_capabilities,
    );
    if cfg!(windows) && wsl.preferred_distro.is_none() {
        arch_report
            .warnings
            .push(format!("WSL Linux guest status: {}", wsl.debian_status));
    }
    let host_platform = linux_platform.to_host_platform(
        &arch_report.host.os,
        &arch_report.host.architecture,
        &arch_report.host.process_architecture,
    );

    let (buildah_ver, skopeo_ver) = if cfg!(windows) {
        (None, None)
    } else {
        (
            probe_command_version("buildah", &["--version"]),
            probe_command_version("skopeo", &["--version"]),
        )
    };

    let report = HostDiagnosticsReport {
        os_platform: snap.os_family.clone(),
        architecture: arch_report.canonical_target.clone(),
        is_wsl2: if cfg!(windows) {
            linux_platform.is_wsl2
        } else {
            snap.is_wsl2
        },
        debian_release: snap.debian_release.clone().or_else(|| {
            (!linux_platform.os_release.pretty_name.is_empty()
                && linux_platform.host_kind != "windows_host")
                .then(|| linux_platform.os_release.pretty_name.clone())
        }),
        disk_total_bytes: disk.total_bytes,
        disk_available_bytes: disk.available_bytes,
        git_available: git_ver.is_some(),
        git_version: git_ver,
        podman_available: linux_platform.kernel.podman_available,
        podman_version: snap.podman_version.clone(),
        buildah_available: linux_platform.kernel.buildah_available,
        buildah_version: buildah_ver,
        skopeo_available: linux_platform.kernel.skopeo_available,
        skopeo_version: skopeo_ver,
        python_interpreters,
        uv: inspect_uv_configuration(None),
        wsl,
        architecture_report: arch_report,
        linux_platform,
        host_platform,
    };
    (report, snap)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovers_cpu_arch_and_real_disk_space() {
        let snap = discover_local_environment();
        assert!(snap.logical_cpu_cores >= 1);
        assert!(!snap.architecture.is_empty());
        assert!(snap.available_disk_mb.is_some());
        let ws_disk = snap.workspace_disk.expect("workspace disk info");
        assert!(ws_disk.accessible);
        assert!(ws_disk.total_bytes.unwrap_or(0) > 0);
    }

    #[test]
    fn handles_unavailable_drive_or_mount_gracefully() {
        let missing = probe_filesystem_disk(Path::new(if cfg!(windows) {
            r"Q:\nonexistent_mount_cuprum"
        } else {
            "/nonexistent_mount_cuprum_xyz/sub"
        }));
        if cfg!(windows) {
            assert!(!missing.accessible);
            assert!(missing.error.is_some());
        }
    }

    #[test]
    fn discovers_rust_workspace_and_detects_uv_toml_and_host_diagnostics() {
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let repo_root = manifest_dir.join("..").join("..").join("..");
        let ws = discover_workspace_info(None, Some(&manifest_dir), true).expect("discover repo");
        assert!(ws.valid);
        assert!(ws.root.exists());

        let tmp = std::env::temp_dir().join(format!("cuprum-env-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&tmp);
        let bad_uv = tmp.join("uv.toml");
        std::fs::write(&bad_uv, "python-install-dir = \"D:/Packages/python\"\n").unwrap();
        let uv_rep = inspect_uv_configuration(Some(&bad_uv));
        assert_eq!(uv_rep.config_valid, Some(false));
        assert!(uv_rep
            .config_error
            .unwrap_or_default()
            .contains("python-install-dir"));

        let broken_uv = tmp.join("broken_uv.toml");
        std::fs::write(&broken_uv, "broken = [\n").unwrap();
        assert_eq!(
            inspect_uv_configuration(Some(&broken_uv)).config_valid,
            Some(false)
        );

        let alias_rep = probe_python_executable(Path::new(
            r"C:\Users\x\AppData\Local\Microsoft\WindowsApps\python.exe",
        ));
        assert!(alias_rep.is_windows_store_alias);
        assert!(!alias_rep.executable_works);

        let host = discover_host_diagnostics(Some(&repo_root));
        assert!(!host.architecture.is_empty());
        assert!(host.disk_total_bytes.unwrap_or(0) > 0);
        assert_eq!(
            parse_cuda_version_from_smi(
                "| NVIDIA-SMI 615.78.05 KMD Version: 617.42 CUDA UMD Version: 13.4 |"
            )
            .as_deref(),
            Some("13.4")
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
