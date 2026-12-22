//! Host hardware inventory discovery for GPUs, DRI nodes, USB, serial, JTAG/FPGA/SDR, and V4L2 cameras.

use crate::{
    find_nvidia_smi_bin, probe_command_version, probe_cuda_version, run_output_with_timeout,
};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HardwareNodeInfo {
    pub path: String,
    pub subsystem: String,
    pub stable_by_id: Option<String>,
    pub readable: bool,
    pub writable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HardwareGpuDevice {
    pub index: usize,
    pub vendor: String,
    pub name: String,
    pub vram_total_mb: Option<u64>,
    #[serde(default)]
    pub vram_free_mb: Option<u64>,
    pub driver_version: Option<String>,
    pub cuda_version: Option<String>,
    pub uuid: Option<String>,
    pub device_nodes: Vec<String>,
}

/// Validates that an NVIDIA CDI YAML/JSON specification exists and declares `nvidia.com/gpu` with a `cdiVersion`.
pub fn is_valid_nvidia_cdi_spec(path: &Path) -> bool {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return false;
    };
    !raw.trim().is_empty() && raw.contains("cdiVersion") && raw.contains("nvidia.com/gpu")
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UsbDeviceInventory {
    pub sysfs_id: String,
    pub vendor_id: String,
    pub product_id: String,
    pub manufacturer: Option<String>,
    pub product: Option<String>,
    pub bus_num: Option<u32>,
    pub dev_num: Option<u32>,
    pub device_node: Option<String>,
    pub engineering_class: String,
    pub readable: bool,
    pub writable: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ComputeRuntimeAvailability {
    pub cuda: bool,
    pub cuda_version: Option<String>,
    pub rocm: bool,
    pub vulkan: bool,
    pub opencl: bool,
    pub wsl2_dxg: bool,
    pub nvidia_cdi: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct HardwareInventoryReport {
    pub gpus: Vec<HardwareGpuDevice>,
    pub compute_runtimes: ComputeRuntimeAvailability,
    pub dri_devices: Vec<HardwareNodeInfo>,
    pub usb_devices: Vec<UsbDeviceInventory>,
    pub serial_devices: Vec<HardwareNodeInfo>,
    pub video_devices: Vec<HardwareNodeInfo>,
    pub user_groups: Vec<String>,
    pub usb_bus_present: bool,
}

fn check_rw_access(path: &Path) -> (bool, bool) {
    #[cfg(unix)]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let Ok(cstr) = CString::new(path.as_os_str().as_bytes()) else {
            return (false, false);
        };
        let r = unsafe { libc_access(cstr.as_ptr(), 4) == 0 };
        let w = unsafe { libc_access(cstr.as_ptr(), 2) == 0 };
        (r, w)
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        (false, false)
    }
}

#[cfg(unix)]
extern "C" {
    #[link_name = "access"]
    fn libc_access(pathname: *const std::ffi::c_char, mode: i32) -> i32;
}

pub fn classify_usb_engineering_device(
    vendor_id: &str,
    product_id: &str,
    product: Option<&str>,
) -> &'static str {
    let vid = vendor_id.trim().to_ascii_lowercase();
    let pid = product_id.trim().to_ascii_lowercase();
    let prod = product.unwrap_or("").to_ascii_lowercase();
    match (vid.as_str(), pid.as_str()) {
        ("21a9", _) => "usb_analyzer",                          // Saleae Logic
        ("03fd", _) | ("09fb", _) | ("1443", _) => "fpga_jtag", // Xilinx, Altera, Digilent
        ("1366", _) | ("0483", "3748") | ("0483", "374b") | ("0483", "374e") | ("c251", _) => {
            "jtag_swd"
        }
        ("0bda", "2838") | ("0bda", "2832") | ("1d50", "6089") | ("1d50", "6018") | ("2500", _) => {
            "sdr"
        }
        ("0403", _) => {
            if prod.contains("jtag") || prod.contains("fpga") || prod.contains("ft2232") {
                "jtag_swd"
            } else {
                "usb_serial"
            }
        }
        _ => {
            if prod.contains("jtag") || prod.contains("stlink") || prod.contains("cmsis") {
                "jtag_swd"
            } else if prod.contains("sdr") || prod.contains("hackrf") || prod.contains("usrp") {
                "sdr"
            } else if prod.contains("fpga") {
                "fpga_jtag"
            } else if prod.contains("uart")
                || prod.contains("serial")
                || prod.contains("cp210")
                || prod.contains("ch340")
            {
                "usb_serial"
            } else {
                "usb_generic"
            }
        }
    }
}

