//! Shared state types, command channel, first-run helpers, and preferences for `wire-gui`.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;
use wire_core::{
    default_config_dir, load_config, save_config, GuardMode, SensitiveMode, TunnelConfig,
    TunnelMode, WireConfig, DEFAULT_ADMIN_PORT, DEFAULT_BIND, DEFAULT_MCP_PORT,
};

/// Active navigation tab in the desktop Control Center.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GuiTab {
    #[default]
    Home,
    Folders,
    Keys,
    Tunnel,
    Settings,
}

/// Persisted GUI preferences stored at `~/.wire/gui.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct GuiPreferences {
    pub auto_start_engine: bool,
    pub show_welcome: bool,
}

impl Default for GuiPreferences {
    fn default() -> Self {
        Self {
            auto_start_engine: true,
            show_welcome: true,
        }
    }
}

pub fn preferences_path() -> PathBuf {
    default_config_dir().join("gui.json")
}

pub fn load_preferences(path: &Path) -> GuiPreferences {
    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<GuiPreferences>(&raw).ok())
        .unwrap_or_default()
}

pub fn save_preferences(path: &Path, prefs: &GuiPreferences) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(prefs).map_err(std::io::Error::other)?;
    fs::write(path, json)
}

/// Summary row for a jailed repo route shown in the Folders tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteSummary {
    pub slug: String,
    pub path: PathBuf,
    pub read_only: bool,
    pub strict_secrets: bool,
    pub sandbox: bool,
}

/// Summary row for an API key stored in the encrypted vault.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeySummary {
    pub id: String,
    pub label: String,
    pub key_prefix: String,
    pub scope: String,
    pub active: bool,
    pub revoked: bool,
    pub expired: bool,
}

/// Pending guarded approval displayed as a live Amber popup banner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalItem {
    pub id: String,
    pub tool: String,
    pub route: String,
    pub path: String,
    pub summary: String,
    pub diff: String,
}

/// Compact peer row for the v2.0 Fleet Mesh section.
#[derive(Debug, Clone, PartialEq)]
pub struct FleetNodeSummary {
    pub name: String,
    pub addr: String,
    pub transport: String,
    pub os: String,
    pub online: bool,
    pub ping_ms: f64,
    pub cpu_percent: f32,
    pub ram_percent: f32,
}

/// Diagnostic row produced by the built-in `wire doctor` runner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagnosticRow {
    pub name: String,
    pub status: String,
    pub detail: String,
}

/// Live UI snapshot published by the background Tokio host thread.
#[derive(Debug, Clone)]
pub struct GuiSnapshot {
    pub version: String,
    pub running: bool,
    pub bind: String,
    pub mcp_port: u16,
    pub admin_port: u16,
    pub uptime_secs: u64,
    pub cpu_pct: f32,
    pub proc_ram_mb: f64,
    pub sys_ram_mb: f64,
    pub avg_latency_ms: f64,
    pub total_requests: u64,
    pub guard_mode: GuardMode,
    pub sensitive_mode: SensitiveMode,
    pub panic_locked: bool,
    pub tunnel_mode: TunnelMode,
    pub tunnel_state: String,
    pub tunnel_url: Option<String>,
    pub tunnel_domain: Option<String>,
    pub tunnel_error: Option<String>,
    pub has_cf_token: bool,
    pub has_ngrok_token: bool,
    pub has_webhook: bool,
    pub webhook_masked: Option<String>,
    pub auto_start_engine: bool,
    pub routes: Vec<RouteSummary>,
    pub keys: Vec<KeySummary>,
    pub newly_created_key: Option<String>,
    pub approvals: Vec<ApprovalItem>,
    pub fleet_local_node: String,
    pub fleet_nodes: Vec<FleetNodeSummary>,
    pub doctor_rows: Vec<DiagnosticRow>,
    pub doctor_running: bool,
    pub status_banner: Option<(String, bool)>, // (message, is_error)
}

impl Default for GuiSnapshot {
    fn default() -> Self {
        Self {
            version: env!("CARGO_PKG_VERSION").to_string(),
            running: false,
            bind: DEFAULT_BIND.to_string(),
            mcp_port: DEFAULT_MCP_PORT,
            admin_port: DEFAULT_ADMIN_PORT,
            uptime_secs: 0,
            cpu_pct: 0.0,
            proc_ram_mb: 0.0,
            sys_ram_mb: 0.0,
            avg_latency_ms: 0.0,
            total_requests: 0,
            guard_mode: GuardMode::Guarded,
            sensitive_mode: SensitiveMode::Strict,
            panic_locked: false,
            tunnel_mode: TunnelMode::Local,
            tunnel_state: "local".to_string(),
            tunnel_url: None,
            tunnel_domain: None,
            tunnel_error: None,
            has_cf_token: false,
            has_ngrok_token: false,
            has_webhook: false,
            webhook_masked: None,
            auto_start_engine: true,
            routes: Vec::new(),
            keys: Vec::new(),
            newly_created_key: None,
            approvals: Vec::new(),
            fleet_local_node: "local".to_string(),
            fleet_nodes: Vec::new(),
            doctor_rows: Vec::new(),
            doctor_running: false,
            status_banner: None,
        }
    }
}

