use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use sysinfo::{
    CpuRefreshKind, MemoryRefreshKind, ProcessRefreshKind, ProcessesToUpdate, RefreshKind, System,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProcessSnapshot {
    pub pid: u32,
    pub name: String,
    pub cpu_pct: f32,
    pub ram_mb: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SystemStatsSnapshot {
    pub os_name: String,
    pub os_version: String,
    pub hostname: String,
    pub cpu_usage_pct: f32,
    pub core_count: usize,
    pub ram_used_mb: f64,
    pub ram_total_mb: f64,
    pub uptime_secs: u64,
    pub active_shells: usize,
    pub top_processes: Vec<ProcessSnapshot>,
}

/// Shared `sysinfo::System` handle kept warm for accurate CPU delta readings.
#[derive(Clone)]
pub struct SystemMonitor {
    inner: Arc<Mutex<System>>,
}

impl Default for SystemMonitor {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemMonitor {
    pub fn new() -> Self {
        let mut sys = System::new();
        sys.refresh_specifics(
            RefreshKind::nothing()
                .with_cpu(CpuRefreshKind::nothing().with_cpu_usage())
                .with_memory(MemoryRefreshKind::nothing().with_ram()),
        );
        Self {
            inner: Arc::new(Mutex::new(sys)),
        }
    }

    pub fn snapshot(&self, active_shells: usize) -> SystemStatsSnapshot {
        let mut sys = match self.inner.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };

        sys.refresh_specifics(
            RefreshKind::nothing()
                .with_cpu(CpuRefreshKind::nothing().with_cpu_usage())
                .with_memory(MemoryRefreshKind::nothing().with_ram()),
        );
        sys.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing().with_cpu().with_memory(),
        );

        let cpu_usage_pct = ((sys.global_cpu_usage() * 10.0).round() / 10.0).clamp(0.0, 100.0);
        let core_count = sys.cpus().len();
        let ram_used_mb = bytes_to_mb(sys.used_memory());
        let ram_total_mb = bytes_to_mb(sys.total_memory());

        let mut procs: Vec<ProcessSnapshot> = sys
            .processes()
            .values()
            .map(|p| ProcessSnapshot {
                pid: p.pid().as_u32(),
                name: p.name().to_string_lossy().into_owned(),
                cpu_pct: (p.cpu_usage() * 10.0).round() / 10.0,
                ram_mb: bytes_to_mb(p.memory()),
            })
            .collect();

        procs.sort_by(|a, b| {
            b.cpu_pct
                .partial_cmp(&a.cpu_pct)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| {
                    b.ram_mb
                        .partial_cmp(&a.ram_mb)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
        });
        procs.truncate(8);

        SystemStatsSnapshot {
            os_name: System::name().unwrap_or_else(|| std::env::consts::OS.to_string()),
            os_version: System::os_version().unwrap_or_default(),
            hostname: System::host_name().unwrap_or_else(|| "unknown".to_string()),
            cpu_usage_pct,
            core_count,
            ram_used_mb,
            ram_total_mb,
            uptime_secs: System::uptime(),
            active_shells,
            top_processes: procs,
        }
    }

    /// Return the current `wire` daemon RSS memory footprint in MiB.
    pub fn process_ram_mb(&self) -> f64 {
        let mut sys = match self.inner.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        if let Ok(pid) = sysinfo::get_current_pid() {
            sys.refresh_processes_specifics(
                ProcessesToUpdate::Some(&[pid]),
                true,
                ProcessRefreshKind::nothing().with_memory(),
            );
            if let Some(proc_info) = sys.process(pid) {
                return bytes_to_mb(proc_info.memory());
            }
        }
        0.0
    }

    /// Lightweight telemetry sample for the 5-second ring buffer (avoids scanning all processes).
    pub fn sample_cpu_ram(&self) -> (f32, f64, f64) {
        let mut sys = match self.inner.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        sys.refresh_specifics(
            RefreshKind::nothing()
                .with_cpu(CpuRefreshKind::nothing().with_cpu_usage())
                .with_memory(MemoryRefreshKind::nothing().with_ram()),
        );
        let cpu_pct = ((sys.global_cpu_usage() * 10.0).round() / 10.0).clamp(0.0, 100.0);
        let sys_ram_mb = bytes_to_mb(sys.used_memory());
        let mut proc_ram_mb = 0.0;
        if let Ok(pid) = sysinfo::get_current_pid() {
            sys.refresh_processes_specifics(
                ProcessesToUpdate::Some(&[pid]),
                true,
                ProcessRefreshKind::nothing().with_memory(),
            );
            if let Some(p) = sys.process(pid) {
                proc_ram_mb = bytes_to_mb(p.memory());
            }
        }
        (cpu_pct, sys_ram_mb, proc_ram_mb)
    }
}

fn bytes_to_mb(bytes: u64) -> f64 {
    ((bytes as f64 / (1024.0 * 1024.0)) * 10.0).round() / 10.0
}

pub async fn clipboard_read() -> Result<String, String> {
    tokio::task::spawn_blocking(|| {
        let mut cb = arboard::Clipboard::new()
            .map_err(|_| "Clipboard unavailable on headless host".to_string())?;
        cb.get_text()
            .map_err(|e| format!("failed to read clipboard: {e}"))
    })
    .await
    .map_err(|e| format!("clipboard task failed: {e}"))?
}

pub async fn clipboard_write(text: String) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        let mut cb = arboard::Clipboard::new()
            .map_err(|_| "Clipboard unavailable on headless host".to_string())?;
        cb.set_text(text)
            .map_err(|e| format!("failed to write clipboard: {e}"))
    })
    .await
    .map_err(|e| format!("clipboard task failed: {e}"))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_stats_reports_nonzero_memory() {
        let monitor = SystemMonitor::new();
        let snap = monitor.snapshot(0);
        assert!(snap.ram_total_mb > 0.0);
        assert!(snap.core_count >= 1);
    }
}