pub fn parse_nvidia_smi_gpus(stdout: &str, cuda_version: Option<&str>) -> Vec<HardwareGpuDevice> {
    let mut out = Vec::new();
    for (fallback_idx, raw_line) in stdout.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let parts: Vec<&str> = line.split(',').map(str::trim).collect();
        if parts.len() < 3 {
            continue;
        }
        let (idx, name, vram, vram_free, drv, uuid) = if parts.len() >= 6 {
            (
                parts[0].parse::<usize>().unwrap_or(fallback_idx),
                parts[1].to_string(),
                parts[2].parse::<u64>().ok(),
                parts[3].parse::<u64>().ok(),
                Some(parts[4].to_string()).filter(|s| !s.is_empty()),
                Some(parts[5].to_string()).filter(|s| !s.is_empty()),
            )
        } else if parts.len() == 5 {
            (
                parts[0].parse::<usize>().unwrap_or(fallback_idx),
                parts[1].to_string(),
                parts[2].parse::<u64>().ok(),
                None,
                Some(parts[3].to_string()).filter(|s| !s.is_empty()),
                Some(parts[4].to_string()).filter(|s| !s.is_empty()),
            )
        } else {
            (
                fallback_idx,
                parts[0].to_string(),
                parts.get(1).and_then(|s| s.parse::<u64>().ok()),
                None,
                parts
                    .get(2)
                    .map(|s| (*s).to_string())
                    .filter(|s| !s.is_empty()),
                None,
            )
        };
        if name.is_empty() {
            continue;
        }
        let mut nodes = Vec::new();
        let dev_nv = format!("/dev/nvidia{idx}");
        if Path::new(&dev_nv).exists() {
            nodes.push(dev_nv);
        }
        if Path::new("/dev/dxg").exists() {
            nodes.push("/dev/dxg".to_string());
        }
        if Path::new("/dev/nvidiactl").exists() {
            nodes.push("/dev/nvidiactl".to_string());
        }
        if Path::new("/dev/nvidia-uvm").exists() {
            nodes.push("/dev/nvidia-uvm".to_string());
        }
        if Path::new("/dev/nvidia-modeset").exists() {
            nodes.push("/dev/nvidia-modeset".to_string());
        }
        out.push(HardwareGpuDevice {
            index: idx,
            vendor: "nvidia".to_string(),
            name,
            vram_total_mb: vram,
            vram_free_mb: vram_free,
            driver_version: drv,
            cuda_version: cuda_version.map(ToString::to_string),
            uuid,
            device_nodes: nodes,
        });
    }
    out
}

pub fn scan_sysfs_usb_devices(
    sysfs_usb_root: &Path,
    dev_bus_usb_root: &Path,
) -> Vec<UsbDeviceInventory> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(sysfs_usb_root) else {
        return out;
    };
    let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for dev_dir in paths {
        let vid_path = dev_dir.join("idVendor");
        let pid_path = dev_dir.join("idProduct");
        let (Ok(vid_raw), Ok(pid_raw)) = (
            std::fs::read_to_string(&vid_path),
            std::fs::read_to_string(&pid_path),
        ) else {
            continue;
        };
        let vendor_id = vid_raw.trim().to_ascii_lowercase();
        let product_id = pid_raw.trim().to_ascii_lowercase();
        if vendor_id.is_empty() || product_id.is_empty() {
            continue;
        }
        let manufacturer = std::fs::read_to_string(dev_dir.join("manufacturer"))
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let product = std::fs::read_to_string(dev_dir.join("product"))
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let bus_num = std::fs::read_to_string(dev_dir.join("busnum"))
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok());
        let dev_num = std::fs::read_to_string(dev_dir.join("devnum"))
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok());
        let device_node = match (bus_num, dev_num) {
            (Some(b), Some(d)) => {
                let node = dev_bus_usb_root.join(format!("{b:03}/{d:03}"));
                node.exists().then(|| node.display().to_string())
            }
            _ => None,
        };
        let (readable, writable) = device_node
            .as_deref()
            .map(|p| check_rw_access(Path::new(p)))
            .unwrap_or((false, false));
        let eng_class =
            classify_usb_engineering_device(&vendor_id, &product_id, product.as_deref());
        let sysfs_id = dev_dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("unknown")
            .to_string();
        out.push(UsbDeviceInventory {
            sysfs_id,
            vendor_id,
            product_id,
            manufacturer,
            product,
            bus_num,
            dev_num,
            device_node,
            engineering_class: eng_class.to_string(),
            readable,
            writable,
        });
    }
    out
}

