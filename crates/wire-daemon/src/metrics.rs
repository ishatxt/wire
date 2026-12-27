use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

pub const MAX_METRICS_BUCKETS: usize = 720;
pub const METRICS_SAMPLE_INTERVAL_SECS: u64 = 5;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MetricBucket {
    pub timestamp: DateTime<Utc>,
    pub requests_count: u64,
    pub total_requests: u64,
    pub avg_latency_ms: f64,
    pub cpu_percent: f32,
    pub ram_mb: f64,
    pub process_ram_mb: f64,
    pub active_tasks: usize,
    pub error_count: u64,
    pub total_errors: u64,
}

/// Bounded in-memory ring buffer storing the last 720 five-second telemetry buckets (1 hour).
#[derive(Debug)]
pub struct MetricsHistory {
    buckets: Mutex<VecDeque<MetricBucket>>,
    last_total_requests: AtomicU64,
    last_total_errors: AtomicU64,
}

impl Default for MetricsHistory {
    fn default() -> Self {
        Self::new()
    }
}

impl MetricsHistory {
    pub fn new() -> Self {
        Self {
            buckets: Mutex::new(VecDeque::with_capacity(MAX_METRICS_BUCKETS)),
            last_total_requests: AtomicU64::new(0),
            last_total_errors: AtomicU64::new(0),
        }
    }

    pub fn push(&self, bucket: MetricBucket) {
        self.last_total_requests
            .store(bucket.total_requests, Ordering::Relaxed);
        self.last_total_errors
            .store(bucket.total_errors, Ordering::Relaxed);
        match self.buckets.lock() {
            Ok(mut guard) => {
                if guard.len() >= MAX_METRICS_BUCKETS {
                    guard.pop_front();
                }
                guard.push_back(bucket);
            }
            Err(poisoned) => {
                let mut guard = poisoned.into_inner();
                if guard.len() >= MAX_METRICS_BUCKETS {
                    guard.pop_front();
                }
                guard.push_back(bucket);
            }
        }
    }

    /// Record a live sample computing request and error deltas since the previous bucket.
    #[allow(clippy::too_many_arguments)]
    pub fn record_sample(
        &self,
        total_requests: u64,
        total_errors: u64,
        avg_latency_ms: f64,
        cpu_percent: f32,
        ram_mb: f64,
        process_ram_mb: f64,
        active_tasks: usize,
    ) {
        let prev_req = self.last_total_requests.load(Ordering::Relaxed);
        let prev_err = self.last_total_errors.load(Ordering::Relaxed);
        self.push(MetricBucket {
            timestamp: Utc::now(),
            requests_count: total_requests.saturating_sub(prev_req),
            total_requests,
            avg_latency_ms,
            cpu_percent,
            ram_mb,
            process_ram_mb,
            active_tasks,
            error_count: total_errors.saturating_sub(prev_err),
            total_errors,
        });
    }

    /// Return stored buckets in chronological order (oldest first, newest last).
    pub fn snapshot(&self) -> Vec<MetricBucket> {
        match self.buckets.lock() {
            Ok(guard) => guard.iter().cloned().collect(),
            Err(poisoned) => poisoned.into_inner().iter().cloned().collect(),
        }
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        match self.buckets.lock() {
            Ok(guard) => guard.len(),
            Err(poisoned) => poisoned.into_inner().len(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_buffer_caps_at_max_buckets_oldest_evicted() {
        let history = MetricsHistory::new();
        let total = (MAX_METRICS_BUCKETS + 25) as u64;
        for i in 0..total {
            history.record_sample(i * 2, i, 1.5, 12.0, 2048.0, 4.8, 1);
        }
        assert_eq!(history.len(), MAX_METRICS_BUCKETS);
        let snap = history.snapshot();
        assert_eq!(snap.len(), MAX_METRICS_BUCKETS);
        // Oldest 25 entries (0..25) were evicted, so first remaining has total_requests == 25 * 2.
        assert_eq!(snap.first().unwrap().total_requests, 50);
        assert_eq!(snap.last().unwrap().total_requests, (total - 1) * 2);
        assert_eq!(snap.last().unwrap().requests_count, 2);
        assert_eq!(snap.last().unwrap().total_errors, total - 1);
        assert_eq!(snap.last().unwrap().error_count, 1);
    }
}
