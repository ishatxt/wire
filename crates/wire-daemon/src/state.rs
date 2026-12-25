use crate::metrics::MetricsHistory;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::RwLock;
use wire_auth::AuthStore;
use wire_core::{EventBus, GuardController, UndoStore, WireConfig};
use wire_tools::{cached_tools_value, SystemMonitor, TaskManager, WarmShellPool};
use wire_tunnel::TunnelSupervisor;

pub struct AppState {
    pub config: RwLock<WireConfig>,
    pub config_path: PathBuf,
    pub auth: Arc<AuthStore>,
    pub undo: Arc<UndoStore>,
    pub guard: Arc<GuardController>,
    pub events: Arc<EventBus>,
    pub shells: Arc<WarmShellPool>,
    pub tasks: Arc<TaskManager>,
    pub system: SystemMonitor,
    pub metrics: Arc<MetricsHistory>,
    pub tunnel: Arc<TunnelSupervisor>,
    pub started_at: Instant,
    tools_rw: &'static Value,
    tools_ro: &'static Value,
}

impl AppState {
    pub fn new(
        config: WireConfig,
        config_path: PathBuf,
        auth: Arc<AuthStore>,
        undo: Arc<UndoStore>,
    ) -> Self {
        let events = Arc::new(EventBus::new());
        let guard = Arc::new(GuardController::new(config.guard_mode, Arc::clone(&events)));
        let shells = Arc::new(WarmShellPool::new());
        let tasks = Arc::new(TaskManager::new(Arc::clone(&events)));
        let system = SystemMonitor::new();
        let metrics = Arc::new(MetricsHistory::new());
        let tunnel = Arc::new(TunnelSupervisor::new(
            config.tunnel.clone(),
            config.mcp_port,
            Arc::clone(&auth),
            Arc::clone(&events),
        ));

        Self {
            config: RwLock::new(config),
            config_path,
            auth,
            undo,
            guard,
            events,
            shells,
            tasks,
            system,
            metrics,
            tunnel,
            started_at: Instant::now(),
            // Pre-warm cached tool schemas so `tools/list` responds instantaneously.
            tools_rw: cached_tools_value(false),
            tools_ro: cached_tools_value(true),
        }
    }

    pub fn cached_tools(&self, read_only: bool) -> &'static Value {
        if read_only {
            self.tools_ro
        } else {
            self.tools_rw
        }
    }
}
