//! Local host, WSL2/Debian, filesystem disk capacity, GPU, and container runtime discovery.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;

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
fn platform_disk_info(display_path: &str, existing: &Path, is_wsl_mount: bool) -> FilesystemDiskInfo {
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
fn platform_disk_info(display_path: &str, existing: &Path, is_wsl_mount: bool) -> FilesystemDiskInfo {
    let output = Command::new("df")
        .args(["-B1", "--output=size,avail"])
        .arg(existing)
        .output();
    let Ok(out) = output else {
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
    if nums.len() < 2 {
        return FilesystemDiskInfo {
            path: display_path.to_string(),
            total_bytes: None,
            available_bytes: None,
            total_mb: None,
            available_mb: None,
            is_wsl_windows_mount: is_wsl_mount,
            accessible: false,
            error: Some("Could not parse `df` output.".to_string()),
        };
    }
    FilesystemDiskInfo {
        path: display_path.to_string(),
        total_bytes: Some(nums[0]),
        available_bytes: Some(nums[1]),
        total_mb: Some(nums[0] / (1024 * 1024)),
        available_mb: Some(nums[1] / (1024 * 1024)),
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
    let is_wsl2 = std::env::var_os("WSL_DISTRO_NAME").is_some()
        || std::fs::read_to_string("/proc/version")
            .map(|v| v.to_ascii_lowercase().contains("microsoft"))
            .unwrap_or(false);
    let debian_release = read_debian_release();
    let (total_ram_mb, available_ram_mb) = read_meminfo_mb();
    let podman_version = probe_command_version("podman", &["--version"]);
    let buildah_available = probe_command_version("buildah", &["--version"]).is_some();
    let gui_display_available =
        std::env::var_os("DISPLAY").is_some() || std::env::var_os("WAYLAND_DISPLAY").is_some();
    let gpu = probe_nvidia_smi();

    let workspace_disk = probe_filesystem_disk(workspace_path);
    let podman_storage_disk = probe_filesystem_disk(podman_storage_path);
    let available_disk_mb = podman_storage_disk
        .available_mb
        .or(workspace_disk.available_mb);

    let mut runtime_compatibility = vec!["local_cpu".to_string()];
    if podman_version.is_some() {
        runtime_compatibility.push("local_podman".to_string());
    }
    if buildah_available {
        runtime_compatibility.push("local_buildah".to_string());
    }
    if gpu.as_ref().is_some_and(|g| g.cuda_available) {
        runtime_compatibility.push("local_cuda".to_string());
    }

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
    let ws = std::env::var("CUPRUM_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let podman_path = std::env::var("CUPRUM_PODMAN_STORAGE")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            if cfg!(windows) {
                PathBuf::from(r"D:\Electronics\podman\storage")
            } else {
                PathBuf::from("/mnt/d/Electronics/podman/storage")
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
    let output = Command::new(bin).args(args).output().ok()?;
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

fn probe_cuda_version() -> Option<String> {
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
    if let Some(smi_out) = probe_command_version("nvidia-smi", &[]) {
        if let Some(idx) = smi_out.find("CUDA Version:") {
            let after = &smi_out[idx + "CUDA Version:".len()..];
            if let Some(ver) = after.split_whitespace().next() {
                if !ver.is_empty() && ver != "N/A" {
                    return Some(ver.to_string());
                }
            }
        }
    }
    None
}

fn probe_nvidia_smi() -> Option<GpuInfo> {
    let output = Command::new("nvidia-smi")
        .args([
            "--query-gpu=name,memory.total,driver_version",
            "--format=csv,noheader,nounits",
        ])
        .output()
        .ok()?;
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
}
