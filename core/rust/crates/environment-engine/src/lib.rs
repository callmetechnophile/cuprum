//! Local host, WSL2/Debian, GPU, and container runtime environment discovery.

use serde::{Deserialize, Serialize};
use std::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GpuInfo {
    pub name: String,
    pub vram_total_mb: Option<u64>,
    pub driver_version: Option<String>,
    pub cuda_available: bool,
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
    pub podman_available: bool,
    pub podman_version: Option<String>,
    pub buildah_available: bool,
    pub gui_display_available: bool,
    pub gpu: Option<GpuInfo>,
}

/// Probes current environment without fabricating unavailable metrics.
pub fn discover_local_environment() -> LocalEnvironmentSnapshot {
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

    LocalEnvironmentSnapshot {
        os_family: std::env::consts::OS.to_string(),
        architecture: std::env::consts::ARCH.to_string(),
        is_wsl2,
        debian_release,
        logical_cpu_cores,
        total_ram_mb,
        available_ram_mb,
        available_disk_mb: None,
        podman_available: podman_version.is_some(),
        podman_version,
        buildah_available,
        gui_display_available,
        gpu,
    }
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
    Some(GpuInfo {
        name: parts[0].to_string(),
        vram_total_mb,
        driver_version,
        cuda_available: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovers_cpu_and_arch() {
        let snap = discover_local_environment();
        assert!(snap.logical_cpu_cores >= 1);
        assert!(!snap.architecture.is_empty());
    }
}
