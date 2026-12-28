//! Live 1-second device telemetry monitor (CPU, memory, GPU, network, SSH & host details).
//!
//! Strictly reads real Linux `/proc` files, optional `nvidia-smi`, and active SSH
//! session metadata. Missing hardware metrics are reported explicitly as `unavailable`
//! (`None`) rather than fabricated zeros.

use serde::{Deserialize, Serialize};
use std::io::Write;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CpuCounters {
    pub total: u64,
    pub idle: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NetCounters {
    pub rx_bytes: u64,
    pub tx_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemorySnapshot {
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub available_bytes: u64,
    pub used_pct: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GpuSnapshot {
    pub available: bool,
    pub backend: Option<String>,
    pub name: Option<String>,
    pub utilization_pct: Option<f64>,
    pub memory_used_mib: Option<u64>,
    pub memory_total_mib: Option<u64>,
}

impl GpuSnapshot {
    fn unavailable() -> Self {
        Self {
            available: false,
            backend: None,
            name: None,
            utilization_pct: None,
            memory_used_mib: None,
            memory_total_mib: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NetRateSnapshot {
    pub rx_bytes_per_sec: f64,
    pub tx_bytes_per_sec: f64,
    pub total_rx_bytes: u64,
    pub total_tx_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SshDetails {
    pub in_ssh_session: bool,
    pub ssh_connection: Option<String>,
    pub active_inbound_connections: usize,
    pub peers: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeviceTelemetrySnapshot {
    pub timestamp_unix_ms: u128,
    pub hostname: String,
    pub os: String,
    pub kernel: String,
    pub arch: String,
    pub uptime_secs: u64,
    pub cpu_cores: usize,
    pub cpu_used_pct: f64,
    pub memory: MemorySnapshot,
    pub gpu: GpuSnapshot,
    pub network: NetRateSnapshot,
    pub ssh: SshDetails,
}

/// Parses the aggregate `cpu` line from `/proc/stat`.
#[must_use]
pub fn parse_proc_stat_cpu(raw: &str) -> CpuCounters {
    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("cpu ") {
            let nums: Vec<u64> = rest
                .split_whitespace()
                .filter_map(|t| t.parse::<u64>().ok())
                .collect();
            if nums.len() >= 4 {
                let total: u64 = nums.iter().sum();
                let idle = nums[3].saturating_add(nums.get(4).copied().unwrap_or(0));
                return CpuCounters { total, idle };
            }
        }
    }
    CpuCounters::default()
}

/// Computes CPU utilization % between two `/proc/stat` snapshots.
#[must_use]
pub fn compute_cpu_pct(prev: CpuCounters, curr: CpuCounters) -> f64 {
    let dt = curr.total.saturating_sub(prev.total);
    let di = curr.idle.saturating_sub(prev.idle);
    if dt == 0 {
        return 0.0;
    }
    let busy = dt.saturating_sub(di);
    ((busy as f64 / dt as f64) * 100.0).clamp(0.0, 100.0)
}

/// Parses `/proc/meminfo` (KiB values) into bytes + percentage.
#[must_use]
pub fn parse_proc_meminfo(raw: &str) -> MemorySnapshot {
    let mut total_kib = 0u64;
    let mut avail_kib: Option<u64> = None;
    let mut free_kib = 0u64;
    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            total_kib = rest
                .split_whitespace()
                .next()
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
        } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
            avail_kib = rest.split_whitespace().next().and_then(|v| v.parse().ok());
        } else if let Some(rest) = line.strip_prefix("MemFree:") {
            free_kib = rest
                .split_whitespace()
                .next()
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
        }
    }
    let avail = avail_kib.unwrap_or(free_kib);
    let used_kib = total_kib.saturating_sub(avail);
    let used_pct = if total_kib == 0 {
        0.0
    } else {
        (used_kib as f64 / total_kib as f64) * 100.0
    };
    MemorySnapshot {
        total_bytes: total_kib.saturating_mul(1024),
        used_bytes: used_kib.saturating_mul(1024),
        available_bytes: avail.saturating_mul(1024),
        used_pct: (used_pct * 100.0).round() / 100.0,
    }
}

/// Sums RX/TX bytes across all non-loopback interfaces in `/proc/net/dev`.
#[must_use]
pub fn parse_proc_net_dev(raw: &str) -> NetCounters {
    let mut rx_bytes = 0u64;
    let mut tx_bytes = 0u64;
    for line in raw.lines().skip(2) {
        let Some((iface_raw, rest)) = line.split_once(':') else {
            continue;
        };
        let iface = iface_raw.trim();
        if iface.is_empty() || iface == "lo" {
            continue;
        }
        let cols: Vec<u64> = rest
            .split_whitespace()
            .filter_map(|t| t.parse::<u64>().ok())
            .collect();
        if cols.len() >= 9 {
            rx_bytes = rx_bytes.saturating_add(cols[0]);
            tx_bytes = tx_bytes.saturating_add(cols[8]);
        }
    }
    NetCounters { rx_bytes, tx_bytes }
}

/// Extracts `PRETTY_NAME` from `/etc/os-release`.
#[must_use]
pub fn parse_os_release_pretty(raw: &str) -> String {
    for line in raw.lines() {
        if let Some(val) = line.strip_prefix("PRETTY_NAME=") {
            return val.trim().trim_matches('"').to_string();
        }
    }
    std::env::consts::OS.to_string()
}

fn read_trimmed(path: &str, fallback: &str) -> String {
    std::fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| fallback.to_string())
}

/// Parses `rocm-smi --showuse --showmeminfo vram --json` output for the first AMD GPU.
#[must_use]
pub fn parse_rocm_smi_json(raw: &str) -> Option<GpuSnapshot> {
    let val: serde_json::Value = serde_json::from_str(raw).ok()?;
    let obj = val.as_object()?;
    let (card_key, card_val) = obj.iter().next()?;
    let card_obj = card_val.as_object()?;
    let util = card_obj
        .get("GPU use (%)")
        .and_then(|v| v.as_str())
        .and_then(|s| s.trim().parse::<f64>().ok());
    let used_bytes = card_obj
        .get("VRAM Total Used Memory (B)")
        .and_then(|v| v.as_str())
        .and_then(|s| s.trim().parse::<u64>().ok());
    let total_bytes = card_obj
        .get("VRAM Total Memory (B)")
        .and_then(|v| v.as_str())
        .and_then(|s| s.trim().parse::<u64>().ok());
    let name = card_obj
        .get("Card Series")
        .and_then(|v| v.as_str())
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("AMD ROCm ({card_key})"));
    Some(GpuSnapshot {
        available: true,
        backend: Some("rocm".to_string()),
        name: Some(name),
        utilization_pct: util,
        memory_used_mib: used_bytes.map(|b| b / (1024 * 1024)),
        memory_total_mib: total_bytes.map(|b| b / (1024 * 1024)),
    })
}

fn sample_nvidia_smi() -> Option<GpuSnapshot> {
    let output = Command::new("nvidia-smi")
        .args([
            "--query-gpu=name,utilization.gpu,memory.used,memory.total",
            "--format=csv,noheader,nounits",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let first = text.lines().next()?;
    let cols: Vec<&str> = first.split(',').map(str::trim).collect();
    if cols.len() < 4 {
        return None;
    }
    Some(GpuSnapshot {
        available: true,
        backend: Some("cuda".to_string()),
        name: Some(cols[0].to_string()),
        utilization_pct: cols[1].parse::<f64>().ok(),
        memory_used_mib: cols[2].parse::<u64>().ok(),
        memory_total_mib: cols[3].parse::<u64>().ok(),
    })
}

fn sample_rocm_smi() -> Option<GpuSnapshot> {
    let output = Command::new("rocm-smi")
        .args(["--showuse", "--showmeminfo", "vram", "--json"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    parse_rocm_smi_json(&text)
}

fn sample_drm_sysfs() -> Option<GpuSnapshot> {
    let entries = std::fs::read_dir("/sys/class/drm").ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with("card") || name.contains('-') {
            continue;
        }
        let dev = entry.path().join("device");
        let busy = std::fs::read_to_string(dev.join("gpu_busy_percent"))
            .ok()
            .and_then(|s| s.trim().parse::<f64>().ok());
        if busy.is_none() {
            continue;
        }
        let used_mib = std::fs::read_to_string(dev.join("mem_info_vram_used"))
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .map(|b| b / (1024 * 1024));
        let total_mib = std::fs::read_to_string(dev.join("mem_info_vram_total"))
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .map(|b| b / (1024 * 1024));
        return Some(GpuSnapshot {
            available: true,
            backend: Some("drm".to_string()),
            name: Some(format!("DRM ({name})")),
            utilization_pct: busy,
            memory_used_mib: used_mib,
            memory_total_mib: total_mib,
        });
    }
    None
}

fn sample_gpu() -> GpuSnapshot {
    sample_nvidia_smi()
        .or_else(sample_rocm_smi)
        .or_else(sample_drm_sysfs)
        .unwrap_or_else(GpuSnapshot::unavailable)
}

fn sample_ssh() -> SshDetails {
    let ssh_conn = std::env::var("SSH_CONNECTION")
        .ok()
        .or_else(|| std::env::var("SSH_CLIENT").ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let mut peers = Vec::new();
    if let Ok(out) = Command::new("ss")
        .args(["-tnH", "state", "established", "sport", "=", ":22"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
    {
        if out.status.success() {
            for line in String::from_utf8_lossy(&out.stdout).lines() {
                let cols: Vec<&str> = line.split_whitespace().collect();
                if let Some(peer) = cols.get(3) {
                    peers.push((*peer).to_string());
                }
            }
        }
    }
    SshDetails {
        in_ssh_session: ssh_conn.is_some(),
        ssh_connection: ssh_conn,
        active_inbound_connections: peers.len(),
        peers,
    }
}

fn read_uptime_secs() -> u64 {
    std::fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|s| s.split_whitespace().next()?.parse::<f64>().ok())
        .map(|f| f as u64)
        .unwrap_or(0)
}

fn cpu_cores() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
}

fn human_bytes(bytes: u64) -> String {
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    const KIB: f64 = 1024.0;
    let b = bytes as f64;
    if b >= GIB {
        format!("{:.2} GiB", b / GIB)
    } else if b >= MIB {
        format!("{:.1} MiB", b / MIB)
    } else if b >= KIB {
        format!("{:.1} KiB", b / KIB)
    } else {
        format!("{bytes} B")
    }
}

/// Collects a real telemetry snapshot using deltas since `prev_cpu` / `prev_net`.
pub fn collect_snapshot(
    prev_cpu: CpuCounters,
    prev_net: NetCounters,
    elapsed: Duration,
) -> (DeviceTelemetrySnapshot, CpuCounters, NetCounters) {
    let curr_cpu = std::fs::read_to_string("/proc/stat")
        .map(|s| parse_proc_stat_cpu(&s))
        .unwrap_or_default();
    let curr_net = std::fs::read_to_string("/proc/net/dev")
        .map(|s| parse_proc_net_dev(&s))
        .unwrap_or_default();
    let mem = std::fs::read_to_string("/proc/meminfo")
        .map(|s| parse_proc_meminfo(&s))
        .unwrap_or(MemorySnapshot {
            total_bytes: 0,
            used_bytes: 0,
            available_bytes: 0,
            used_pct: 0.0,
        });
    let os = std::fs::read_to_string("/etc/os-release")
        .map(|s| parse_os_release_pretty(&s))
        .unwrap_or_else(|_| std::env::consts::OS.to_string());
    let secs = elapsed.as_secs_f64().max(0.001);
    let rx_rate = curr_net.rx_bytes.saturating_sub(prev_net.rx_bytes) as f64 / secs;
    let tx_rate = curr_net.tx_bytes.saturating_sub(prev_net.tx_bytes) as f64 / secs;
    let cpu_pct = (compute_cpu_pct(prev_cpu, curr_cpu) * 10.0).round() / 10.0;
    let ts_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);

    let snap = DeviceTelemetrySnapshot {
        timestamp_unix_ms: ts_ms,
        hostname: read_trimmed("/etc/hostname", "unknown"),
        os,
        kernel: read_trimmed("/proc/sys/kernel/osrelease", "unknown"),
        arch: std::env::consts::ARCH.to_string(),
        uptime_secs: read_uptime_secs(),
        cpu_cores: cpu_cores(),
        cpu_used_pct: cpu_pct,
        memory: mem,
        gpu: sample_gpu(),
        network: NetRateSnapshot {
            rx_bytes_per_sec: (rx_rate * 10.0).round() / 10.0,
            tx_bytes_per_sec: (tx_rate * 10.0).round() / 10.0,
            total_rx_bytes: curr_net.rx_bytes,
            total_tx_bytes: curr_net.tx_bytes,
        },
        ssh: sample_ssh(),
    };
    (snap, curr_cpu, curr_net)
}

/// Formats a compact live terminal dashboard block for one snapshot.
#[must_use]
pub fn format_snapshot_human(s: &DeviceTelemetrySnapshot) -> String {
    let gpu_line = if s.gpu.available {
        format!(
            "{} [{}] | util: {}% | VRAM: {}/{} MiB",
            s.gpu.name.as_deref().unwrap_or("GPU"),
            s.gpu.backend.as_deref().unwrap_or("unknown"),
            s.gpu
                .utilization_pct
                .map(|v| format!("{v:.1}"))
                .unwrap_or_else(|| "n/a".into()),
            s.gpu
                .memory_used_mib
                .map(|v| v.to_string())
                .unwrap_or_else(|| "n/a".into()),
            s.gpu
                .memory_total_mib
                .map(|v| v.to_string())
                .unwrap_or_else(|| "n/a".into()),
        )
    } else {
        "unavailable (no nvidia-smi / rocm-smi / drm)".to_string()
    };
    let ssh_line = if s.ssh.in_ssh_session || s.ssh.active_inbound_connections > 0 {
        format!(
            "in_ssh={} | inbound={} | peers={}",
            s.ssh.in_ssh_session,
            s.ssh.active_inbound_connections,
            if s.ssh.peers.is_empty() {
                "-".to_string()
            } else {
                s.ssh.peers.join(",")
            }
        )
    } else {
        "local (no active SSH sessions)".to_string()
    };
    format!(
        "=== Cuprum Live Device Monitor (1s refresh) ===\n\
         Host   : {} ({}, kernel {}, arch {}, uptime {}s)\n\
         CPU    : {:.1}% across {} cores\n\
         Memory : {} / {} ({:.2}%)\n\
         GPU    : {}\n\
         Net    : RX {}/s | TX {}/s (total RX {} / TX {})\n\
         SSH    : {}\n",
        s.hostname,
        s.os,
        s.kernel,
        s.arch,
        s.uptime_secs,
        s.cpu_used_pct,
        s.cpu_cores,
        human_bytes(s.memory.used_bytes),
        human_bytes(s.memory.total_bytes),
        s.memory.used_pct,
        gpu_line,
        human_bytes(s.network.rx_bytes_per_sec as u64),
        human_bytes(s.network.tx_bytes_per_sec as u64),
        human_bytes(s.network.total_rx_bytes),
        human_bytes(s.network.total_tx_bytes),
        ssh_line,
    )
}

/// Runs the live monitor loop updating every `interval_ms` (default 1000 ms).
pub fn run_live_monitor(
    interval_ms: u64,
    iterations: Option<u64>,
    json_mode: bool,
) -> Result<(), String> {
    let interval = Duration::from_millis(interval_ms.clamp(200, 60_000));
    let mut prev_cpu = std::fs::read_to_string("/proc/stat")
        .map(|s| parse_proc_stat_cpu(&s))
        .unwrap_or_default();
    let mut prev_net = std::fs::read_to_string("/proc/net/dev")
        .map(|s| parse_proc_net_dev(&s))
        .unwrap_or_default();
    let mut prev_at = Instant::now();
    let mut count = 0u64;
    let stdout = std::io::stdout();

    loop {
        std::thread::sleep(interval);
        let now = Instant::now();
        let elapsed = now.duration_since(prev_at);
        prev_at = now;
        let (snap, next_cpu, next_net) = collect_snapshot(prev_cpu, prev_net, elapsed);
        prev_cpu = next_cpu;
        prev_net = next_net;

        let mut lock = stdout.lock();
        if json_mode {
            let line = serde_json::to_string(&snap).map_err(|e| e.to_string())?;
            writeln!(lock, "{line}").map_err(|e| e.to_string())?;
        } else {
            // Clear screen & home cursor for clean 1-second updates.
            write!(lock, "\x1b[2J\x1b[H{}", format_snapshot_human(&snap))
                .map_err(|e| e.to_string())?;
        }
        lock.flush().map_err(|e| e.to_string())?;

        count = count.saturating_add(1);
        if let Some(limit) = iterations {
            if count >= limit {
                break;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_proc_stat_meminfo_net_dev_and_os_release() {
        let s1 = parse_proc_stat_cpu("cpu  100 0 50 850 0 0 0 0 0 0\n");
        let s2 = parse_proc_stat_cpu("cpu  140 0 70 890 0 0 0 0 0 0\n");
        assert_eq!(compute_cpu_pct(s1, s2), 60.0);

        let mem = parse_proc_meminfo(
            "MemTotal:       16384000 kB\nMemFree:         2000000 kB\nMemAvailable:    8192000 kB\n",
        );
        assert_eq!(mem.total_bytes, 16_384_000 * 1024);
        assert_eq!(mem.used_bytes, 8_192_000 * 1024);
        assert_eq!(mem.used_pct, 50.0);

        let net = parse_proc_net_dev(
            "Inter-|   Receive                                                |  Transmit\n\
              face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed\n\
                lo: 999999 10 0 0 0 0 0 0 999999 10 0 0 0 0 0 0\n\
              eth0: 1024 5 0 0 0 0 0 0 2048 6 0 0 0 0 0 0\n",
        );
        assert_eq!(net.rx_bytes, 1024);
        assert_eq!(net.tx_bytes, 2048);

        assert_eq!(
            parse_os_release_pretty(
                "NAME=\"Debian\"\nPRETTY_NAME=\"Debian GNU/Linux 13 (trixie)\"\n"
            ),
            "Debian GNU/Linux 13 (trixie)"
        );

        let rocm = parse_rocm_smi_json(
            r#"{"card0":{"Card Series":"AMD Instinct MI250X","GPU use (%)":"42","VRAM Total Used Memory (B)":"2147483648","VRAM Total Memory (B)":"68719476736"}}"#,
        )
        .unwrap();
        assert!(rocm.available);
        assert_eq!(rocm.backend.as_deref(), Some("rocm"));
        assert_eq!(rocm.name.as_deref(), Some("AMD Instinct MI250X"));
        assert_eq!(rocm.utilization_pct, Some(42.0));
        assert_eq!(rocm.memory_used_mib, Some(2048));
        assert_eq!(rocm.memory_total_mib, Some(65536));
    }
}