/// Commands dispatched from the `egui` UI thread to the Tokio engine host.
#[derive(Debug, Clone)]
pub enum GuiCommand {
    StartEngine,
    StopEngine,
    SetGuardMode(GuardMode),
    SetPanic(bool),
    ResolveApproval {
        id: String,
        approved: bool,
    },
    AddRoute {
        slug: String,
        path: PathBuf,
        read_only: bool,
        strict_secrets: bool,
        sandbox: bool,
    },
    UpdateRoute {
        slug: String,
        read_only: bool,
        strict_secrets: bool,
        sandbox: bool,
    },
    RemoveRoute {
        slug: String,
    },
    CreateKey {
        label: String,
        scope: String,
        ttl: String,
    },
    ClearCreatedKey,
    RevokeKey {
        id: String,
    },
    SetTunnel {
        mode: TunnelMode,
        token: Option<String>,
        domain: Option<String>,
    },
    SetWebhook {
        url: String,
    },
    TestWebhook,
    SetAutoStart(bool),
    InstallService,
    RunDoctor,
    ClearBanner,
    Shutdown,
}

/// Thread-safe handle shared between the native GUI and the daemon host thread.
#[derive(Clone)]
pub struct GuiBridge {
    cmd_tx: mpsc::UnboundedSender<GuiCommand>,
    snapshot: Arc<Mutex<GuiSnapshot>>,
}

impl GuiBridge {
    pub fn new(initial: GuiSnapshot) -> (Self, mpsc::UnboundedReceiver<GuiCommand>) {
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        (
            Self {
                cmd_tx,
                snapshot: Arc::new(Mutex::new(initial)),
            },
            cmd_rx,
        )
    }

    pub fn send(&self, cmd: GuiCommand) {
        let _ = self.cmd_tx.send(cmd);
    }

    pub fn snapshot(&self) -> GuiSnapshot {
        match self.snapshot.lock() {
            Ok(g) => g.clone(),
            Err(p) => p.into_inner().clone(),
        }
    }

    pub fn update_snapshot<F: FnOnce(&mut GuiSnapshot)>(&self, f: F) {
        let mut guard = match self.snapshot.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        f(&mut guard);
    }
}

/// Convert any folder path into a valid `wire` route slug (lowercase ASCII `[a-z0-9-_]`).
pub fn slugify_folder_name(path: &Path) -> String {
    let raw = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "project".to_string());
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_alphanumeric() || lower == '_' {
            out.push(lower);
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    let trimmed = out.trim_matches(['-', '_']).to_string();
    let clipped: String = trimmed.chars().take(48).collect();
    if clipped.is_empty() {
        "project".to_string()
    } else {
        clipped
    }
}

/// Generate a beginner-ready MCP client JSON configuration snippet.
pub fn mcp_config_snippet(endpoint_url: &str, api_key: Option<&str>) -> String {
    let token = api_key.unwrap_or("YOUR_WIRE_API_KEY");
    serde_json::to_string_pretty(&serde_json::json!({
        "mcpServers": {
            "wire": {
                "url": endpoint_url,
                "headers": {
                    "Authorization": format!("Bearer {token}")
                }
            }
        }
    }))
    .unwrap_or_else(|_| format!("{{\"url\":\"{endpoint_url}\"}}"))
}

/// Silently initialize `~/.wire/config.json` with beginner-safe defaults (`local`, `guarded`).
/// Returns `(config, was_created)`.
pub fn ensure_first_run_config(cfg_path: &Path) -> Result<(WireConfig, bool), String> {
    if cfg_path.exists() {
        let cfg = load_config(cfg_path).map_err(|e| e.to_string())?;
        return Ok((cfg, false));
    }
    let cfg = WireConfig {
        guard_mode: GuardMode::Guarded,
        sensitive_mode: SensitiveMode::Strict,
        tunnel: TunnelConfig {
            mode: TunnelMode::Local,
            domain: None,
        },
        ..WireConfig::default()
    };
    save_config(cfg_path, &cfg).map_err(|e| e.to_string())?;
    Ok((cfg, true))
}
