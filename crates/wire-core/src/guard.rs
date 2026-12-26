use crate::config::GuardMode;
use crate::events::{EventBus, PendingApprovalView, WireEvent};
use chrono::{Duration as ChronoDuration, Utc};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{oneshot, RwLock};
use uuid::Uuid;

pub const DEFAULT_APPROVAL_TIMEOUT_SECS: u64 = 60;

struct PendingEntry {
    view: PendingApprovalView,
    tx: oneshot::Sender<bool>,
}

pub struct GuardController {
    mode: RwLock<GuardMode>,
    pending: Mutex<BTreeMap<String, PendingEntry>>,
    events: Arc<EventBus>,
    timeout_secs: u64,
}

impl GuardController {
    pub fn new(initial_mode: GuardMode, events: Arc<EventBus>) -> Self {
        Self {
            mode: RwLock::new(initial_mode),
            pending: Mutex::new(BTreeMap::new()),
            events,
            timeout_secs: DEFAULT_APPROVAL_TIMEOUT_SECS,
        }
    }

    pub async fn mode(&self) -> GuardMode {
        *self.mode.read().await
    }

    pub async fn set_mode(&self, next: GuardMode) {
        *self.mode.write().await = next;
        self.events
            .publish(WireEvent::ModeChanged { guard_mode: next });
    }

    pub fn list_pending(&self) -> Vec<PendingApprovalView> {
        let guard = match self.pending.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        let mut items: Vec<PendingApprovalView> = guard.values().map(|e| e.view.clone()).collect();
        items.sort_by_key(|a| a.timestamp);
        items
    }

    /// Wait for user approval when in `Guarded` mode. Returns `Ok(())` immediately in `Turbo`.
    pub async fn request_approval(
        &self,
        tool: &str,
        route: &str,
        path: &str,
        diff: &str,
        summary: &str,
    ) -> Result<(), String> {
        if self.mode().await == GuardMode::Turbo {
            return Ok(());
        }

        let id = Uuid::new_v4().to_string();
        let now = Utc::now();
        let expires_at = now + ChronoDuration::seconds(self.timeout_secs as i64);
        let view = PendingApprovalView {
            id: id.clone(),
            timestamp: now,
            expires_at,
            timeout_secs: self.timeout_secs,
            tool: tool.to_string(),
            route: route.to_string(),
            path: path.to_string(),
            diff: diff.to_string(),
            summary: summary.to_string(),
        };

        let (tx, rx) = oneshot::channel::<bool>();
        {
            let mut guard = match self.pending.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            guard.insert(
                id.clone(),
                PendingEntry {
                    view: view.clone(),
                    tx,
                },
            );
        }

        self.events.publish(WireEvent::PendingApproval(view));

        let wait_res = tokio::time::timeout(Duration::from_secs(self.timeout_secs), rx).await;
        match wait_res {
            Ok(Ok(true)) => Ok(()),
            Ok(Ok(false)) => Err("action denied by user in wire dashboard".to_string()),
            Ok(Err(_)) => Err("action cancelled before approval".to_string()),
            Err(_) => {
                let mut guard = match self.pending.lock() {
                    Ok(g) => g,
                    Err(poisoned) => poisoned.into_inner(),
                };
                guard.remove(&id);
                self.events.publish(WireEvent::ApprovalResolved {
                    id,
                    status: "timeout".to_string(),
                });
                Err(format!(
                    "approval timed out after {}s (auto-denied)",
                    self.timeout_secs
                ))
            }
        }
    }

    /// Resolve a pending approval request. Returns `true` if the ID existed and was resolved.
    pub fn resolve(&self, id: &str, approved: bool) -> bool {
        let entry = {
            let mut guard = match self.pending.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            guard.remove(id)
        };

        let Some(entry) = entry else {
            return false;
        };

        let _ = entry.tx.send(approved);
        let status = if approved { "approved" } else { "denied" };
        self.events.publish(WireEvent::ApprovalResolved {
            id: id.to_string(),
            status: status.to_string(),
        });
        true
    }

    /// Immediately deny all pending approvals (e.g. when Panic Lock is triggered).
    pub fn deny_all(&self) {
        let drained: Vec<(String, PendingEntry)> = {
            let mut guard = match self.pending.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            std::mem::take(&mut *guard).into_iter().collect()
        };

        for (id, entry) in drained {
            let _ = entry.tx.send(false);
            self.events.publish(WireEvent::ApprovalResolved {
                id,
                status: "panic_denied".to_string(),
            });
        }
    }
}