fn scan_dev_prefix(dev_dir: &Path, prefixes: &[&str], subsystem: &str) -> Vec<HardwareNodeInfo> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dev_dir) else {
        return out;
    };
    let mut by_id_map: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    if subsystem == "serial" {
        if let Ok(by_ids) = std::fs::read_dir("/dev/serial/by-id") {
            for entry in by_ids.flatten() {
                if let Ok(target) = std::fs::canonicalize(entry.path()) {
                    by_id_map.insert(
                        target.display().to_string(),
                        entry.path().display().to_string(),
                    );
                }
            }
        }
    }
    let mut names: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    names.sort();
    for p in names {
        let Some(fname) = p.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if !prefixes.iter().any(|pref| fname.starts_with(pref)) {
            continue;
        }
        let path_str = p.display().to_string();
        let (readable, writable) = check_rw_access(&p);
        let stable_by_id = by_id_map.get(&path_str).cloned();
        out.push(HardwareNodeInfo {
            path: path_str,
            subsystem: subsystem.to_string(),
            stable_by_id,
            readable,
            writable,
        });
    }
    out
}

#[derive(Debug, Clone)]
struct CachedComputeDrivers {
    cuda_version: Option<String>,
    gpus: Vec<HardwareGpuDevice>,
    rocm: bool,
    vulkan: bool,
    opencl: bool,
    user_groups: Vec<String>,
}

fn probe_compute_drivers_cached() -> CachedComputeDrivers {
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};

    static CACHE: OnceLock<Mutex<Option<(Instant, CachedComputeDrivers)>>> = OnceLock::new();
    let disable_cache = std::env::var_os("CUPRUM_NO_HARDWARE_CACHE").is_some();
    let cache = CACHE.get_or_init(|| Mutex::new(None));
    if !disable_cache {
        if let Ok(guard) = cache.lock() {
            if let Some((ts, cached)) = guard.as_ref() {
                if ts.elapsed() < Duration::from_secs(30) {
                    return cached.clone();
                }
            }
        }
    }

    let cuda_version = probe_cuda_version();
    let smi_bin = find_nvidia_smi_bin();
    let gpus = run_output_with_timeout(
        smi_bin,
        &[
            "--query-gpu=index,name,memory.total,memory.free,driver_version,uuid",
            "--format=csv,noheader,nounits",
        ],
        3000,
    )
    .filter(|o| o.status.success())
    .map(|o| parse_nvidia_smi_gpus(&String::from_utf8_lossy(&o.stdout), cuda_version.as_deref()))
    .unwrap_or_default();

    let rocm = Path::new("/dev/kfd").exists()
        || probe_command_version("rocm-smi", &["--showid"]).is_some();
    let vulkan = probe_command_version("vulkaninfo", &["--summary"]).is_some();
    let opencl = probe_command_version("clinfo", &["-l"]).is_some();
    let user_groups = probe_command_version("id", &["-Gn"])
        .map(|s| s.split_whitespace().map(ToString::to_string).collect())
        .unwrap_or_default();

    let fresh = CachedComputeDrivers {
        cuda_version,
        gpus,
        rocm,
        vulkan,
        opencl,
        user_groups,
    };
    if !disable_cache {
        if let Ok(mut guard) = cache.lock() {
            *guard = Some((Instant::now(), fresh.clone()));
        }
    }
    fresh
}

