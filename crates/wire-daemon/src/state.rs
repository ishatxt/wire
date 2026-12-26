use crate::metrics::MetricsHistory;
use crate::notifier::Notifier;
use axum::body::Bytes;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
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
    pub notifier: Notifier,
    pub tunnel: Arc<TunnelSupervisor>,
    pub started_at: Instant,
    tools_rw_bytes: &'static Bytes,
    tools_ro_bytes: &'static Bytes,
}

fn cached_tools_result_bytes(read_only: bool) -> &'static Bytes {
    static RW_BYTES: OnceLock<Bytes> = OnceLock::new();
    static RO_BYTES: OnceLock<Bytes> = OnceLock::new();

    if read_only {
        RO_BYTES.get_or_init(|| {
            let val: &Value = cached_tools_value(true);
            Bytes::from(serde_json::to_vec(val).unwrap_or_else(|_| b"{\"tools\":[]}".to_vec()))
        })
    } else {
        RW_BYTES.get_or_init(|| {
            let val: &Value = cached_tools_value(false);
            Bytes::from(serde_json::to_vec(val).unwrap_or_else(|_| b"{\"tools\":[]}".to_vec()))
        })
    }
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
        let notifier = Notifier::new();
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
            notifier,
            tunnel,
            started_at: Instant::now(),
            // Pre-serialize `tools/list` JSON bytes once for <0.2ms zero-re-serialization replies.
            tools_rw_bytes: cached_tools_result_bytes(false),
            tools_ro_bytes: cached_tools_result_bytes(true),
        }
    }

    pub fn cached_tools_bytes(&self, read_only: bool) -> &'static Bytes {
        if read_only {
            self.tools_ro_bytes
        } else {
            self.tools_rw_bytes
        }
    }
}
