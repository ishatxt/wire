//! Lightweight, non-blocking cached GPU telemetry reader for `/api/stats`.
//!
//! Samples every 5 seconds on a background Tokio task via:
//! 1. `nvidia-smi` (with `CREATE_NO_WINDOW` on Windows and a strict timeout), or
//! 2. Linux `/sys/class/drm/card*/device/gpu_busy_percent` fallback (AMD/Intel sysfs).
//!
//! Returns `None` cleanly on headless VMs or hosts without a supported GPU.

use std::sync::{Arc, RwLock};
use std::time::Duration;
use tokio::process::Command;
use tokio::sync::watch;

const GPU_SAMPLE_INTERVAL_SECS: u64 = 5;
const GPU_PROBE_TIMEOUT_MS: u64 = 1500;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Default)]
pub struct GpuSnapshot {
    pub gpu_percent: Option<f32>,
    pub gpu_name: Option<String>,
    pub gpu_temp_c: Option<f32>,
}

#[derive(Clone, Default)]
pub struct GpuMonitor {
    inner: Arc<RwLock<GpuSnapshot>>,
}

impl GpuMonitor {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(RwLock::new(GpuSnapshot::default())),
        }
    }

    pub fn snapshot(&self) -> GpuSnapshot {
        match self.inner.read() {
            Ok(guard) => guard.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }

    fn store(&self, next: GpuSnapshot) {
        match self.inner.write() {
            Ok(mut guard) => *guard = next,
            Err(poisoned) => *poisoned.into_inner() = next,
        }
    }

    /// Spawn a background task refreshing cached GPU metrics until `shutdown_rx` fires.
    pub fn spawn_updater(
        self: &Arc<Self>,
        mut shutdown_rx: watch::Receiver<bool>,
    ) -> tokio::task::JoinHandle<()> {
        let monitor = Arc::clone(self);
        tokio::spawn(async move {
            // Probe immediately on startup so the first /api/stats call has GPU data if present.
            let initial = probe_gpu().await;
            let has_nvidia = initial.gpu_name.is_some() && initial.gpu_percent.is_some();
            monitor.store(initial);

            let mut use_nvidia = has_nvidia;
            let mut ticker = tokio::time::interval(Duration::from_secs(GPU_SAMPLE_INTERVAL_SECS));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            // Consume the immediate first tick so we don't double-probe right away.
            ticker.tick().await;

            loop {
                tokio::select! {
                    _ = ticker.tick() => {
                        let next = if use_nvidia {
                            match probe_nvidia_smi().await {
                                Some(snap) => snap,
                                None => {
                                    use_nvidia = false;
                                    probe_sysfs_gpu()
                                }
                            }
                        } else {
                            probe_sysfs_gpu()
                        };
                        monitor.store(next);
                    }
                    _ = shutdown_rx.changed() => {
                        if *shutdown_rx.borrow() {
                            break;
                        }
                    }
                }
            }
        })
    }
}

async fn probe_gpu() -> GpuSnapshot {
    if let Some(snap) = probe_nvidia_smi().await {
        return snap;
    }
    probe_sysfs_gpu()
}

async fn probe_nvidia_smi() -> Option<GpuSnapshot> {
    let mut cmd = Command::new("nvidia-smi");
    cmd.args([
        "--query-gpu=utilization.gpu,name,temperature.gpu",
        "--format=csv,noheader,nounits",
    ])
    .kill_on_drop(true);

    #[cfg(target_os = "windows")]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let output = tokio::time::timeout(Duration::from_millis(GPU_PROBE_TIMEOUT_MS), cmd.output())
        .await
        .ok()?
        .ok()?;
    if !output.status.success() {
        return None;
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_nvidia_smi_csv(&stdout)
}

pub fn parse_nvidia_smi_csv(raw: &str) -> Option<GpuSnapshot> {
    let line = raw.lines().map(str::trim).find(|l| !l.is_empty())?;
    let mut parts = line.splitn(3, ',').map(str::trim);
    let util_str = parts.next()?;
    let name_str = parts.next().unwrap_or("");
    let temp_str = parts.next().unwrap_or("");

    let gpu_percent = util_str.parse::<f32>().ok().map(|v| v.clamp(0.0, 100.0))?;
    let gpu_name = if name_str.is_empty() {
        None
    } else {
        Some(name_str.to_string())
    };
    let gpu_temp_c = temp_str.parse::<f32>().ok();

    Some(GpuSnapshot {
        gpu_percent: Some(gpu_percent),
        gpu_name,
        gpu_temp_c,
    })
}

#[cfg(target_os = "linux")]
fn probe_sysfs_gpu() -> GpuSnapshot {
    let Ok(entries) = std::fs::read_dir("/sys/class/drm") else {
        return GpuSnapshot::default();
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        // Match card0, card1, ... (skip connector entries like card0-DP-1).
        if !name_str.starts_with("card") || name_str.contains('-') {
            continue;
        }
        let dev_dir = entry.path().join("device");
        let busy_path = dev_dir.join("gpu_busy_percent");
        let Ok(raw_busy) = std::fs::read_to_string(&busy_path) else {
            continue;
        };
        let Ok(util) = raw_busy.trim().parse::<f32>() else {
            continue;
        };
        let gpu_name = read_sysfs_gpu_name(&dev_dir);
        let gpu_temp_c = read_sysfs_gpu_temp(&dev_dir);
        return GpuSnapshot {
            gpu_percent: Some(util.clamp(0.0, 100.0)),
            gpu_name,
            gpu_temp_c,
        };
    }
    GpuSnapshot::default()
}

#[cfg(target_os = "linux")]
fn read_sysfs_gpu_name(dev_dir: &std::path::Path) -> Option<String> {
    let vendor = std::fs::read_to_string(dev_dir.join("vendor")).ok();
    match vendor.as_deref().map(str::trim) {
        Some("0x1002") => Some("AMD GPU".to_string()),
        Some("0x8086") => Some("Intel GPU".to_string()),
        Some("0x10de") => Some("NVIDIA GPU".to_string()),
        _ => Some("GPU".to_string()),
    }
}

#[cfg(target_os = "linux")]
fn read_sysfs_gpu_temp(dev_dir: &std::path::Path) -> Option<f32> {
    let hwmon_dir = dev_dir.join("hwmon");
    let entries = std::fs::read_dir(hwmon_dir).ok()?;
    for entry in entries.flatten() {
        let temp_path = entry.path().join("temp1_input");
        if let Ok(raw) = std::fs::read_to_string(temp_path) {
            if let Ok(millideg) = raw.trim().parse::<f32>() {
                return Some((millideg / 1000.0 * 10.0).round() / 10.0);
            }
        }
    }
    None
}

#[cfg(not(target_os = "linux"))]
fn probe_sysfs_gpu() -> GpuSnapshot {
    GpuSnapshot::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nvidia_smi_csv_row() {
        let parsed = parse_nvidia_smi_csv("42, NVIDIA GeForce RTX 4080, 61\n").unwrap();
        assert_eq!(parsed.gpu_percent, Some(42.0));
        assert_eq!(parsed.gpu_name.as_deref(), Some("NVIDIA GeForce RTX 4080"));
        assert_eq!(parsed.gpu_temp_c, Some(61.0));
    }

    #[test]
    fn handles_invalid_nvidia_smi_output() {
        assert!(parse_nvidia_smi_csv("N/A, Unknown, N/A\n").is_none());
        assert!(parse_nvidia_smi_csv("").is_none());
    }
}