pub fn discover_hardware_inventory() -> HardwareInventoryReport {
    let cached = probe_compute_drivers_cached();
    let cuda_version = cached.cuda_version;
    let mut gpus = cached.gpus;

    let dri_devices = scan_dev_prefix(Path::new("/dev/dri"), &["card", "renderD"], "dri");
    if gpus.is_empty() && !dri_devices.is_empty() {
        gpus.push(HardwareGpuDevice {
            index: 0,
            vendor: "dri".to_string(),
            name: "DRI Render/Display GPU".to_string(),
            vram_total_mb: None,
            vram_free_mb: None,
            driver_version: None,
            cuda_version: None,
            uuid: None,
            device_nodes: dri_devices.iter().map(|d| d.path.clone()).collect(),
        });
    }

    let rocm = cached.rocm;
    let vulkan = cached.vulkan;
    let opencl = cached.opencl;
    let wsl2_dxg = Path::new("/dev/dxg").exists() && Path::new("/usr/lib/wsl/lib").exists();
    let nvidia_cdi = is_valid_nvidia_cdi_spec(Path::new("/etc/cdi/nvidia.yaml"))
        || is_valid_nvidia_cdi_spec(Path::new("/var/run/cdi/nvidia.yaml"));

    let usb_devices =
        scan_sysfs_usb_devices(Path::new("/sys/bus/usb/devices"), Path::new("/dev/bus/usb"));
    let serial_devices = scan_dev_prefix(Path::new("/dev"), &["ttyUSB", "ttyACM"], "serial");
    let video_devices = scan_dev_prefix(Path::new("/dev"), &["video", "media"], "video");
    let user_groups = cached.user_groups;

    HardwareInventoryReport {
        compute_runtimes: ComputeRuntimeAvailability {
            cuda: gpus.iter().any(|g| g.vendor == "nvidia") && cuda_version.is_some(),
            cuda_version,
            rocm,
            vulkan,
            opencl,
            wsl2_dxg,
            nvidia_cdi,
        },
        gpus,
        dri_devices,
        usb_devices,
        serial_devices,
        video_devices,
        user_groups,
        usb_bus_present: Path::new("/dev/bus/usb").exists(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_multi_gpu_nvidia_smi_and_classifies_usb_devices() {
        let smi = "0, NVIDIA GeForce RTX 5050 Laptop GPU, 8188, 590.44, GPU-abc\n1, NVIDIA L4, 24576, 590.44, GPU-def\n";
        let gpus = parse_nvidia_smi_gpus(smi, Some("13.2"));
        assert_eq!(gpus.len(), 2);
        assert_eq!(gpus[0].index, 0);
        assert_eq!(gpus[0].vram_total_mb, Some(8188));
        assert_eq!(gpus[1].name, "NVIDIA L4");
        assert_eq!(gpus[1].cuda_version.as_deref(), Some("13.2"));

        assert_eq!(
            classify_usb_engineering_device("21a9", "1006", Some("Logic Pro 16")),
            "usb_analyzer"
        );
        assert_eq!(
            classify_usb_engineering_device("03fd", "0008", Some("Platform Cable")),
            "fpga_jtag"
        );
        assert_eq!(
            classify_usb_engineering_device("0483", "374b", Some("STM32 STLink")),
            "jtag_swd"
        );
        assert_eq!(
            classify_usb_engineering_device("0bda", "2838", Some("RTL2838UHIDIR")),
            "sdr"
        );

        let tmp = std::env::temp_dir().join(format!("cuprum-usb-sysfs-{}", std::process::id()));
        let dev = tmp.join("1-2");
        std::fs::create_dir_all(&dev).unwrap();
        std::fs::write(dev.join("idVendor"), "1366\n").unwrap();
        std::fs::write(dev.join("idProduct"), "0101\n").unwrap();
        std::fs::write(dev.join("product"), "J-Link PLUS\n").unwrap();
        let scanned = scan_sysfs_usb_devices(&tmp, &tmp);
        assert_eq!(scanned.len(), 1);
        assert_eq!(scanned[0].engineering_class, "jtag_swd");
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
