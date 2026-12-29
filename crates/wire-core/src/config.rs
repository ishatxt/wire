use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use thiserror::Error;

pub const DEFAULT_BIND: &str = "127.0.0.1";
pub const DEFAULT_ADMIN_PORT: u16 = 5555;
pub const DEFAULT_MCP_PORT: u16 = 55555;
pub const DEFAULT_QUIC_PORT: u16 = 55556;
pub const DEFAULT_FILE_READ_LINE_LIMIT: usize = 400;
pub const DEFAULT_FILE_WRITE_LINE_LIMIT: usize = 600;
pub const DEFAULT_MAX_READ_BYTES: usize = 131_072;
pub const DEFAULT_MAX_DIR_DEPTH: usize = 4;
pub const DEFAULT_MAX_DIR_ENTRIES: usize = 200;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("config file not found at {0}; run `wire init` first")]
    NotFound(PathBuf),
    #[error("failed to read/write config {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("failed to parse JSON config {path}: {source}")]
    Json {
        path: PathBuf,
        source: serde_json::Error,
    },
    #[error("failed to parse TOML config {path}: {source}")]
    TomlRead {
        path: PathBuf,
        source: toml::de::Error,
    },
    #[error("failed to serialize TOML config: {0}")]
    TomlWrite(#[from] toml::ser::Error),
    #[error("failed to serialize JSON config: {0}")]
    JsonWrite(#[from] serde_json::Error),
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum SensitiveMode {
    /// Block and redact `.env*`, private keys, `.ssh/`, and secret environment variables.
    #[default]
    Strict,
    /// Disable path blocking and content redaction. Use only on trusted isolated hosts.
    Off,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum GuardMode {
    /// Auto-approve file writes and edits immediately.
    #[default]
    Turbo,
    /// Pause file writes and edits until approved or denied in the dashboard.
    Guarded,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum TunnelMode {
    #[default]
    Local,
    CloudflareQuick,
    CloudflareNamed,
    Ngrok,
}

impl TunnelMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            TunnelMode::Local => "local",
            TunnelMode::CloudflareQuick => "cloudflare-quick",
            TunnelMode::CloudflareNamed => "cloudflare-named",
            TunnelMode::Ngrok => "ngrok",
        }
    }

    pub fn parse_mode(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "local" => Some(TunnelMode::Local),
            "cloudflare-quick" | "cf-quick" => Some(TunnelMode::CloudflareQuick),
            "cloudflare-named" | "cf-named" => Some(TunnelMode::CloudflareNamed),
            "ngrok" => Some(TunnelMode::Ngrok),
            _ => None,
        }
    }
}

/// Non-secret tunnel configuration stored in `config.json`.
/// Tokens live exclusively inside `wire-auth`'s AES-256-GCM encrypted `vault.enc`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct TunnelConfig {
    pub mode: TunnelMode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RouteConfig {
    pub path: PathBuf,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default = "default_true")]
    pub sandbox: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sensitive_mode: Option<SensitiveMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// Non-secret notification preferences stored in `config.json`.
/// The webhook URL itself lives encrypted in `wire-auth`'s AES-256-GCM `vault.enc`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct NotifyConfig {
    pub notify_on_approval: bool,
    pub notify_on_panic: bool,
    pub desktop_notifications: bool,
}

