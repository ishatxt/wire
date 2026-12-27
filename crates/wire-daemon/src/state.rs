use crate::diagnostics::LogRing;
use crate::gpu::GpuMonitor;
use crate::metrics::MetricsHistory;
use crate::notifier::Notifier;
use crate::oauth::OAuthStore;
use crate::updater::Updater;
use axum::body::Bytes;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::{oneshot, RwLock};
use wire_auth::AuthStore;
use wire_core::{
    default_config_dir, DeltaCache, EventBus, GuardController, UndoStore, WireConfig,
    DEFAULT_DELTA_CAPACITY,
};
use wire_index::IndexManager;
use wire_mesh::FleetRegistry;
use wire_tools::{cached_tools_value, SystemMonitor, TaskManager, WarmShellPool};
use wire_trace::TraceRecorder;
use wire_tunnel::TunnelSupervisor;
use wire_wasm::PluginManager;

/// Callback invoked to open a native OS folder picker on the GUI main thread.
pub type FolderPickerFn = Arc<dyn Fn(oneshot::Sender<Option<String>>) + Send + Sync>;
/// Callback invoked to cleanly shut down the desktop GUI shell and daemon.
pub type QuitFn = Arc<dyn Fn() + Send + Sync>;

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
    pub gpu: Arc<GpuMonitor>,
    pub metrics: Arc<MetricsHistory>,
    pub notifier: Notifier,
    pub tunnel: Arc<TunnelSupervisor>,
    pub index: Arc<IndexManager>,
    pub delta: Arc<DeltaCache>,
    pub fleet: Arc<FleetRegistry>,
    pub plugins: Arc<PluginManager>,
    pub tracer: Arc<TraceRecorder>,
    pub updater: Arc<Updater>,
    pub oauth: Arc<OAuthStore>,
    pub logs: Arc<LogRing>,
    pub started_at: Instant,
    folder_picker: std::sync::RwLock<Option<FolderPickerFn>>,
    quit_cb: std::sync::RwLock<Option<QuitFn>>,
    tools_rw_bytes: RwLock<Option<Bytes>>,
    tools_ro_bytes: RwLock<Option<Bytes>>,
}

impl AppState {
    #[cfg(test)]
    pub fn new(
        config: WireConfig,
        config_path: PathBuf,
        auth: Arc<AuthStore>,
        undo: Arc<UndoStore>,
    ) -> Self {
        Self::new_with_logs(config, config_path, auth, undo, Arc::new(LogRing::new()))
    }

    pub fn new_with_logs(
        config: WireConfig,
        config_path: PathBuf,
        auth: Arc<AuthStore>,
        undo: Arc<UndoStore>,
        logs: Arc<LogRing>,
    ) -> Self {
        let base_dir = config_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(default_config_dir);

        let events = Arc::new(EventBus::new());
        let guard = Arc::new(GuardController::new(config.guard_mode, Arc::clone(&events)));
        let shells = Arc::new(WarmShellPool::new());
        let tasks = Arc::new(TaskManager::new(Arc::clone(&events)));
        let system = SystemMonitor::new();
        let gpu = Arc::new(GpuMonitor::new());
        let metrics = Arc::new(MetricsHistory::new());
        let notifier = Notifier::new();
        let tunnel = Arc::new(TunnelSupervisor::new(
            config.tunnel.clone(),
            config.mcp_port,
            Arc::clone(&auth),
            Arc::clone(&events),
        ));
        let index = Arc::new(IndexManager::new(Arc::clone(&events)));
        let delta = Arc::new(DeltaCache::new(DEFAULT_DELTA_CAPACITY));
        let local_addr = format!("{}:{}", config.bind, config.mcp_port);
        let fleet = Arc::new(FleetRegistry::new("local", local_addr));
        let plugins_dir = base_dir.join("plugins");
        let plugins = Arc::new(
            PluginManager::new(plugins_dir).expect("failed to initialize WASM plugin engine"),
        );
        let tracer = Arc::new(TraceRecorder::new(base_dir.join("traces")));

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
            gpu,
            metrics,
            notifier,
            tunnel,
            index,
            delta,
            fleet,
            plugins,
            tracer,
            updater: Arc::new(Updater::new()),
            oauth: Arc::new(OAuthStore::new()),
            logs,
            started_at: Instant::now(),
            folder_picker: std::sync::RwLock::new(None),
            quit_cb: std::sync::RwLock::new(None),
            tools_rw_bytes: RwLock::new(None),
            tools_ro_bytes: RwLock::new(None),
        }
    }

    /// Attach a desktop main-thread folder picker callback (used by `wire-gui`).
    pub fn set_folder_picker(&self, picker: FolderPickerFn) {
        match self.folder_picker.write() {
            Ok(mut guard) => *guard = Some(picker),
            Err(poisoned) => *poisoned.into_inner() = Some(picker),
        }
    }

    /// Retrieve the attached main-thread folder picker callback, if running inside the desktop shell.
    pub fn folder_picker(&self) -> Option<FolderPickerFn> {
        match self.folder_picker.read() {
            Ok(guard) => guard.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }

    /// Attach a clean shutdown callback (used by `wire-gui` during auto-update restart).
    pub fn set_quit_callback(&self, cb: QuitFn) {
        match self.quit_cb.write() {
            Ok(mut guard) => *guard = Some(cb),
            Err(poisoned) => *poisoned.into_inner() = Some(cb),
        }
    }

    /// Trigger a graceful quit of the host shell if attached; returns `true` when dispatched.
    pub fn request_quit(&self) -> bool {
        let cb = match self.quit_cb.read() {
            Ok(guard) => guard.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        };
        if let Some(f) = cb {
            f();
            true
        } else {
            false
        }
    }

    /// Clear cached `tools/list` JSON payloads after WASM plugin hot-reload/toggle.
    pub async fn invalidate_tools_cache(&self) {
        *self.tools_rw_bytes.write().await = None;
        *self.tools_ro_bytes.write().await = None;
    }

    /// Return pre-serialized `tools/list` result bytes including enabled WASM plugins.
    pub async fn cached_tools_bytes(&self, read_only: bool) -> Bytes {
        let cache = if read_only {
            &self.tools_ro_bytes
        } else {
            &self.tools_rw_bytes
        };
        if let Some(existing) = cache.read().await.as_ref() {
            return existing.clone();
        }

        let mut tools = cached_tools_value(read_only)
            .get("tools")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if !read_only {
            tools.extend(self.plugins.mcp_tool_definitions().await);
        }
        let payload = json!({ "tools": tools });
        let bytes = Bytes::from(
            serde_json::to_vec(&payload).unwrap_or_else(|_| b"{\"tools\":[]}".to_vec()),
        );
        *cache.write().await = Some(bytes.clone());
        bytes
    }
}
