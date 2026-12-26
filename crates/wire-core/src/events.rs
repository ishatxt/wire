use crate::config::GuardMode;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use tokio::sync::broadcast;
use uuid::Uuid;

pub const MAX_AUDIT_EVENTS: usize = 200;
const BROADCAST_CAPACITY: usize = 256;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditEvent {
    pub id: String,
    pub timestamp: DateTime<Utc>,
    pub tool: String,
    pub route: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub latency_ms: u64,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diff: Option<String>,
}

impl AuditEvent {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        tool: impl Into<String>,
        route: impl Into<String>,
        path: Option<String>,
        latency_ms: u64,
        status: impl Into<String>,
        message: Option<String>,
        snapshot_id: Option<String>,
        diff: Option<String>,
    ) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            timestamp: Utc::now(),
            tool: tool.into(),
            route: route.into(),
            path,
            latency_ms,
            status: status.into(),
            message,
            snapshot_id,
            diff,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingApprovalView {
    pub id: String,
    pub timestamp: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    pub timeout_secs: u64,
    pub tool: String,
    pub route: String,
    pub path: String,
    pub diff: String,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "payload", rename_all = "snake_case")]
pub enum WireEvent {
    Audit(AuditEvent),
    PendingApproval(PendingApprovalView),
    ApprovalResolved {
        id: String,
        status: String,
    },
    ModeChanged {
        guard_mode: GuardMode,
    },
    PanicChanged {
        panic: bool,
    },
    UndoRestored {
        snapshot_id: String,
        path: String,
    },
    TaskStarted {
        id: String,
        slug: String,
        command: String,
    },
    TaskOutput {
        id: String,
        line: String,
    },
    TaskFinished {
        id: String,
        status: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        exit_code: Option<i32>,
    },
    TunnelStatus {
        mode: String,
        state: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        public_url: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<String>,
        restarts: u32,
    },
    FileChanged {
        route: String,
        path: String,
        kind: String,
    },
    FleetUpdated {
        online_count: usize,
        total_count: usize,
    },
    ShellTakeover {
        slug: String,
        active: bool,
    },
}

impl WireEvent {
    pub fn event_name(&self) -> &'static str {
        match self {
            WireEvent::Audit(_) => "audit",
            WireEvent::PendingApproval(_) => "pending_approval",
            WireEvent::ApprovalResolved { .. } => "approval_resolved",
            WireEvent::ModeChanged { .. } => "mode_changed",
            WireEvent::PanicChanged { .. } => "panic_changed",
            WireEvent::UndoRestored { .. } => "undo_restored",
            WireEvent::TaskStarted { .. } => "task_started",
            WireEvent::TaskOutput { .. } => "task_output",
            WireEvent::TaskFinished { .. } => "task_finished",
            WireEvent::TunnelStatus { .. } => "tunnel_status",
            WireEvent::FileChanged { .. } => "file_changed",
            WireEvent::FleetUpdated { .. } => "fleet_updated",
            WireEvent::ShellTakeover { .. } => "shell_takeover",
        }
    }
}

#[derive(Debug)]
pub struct EventBus {
    tx: broadcast::Sender<WireEvent>,
    ring: Mutex<VecDeque<AuditEvent>>,
    total_requests: AtomicU64,
    total_errors: AtomicU64,
    total_latency_ms: AtomicU64,
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new()
    }
}

impl EventBus {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(BROADCAST_CAPACITY);
        Self {
            tx,
            ring: Mutex::new(VecDeque::with_capacity(MAX_AUDIT_EVENTS)),
            total_requests: AtomicU64::new(0),
            total_errors: AtomicU64::new(0),
            total_latency_ms: AtomicU64::new(0),
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<WireEvent> {
        self.tx.subscribe()
    }

    pub fn publish(&self, event: WireEvent) {
        let _ = self.tx.send(event);
    }

    pub fn record_audit(&self, event: AuditEvent) {
        self.total_requests.fetch_add(1, Ordering::Relaxed);
        if event.status != "ok" {
            self.total_errors.fetch_add(1, Ordering::Relaxed);
        }
        self.total_latency_ms
            .fetch_add(event.latency_ms, Ordering::Relaxed);

        match self.ring.lock() {
            Ok(mut guard) => {
                if guard.len() >= MAX_AUDIT_EVENTS {
                    guard.pop_front();
                }
                guard.push_back(event.clone());
            }
            Err(poisoned) => {
                let mut guard = poisoned.into_inner();
                if guard.len() >= MAX_AUDIT_EVENTS {
                    guard.pop_front();
                }
                guard.push_back(event.clone());
            }
        }

        let _ = self.tx.send(WireEvent::Audit(event));
    }

    /// Return recent audit events newest-first.
    pub fn recent_events(&self) -> Vec<AuditEvent> {
        match self.ring.lock() {
            Ok(guard) => guard.iter().rev().cloned().collect(),
            Err(poisoned) => poisoned.into_inner().iter().rev().cloned().collect(),
        }
    }

    pub fn total_requests(&self) -> u64 {
        self.total_requests.load(Ordering::Relaxed)
    }

    pub fn total_errors(&self) -> u64 {
        self.total_errors.load(Ordering::Relaxed)
    }

    pub fn avg_latency_ms(&self) -> f64 {
        let total = self.total_requests.load(Ordering::Relaxed);
        if total == 0 {
            return 0.0;
        }
        let sum = self.total_latency_ms.load(Ordering::Relaxed);
        ((sum as f64 / total as f64) * 10.0).round() / 10.0
    }
}