impl Default for NotifyConfig {
    fn default() -> Self {
        Self {
            notify_on_approval: true,
            notify_on_panic: true,
            desktop_notifications: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct WireConfig {
    pub bind: String,
    pub admin_port: u16,
    pub mcp_port: u16,
    pub quic_port: u16,
    pub default_root: PathBuf,
    pub allow_all_partitions: bool,
    pub sensitive_mode: SensitiveMode,
    pub guard_mode: GuardMode,
    pub tunnel: TunnelConfig,
    pub notify: NotifyConfig,
    pub file_read_line_limit: usize,
    pub file_write_line_limit: usize,
    pub max_read_bytes: usize,
    pub max_dir_depth: usize,
    pub max_dir_entries: usize,
    pub routes: BTreeMap<String, RouteConfig>,
}

impl Default for WireConfig {
    fn default() -> Self {
        let default_root = dirs::home_dir()
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."));
        Self {
            bind: DEFAULT_BIND.to_string(),
            admin_port: DEFAULT_ADMIN_PORT,
            mcp_port: DEFAULT_MCP_PORT,
            quic_port: DEFAULT_QUIC_PORT,
            default_root,
            allow_all_partitions: false,
            sensitive_mode: SensitiveMode::Strict,
            guard_mode: GuardMode::Turbo,
            tunnel: TunnelConfig::default(),
            notify: NotifyConfig::default(),
            file_read_line_limit: DEFAULT_FILE_READ_LINE_LIMIT,
            file_write_line_limit: DEFAULT_FILE_WRITE_LINE_LIMIT,
            max_read_bytes: DEFAULT_MAX_READ_BYTES,
            max_dir_depth: DEFAULT_MAX_DIR_DEPTH,
            max_dir_entries: DEFAULT_MAX_DIR_ENTRIES,
            routes: BTreeMap::new(),
        }
    }
}

pub fn default_config_dir() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".wire")
}

pub fn default_config_path() -> PathBuf {
    default_config_dir().join("config.json")
}

pub fn is_valid_slug(slug: &str) -> bool {
    !slug.is_empty()
        && slug.len() <= 64
        && !slug.starts_with('-')
        && slug
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn is_toml_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("toml"))
}

pub fn load_config(path: &Path) -> Result<WireConfig, ConfigError> {
    if !path.exists() {
        return Err(ConfigError::NotFound(path.to_path_buf()));
    }
    let raw = fs::read_to_string(path).map_err(|source| ConfigError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    if is_toml_path(path) {
        toml::from_str(&raw).map_err(|source| ConfigError::TomlRead {
            path: path.to_path_buf(),
            source,
        })
    } else {
        serde_json::from_str(&raw).map_err(|source| ConfigError::Json {
            path: path.to_path_buf(),
            source,
        })
    }
}

pub fn save_config(path: &Path, config: &WireConfig) -> Result<(), ConfigError> {
    let serialized = if is_toml_path(path) {
        toml::to_string_pretty(config)?
    } else {
        let mut s = serde_json::to_string_pretty(config)?;
        s.push('\n');
        s
    };

    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|source| ConfigError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }
    }

    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(".wire-config-{}-{seq}.tmp", std::process::id()));

    let write_res = (|| -> std::io::Result<()> {
        let mut file = File::create(&tmp_path)?;
        file.write_all(serialized.as_bytes())?;
        file.sync_all()?;
        Ok(())
    })();

    if let Err(source) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(ConfigError::Io {
            path: tmp_path,
            source,
        });
    }

    if let Err(source) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(ConfigError::Io {
            path: path.to_path_buf(),
            source,
        });
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn json_config_round_trip() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("config.json");

        let mut cfg = WireConfig {
            mcp_port: 54321,
            ..WireConfig::default()
        };
        cfg.routes.insert(
            "demo".to_string(),
            RouteConfig {
                path: dir.path().to_path_buf(),
                read_only: true,
                sandbox: true,
                sensitive_mode: None,
                description: Some("demo repo".to_string()),
            },
        );

        save_config(&path, &cfg).unwrap();
        let loaded = load_config(&path).unwrap();
        assert_eq!(loaded, cfg);
    }

    #[test]
    fn toml_config_round_trip() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("config.toml");

        let cfg = WireConfig {
            admin_port: 6666,
            ..WireConfig::default()
        };
        save_config(&path, &cfg).unwrap();

        let loaded = load_config(&path).unwrap();
        assert_eq!(loaded, cfg);
    }

    #[test]
    fn slug_validation_rules() {
        assert!(is_valid_slug("my-repo_1"));
        assert!(is_valid_slug("wire"));
        assert!(!is_valid_slug(""));
        assert!(!is_valid_slug("-bad"));
        assert!(!is_valid_slug("bad/slug"));
        assert!(!is_valid_slug("../escape"));
        assert!(!is_valid_slug("has space"));
    }
}
