use crate::diagnostics::LogRing;
use crate::gpu::GpuMonitor;
use crate::metrics::MetricsHistory;
use crate::notifier::Notifier;
use crate::oauth::OAuthStore;
use crate::pty_manager::PtyManager;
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
    pub pty: Arc<PtyManager>,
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
        let pty = Arc::new(PtyManager::new());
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
            pty,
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
        augment_core_tool_schemas(&mut tools);
        tools.extend(pty_mcp_tool_definitions(read_only));
        if !read_only {
            tools.push(edit_batch_tool_definition());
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

fn augment_core_tool_schemas(tools: &mut [Value]) {
    for tool in tools.iter_mut() {
        let Some(name) = tool.get("name").and_then(Value::as_str).map(str::to_string) else {
            continue;
        };
        let Some(props) = tool
            .get_mut("inputSchema")
            .and_then(|s| s.get_mut("properties"))
            .and_then(Value::as_object_mut)
        else {
            continue;
        };

        match name.as_str() {
            "read_file" => {
                props.insert(
                    "offset".to_string(),
                    json!({ "type": "integer", "minimum": 1, "description": "Optional 1-based line offset cursor (alias for start_line)." }),
                );
                props.insert(
                    "limit".to_string(),
                    json!({ "type": "integer", "minimum": 1, "description": "Optional maximum lines to return (capped by file_read_line_limit)." }),
                );
            }
            "write_file" => {
                props.insert(
                    "allow_large_write".to_string(),
                    json!({ "type": "boolean", "default": false, "description": "Override file_write_line_limit for intentional full-file rewrites." }),
                );
            }
            "list_dir" => {
                props.insert(
                    "max_depth".to_string(),
                    json!({ "type": "integer", "minimum": 1, "maximum": 16, "description": "Optional recursive depth cap (defaults to config max_dir_depth)." }),
                );
            }
            "edit_file" => {
                props.insert(
                    "expected_replacements".to_string(),
                    json!({ "type": "integer", "minimum": 1, "default": 1, "description": "Safety guard: abort without writing if match count differs." }),
                );
                props.insert(
                    "similarity_threshold".to_string(),
                    json!({ "type": "number", "minimum": 0.0, "maximum": 1.0, "default": 0.85, "description": "Fuzzy match threshold for Tier 3 fallback." }),
                );
                props.insert(
                    "dry_run".to_string(),
                    json!({ "type": "boolean", "default": false, "description": "Preview inline {-old-}{+new+} diff and similarity without modifying disk." }),
                );
            }
            _ => {}
        }
    }
}

fn edit_batch_tool_definition() -> Value {
    json!({
        "name": "edit_batch",
        "description": "Apply multiple exact, whitespace-normalized, or fuzzy surgical edits atomically across one or more jailed files with rollback and Time-Travel Undo.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "edits": {
                    "type": "array",
                    "minItems": 1,
                    "description": "Ordered list of surgical hunks to apply atomically.",
                    "items": {
                        "type": "object",
                        "properties": {
                            "path": { "type": "string", "description": "Target file path within jail." },
                            "old_text": { "type": "string", "description": "Text block to match (exact, whitespace-normalized, or fuzzy)." },
                            "new_text": { "type": "string", "description": "Replacement text block." },
                            "expected_replacements": { "type": "integer", "minimum": 1, "default": 1 },
                            "similarity_threshold": { "type": "number", "minimum": 0.0, "maximum": 1.0, "default": 0.85 },
                            "replace_all": { "type": "boolean", "default": false }
                        },
                        "required": ["path", "old_text", "new_text"]
                    }
                },
                "dry_run": { "type": "boolean", "default": false, "description": "Validate and preview all hunks without writing to disk." }
            },
            "required": ["edits"]
        }
    })
}

fn pty_mcp_tool_definitions(read_only: bool) -> Vec<Value> {
    let mut defs = vec![
        json!({
            "name": "read_process_output",
            "description": "Read paginated output from an interactive PTY session with optional ANSI/spinner/duplicate compression.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session_id": { "type": "string", "description": "PTY session identifier returned by start_process." },
                    "offset": { "type": "integer", "minimum": 0, "default": 0, "description": "Zero-based line offset cursor." },
                    "length": { "type": "integer", "minimum": 1, "maximum": 2000, "default": 200, "description": "Maximum number of lines to return." },
                    "compress": { "type": "boolean", "default": true, "description": "Strip ANSI codes, collapse carriage-return spinners, and deduplicate repeated lines." }
                },
                "required": ["session_id"]
            }
        }),
        json!({
            "name": "list_processes",
            "description": "List active and recently exited interactive PTY sessions with PID, command, uptime, and status.",
            "inputSchema": {
                "type": "object",
                "properties": {}
            }
        }),
    ];

    if !read_only {
        defs.push(json!({
            "name": "start_process",
            "description": "Spawn a persistent interactive PTY process (shell, REPL, dev server, psql, cargo, ssh) inside the approved Repo Jail.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "command": { "type": "string", "description": "Command to execute inside the PTY (empty string opens default interactive shell)." },
                    "cwd": { "type": "string", "description": "Optional working directory relative to (or inside) the approved Repo Jail." },
                    "cols": { "type": "integer", "minimum": 20, "maximum": 400, "default": 120 },
                    "rows": { "type": "integer", "minimum": 5, "maximum": 200, "default": 32 }
                },
                "required": ["command"]
            }
        }));
        defs.push(json!({
            "name": "interact_process",
            "description": "Send stdin text or control keys (such as \\n or \\x03 for Ctrl+C) to a running interactive PTY session and return fresh output.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session_id": { "type": "string", "description": "Target PTY session identifier." },
                    "input": { "type": "string", "description": "Text or control bytes to write to stdin." },
                    "wait_ms": { "type": "integer", "minimum": 0, "maximum": 5000, "default": 200, "description": "Milliseconds to wait for fresh output after writing stdin." },
                    "compress": { "type": "boolean", "default": true, "description": "Compress output to reduce token usage." }
                },
                "required": ["session_id", "input"]
            }
        }));
        defs.push(json!({
            "name": "kill_process",
            "description": "Cleanly terminate a running interactive PTY session and reap its resources.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session_id": { "type": "string", "description": "Target PTY session identifier." }
                },
                "required": ["session_id"]
            }
        }));
    }

    defs
}
