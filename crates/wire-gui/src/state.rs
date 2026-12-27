//! First-run initialization, desktop preferences, and helper utilities for `wire-gui`.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use wire_core::{
    default_config_dir, load_config, save_config, GuardMode, SensitiveMode, TunnelConfig,
    TunnelMode, WireConfig,
};

/// Persisted desktop preferences stored at `~/.wire/gui.json`.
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
