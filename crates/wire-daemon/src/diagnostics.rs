//! 1-click redacted diagnostics export with strict secret/PII scrubbing
//! and a bounded in-memory ring buffer for recent WARN/ERROR log lines.

use crate::state::AppState;
use regex::Regex;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex, OnceLock};
use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::layer::{Context, Layer};
use wire_core::{redact_secrets, SensitiveMode};
use wire_sandbox::detect_capabilities;

const MAX_LOG_RING_ENTRIES: usize = 64;
const EXPORT_LOG_LIMIT: usize = 30;
const EXPORT_AUDIT_LIMIT: usize = 20;

/// Bounded, thread-safe ring buffer holding pre-scrubbed WARN/ERROR tracing lines.
pub struct LogRing {
    entries: Mutex<VecDeque<String>>,
}

impl Default for LogRing {
    fn default() -> Self {
        Self::new()
    }
}

impl LogRing {
    pub fn new() -> Self {
        Self {
            entries: Mutex::new(VecDeque::with_capacity(MAX_LOG_RING_ENTRIES)),
        }
    }

    pub fn push_sanitized(&self, raw: &str) {
        let cleaned = scrub_diagnostics(raw);
        if cleaned.trim().is_empty() {
            return;
        }
        let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        if guard.len() >= MAX_LOG_RING_ENTRIES {
            guard.pop_front();
        }
        guard.push_back(cleaned);
    }

    /// Return the most recent `max_lines` log entries in chronological order.
    pub fn recent(&self, max_lines: usize) -> Vec<String> {
        let guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        let skip = guard.len().saturating_sub(max_lines);
        guard.iter().skip(skip).cloned().collect()
    }
}

/// `tracing_subscriber::Layer` capturing WARN/ERROR messages into a shared `LogRing`.
pub struct LogRingLayer {
    ring: Arc<LogRing>,
}

impl LogRingLayer {
    pub fn new(ring: Arc<LogRing>) -> Self {
        Self { ring }
    }
}

struct MessageVisitor {
    buf: String,
}

impl Visit for MessageVisitor {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if !self.buf.is_empty() {
            self.buf.push(' ');
        }
        if field.name() == "message" {
            let _ = write!(self.buf, "{value:?}");
        } else {
            let _ = write!(self.buf, "{}={value:?}", field.name());
        }
    }
}

impl<S: Subscriber> Layer<S> for LogRingLayer {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let level = *event.metadata().level();
        if level > Level::WARN {
            return;
        }
        let mut visitor = MessageVisitor { buf: String::new() };
        event.record(&mut visitor);
        let ts = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ");
        let line = format!(
            "{ts} {level} {}: {}",
            event.metadata().target(),
            visitor.buf
        );
        self.ring.push_sanitized(&line);
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct DiagnosticsReport {
    pub generated_at: String,
    pub markdown: String,
    pub summary: Value,
}

struct ScrubRules {
    wire_key: Regex,
    bearer: Regex,
    kv_secret: Regex,
    webhook: Regex,
    jwt: Regex,
}

fn scrub_rules() -> &'static ScrubRules {
    static RULES: OnceLock<ScrubRules> = OnceLock::new();
    RULES.get_or_init(|| ScrubRules {
        wire_key: Regex::new(r"wire_[A-Za-z0-9_-]{8,}").expect("valid wire key regex"),
        bearer: Regex::new(r"(?i)bearer\s+[A-Za-z0-9._~+/=-]{6,}").expect("valid bearer regex"),
        kv_secret: Regex::new(
            r#"(?i)(access_token|auth_token|token|secret|password|passwd|api_key|webhook_url)\s*([:=])\s*[^\s&"',;]+"#,
        )
        .expect("valid kv secret regex"),
        webhook: Regex::new(
            r"https://(?:(?:canary|ptb)\.)?discord(?:app)?\.com/api/webhooks/[^\s'<>]+|https://hooks\.slack\.com/services/[^\s'<>]+",
        )
        .expect("valid webhook regex"),
        jwt: Regex::new(r"\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\b")
            .expect("valid jwt regex"),
    })
}

/// Strictly scrub API keys, bearer tokens, webhooks, JWTs, secrets, home directories, and usernames.
pub fn scrub_diagnostics(raw: &str) -> String {
    if raw.is_empty() {
        return String::new();
    }

    let rules = scrub_rules();
    let mut s = redact_secrets(raw, SensitiveMode::Strict);
    s = rules
        .wire_key
        .replace_all(&s, "wire_[REDACTED]")
        .into_owned();
    s = rules
        .bearer
        .replace_all(&s, "Bearer [REDACTED]")
        .into_owned();
    s = rules
        .webhook
        .replace_all(&s, "[REDACTED_WEBHOOK_URL]")
        .into_owned();
    s = rules.jwt.replace_all(&s, "[REDACTED_JWT]").into_owned();
    s = rules
        .kv_secret
        .replace_all(&s, "${1}${2}[REDACTED]")
        .into_owned();

    if let Some(home) = dirs::home_dir() {
        let home_str = home.to_string_lossy();
        if home_str.len() >= 3 {
            s = s.replace(home_str.as_ref(), "<HOME>");
            let alt = home_str.replace('\\', "/");
            if alt != home_str.as_ref() {
                s = s.replace(&alt, "<HOME>");
            }
        }
    }

    if let Some(user) = std::env::var("USER")
        .ok()
        .or_else(|| std::env::var("USERNAME").ok())
    {
        let u = user.trim();
        if u.len() >= 3 && !matches!(u, "root" | "app" | "user" | "admin") {
            s = s.replace(&format!("/home/{u}"), "/home/<USER>");
            s = s.replace(&format!("/Users/{u}"), "/Users/<USER>");
            s = s.replace(&format!("C:\\Users\\{u}"), "C:\\Users\\<USER>");
            if u.len() >= 4 {
                s = s.replace(u, "<USER>");
            }
        }
    }

    s
}

/// Mask public tunnel hostnames while preserving local loopback indicators.
pub fn redact_tunnel_url(url: &str) -> String {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let Ok(parsed) = reqwest::Url::parse(trimmed) else {
        return "[REDACTED_URL]".to_string();
    };
    let Some(host) = parsed.host_str() else {
        return "[REDACTED_URL]".to_string();
    };
    let lower = host.to_ascii_lowercase();
    if lower == "127.0.0.1" || lower == "localhost" || lower == "::1" {
        return trimmed.to_string();
    }
    if lower.ends_with(".trycloudflare.com") {
        return format!("{}://***.trycloudflare.com", parsed.scheme());
    }
    if lower.ends_with(".ngrok-free.app") {
        return format!("{}://***.ngrok-free.app", parsed.scheme());
    }
    if lower.ends_with(".ngrok.io") {
        return format!("{}://***.ngrok.io", parsed.scheme());
    }
    format!("{}://***.redacted", parsed.scheme())
}

/// Generate a sanitized Markdown diagnostics report and structured summary JSON.
pub async fn build_diagnostics_report(state: &AppState) -> DiagnosticsReport {
    let generated_at = chrono::Utc::now().to_rfc3339();
    let cfg = state.config.read().await;
    let tunnel = state.tunnel.status().await;
    let guard_mode = state.guard.mode().await;
    let panic = state.auth.is_panic();
    let uptime_secs = state.started_at.elapsed().as_secs();
    let rss_mb = state.system.process_ram_mb();
    let index_stats = state.index.stats();
    let delta_stats = state.delta.stats();
    let fleet = state.fleet.snapshot().await;
    let plugin_count = state.plugins.list().await.len();
    let sandbox = detect_capabilities();
    let active_keys = state.auth.active_key_count();
    let pending_approvals = state.guard.list_pending().len();
    let active_shells = state.shells.active_count();
    let total_requests = state.events.total_requests();
    let error_count = state.events.total_errors();
    let avg_latency_ms = state.events.avg_latency_ms();

    let tunnel_url_redacted = tunnel.public_url.as_deref().map(redact_tunnel_url);
    let log_lines = state.logs.recent(EXPORT_LOG_LIMIT);
    let non_ok_events: Vec<String> = state
        .events
        .recent_events()
        .into_iter()
        .filter(|e| e.status != "ok")
        .take(EXPORT_AUDIT_LIMIT)
        .map(|e| {
            let msg = e.message.as_deref().unwrap_or("-");
            scrub_diagnostics(&format!(
                "{} [{}] {} ({}) {}ms: {}",
                e.timestamp.format("%H:%M:%SZ"),
                e.status,
                e.tool,
                e.route,
                e.latency_ms,
                msg
            ))
        })
        .collect();

    let route_lines: Vec<String> = cfg
        .routes
        .iter()
        .map(|(slug, rc)| {
            let mode = if rc.read_only { "ro" } else { "rw" };
            let redacted_path = scrub_diagnostics(&rc.path.display().to_string());
            format!(
                "- `/mcp/d/{slug}` [{mode}, sandbox={}] -> `{redacted_path}`",
                rc.sandbox
            )
        })
        .collect();

    let version = env!("CARGO_PKG_VERSION");
    let os = std::env::consts::OS;
    let arch = std::env::consts::ARCH;

    let mut md = String::new();
    let _ = writeln!(md, "# wire Diagnostics Report (Redacted)");
    let _ = writeln!(md, "- Generated: `{generated_at}`");
    let _ = writeln!(md, "- Version: `v{version}`");
    let _ = writeln!(md, "- Platform: `{os}/{arch}`");
    let _ = writeln!(md, "- Uptime: `{uptime_secs}s`");
    let _ = writeln!(md, "- Process RSS: `{rss_mb:.1} MB`");
    let _ = writeln!(md);
    let _ = writeln!(md, "## Runtime State");
    let _ = writeln!(
        md,
        "- Guard Mode: `{guard_mode:?}` | Panic Lock: `{panic}` | Pending Approvals: `{pending_approvals}`"
    );
    let _ = writeln!(
        md,
        "- Sensitive Mode: `{:?}` | Active API Keys: `{active_keys}`",
        cfg.sensitive_mode
    );
    let _ = writeln!(
        md,
        "- Requests: `{total_requests}` | Errors: `{error_count}` | Avg Latency: `{avg_latency_ms:.1} ms` | Warm Shells: `{active_shells}`"
    );
    let _ = writeln!(
        md,
        "- Tunnel: mode=`{}` state=`{}` url=`{}`",
        tunnel.mode.as_str(),
        tunnel.state.as_str(),
        tunnel_url_redacted.as_deref().unwrap_or("none")
    );
    let _ = writeln!(
        md,
        "- Sandbox: `{}` (available=`{}`) — {}",
        sandbox.mechanism,
        sandbox.available,
        scrub_diagnostics(&sandbox.detail)
    );
    let _ = writeln!(
        md,
        "- Index: repos=`{}` files=`{}` trigrams=`{}` | Delta Cache: entries=`{}` bytes_saved=`{}`",
        index_stats.repos_watched,
        index_stats.files_indexed,
        index_stats.trigrams_count,
        delta_stats.cached_entries,
        delta_stats.bytes_saved
    );
    let _ = writeln!(
        md,
        "- WASM Plugins: `{plugin_count}` | Fleet Peers: `{}` online / `{}` total",
        fleet.online_count, fleet.total_count
    );
    let _ = writeln!(md);
    let _ = writeln!(md, "## Routes ({})", cfg.routes.len());
    if route_lines.is_empty() {
        let _ = writeln!(md, "_No jailed routes configured._");
    } else {
        for line in &route_lines {
            let _ = writeln!(md, "{line}");
        }
    }
    let _ = writeln!(md);
    let _ = writeln!(md, "## Recent Warnings / Errors (Last {})", log_lines.len());
    if log_lines.is_empty() {
        let _ = writeln!(md, "_None recorded._");
    } else {
        let _ = writeln!(md, "```text");
        for line in &log_lines {
            let _ = writeln!(md, "{line}");
        }
        let _ = writeln!(md, "```");
    }
    if !non_ok_events.is_empty() {
        let _ = writeln!(md);
        let _ = writeln!(
            md,
            "## Recent Non-OK Audit Events ({})",
            non_ok_events.len()
        );
        let _ = writeln!(md, "```text");
        for line in &non_ok_events {
            let _ = writeln!(md, "{line}");
        }
        let _ = writeln!(md, "```");
    }

    let summary = json!({
        "version": version,
        "os": os,
        "arch": arch,
        "uptime_secs": uptime_secs,
        "rss_mb": rss_mb,
        "guard_mode": guard_mode,
        "panic": panic,
        "routes_count": cfg.routes.len(),
        "plugins_count": plugin_count,
        "fleet_online": fleet.online_count,
        "fleet_total": fleet.total_count,
        "tunnel_mode": tunnel.mode.as_str(),
        "tunnel_state": tunnel.state.as_str(),
        "tunnel_url": tunnel_url_redacted,
        "warnings_count": log_lines.len(),
        "sandbox_available": sandbox.available,
    });

    DiagnosticsReport {
        generated_at,
        markdown: scrub_diagnostics(&md),
        summary,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrubs_tokens_webhooks_jwts_and_keys() {
        let sample = concat!(
            "Authorization: Bearer abcDEF123456.xyz789\n",
            "key=wire_ABCDEFGHIJKLMNOP123456\n",
            "url=https://discord.com/api/webhooks/123456/secretTokenHere\n",
            "jwt=eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U\n",
            "OPENAI_API_KEY=sk-proj-1234567890abcdefghij\n",
        );
        let out = scrub_diagnostics(sample);
        assert!(!out.contains("abcDEF123456"));
        assert!(!out.contains("wire_ABCDEFGHIJKLMNOP123456"));
        assert!(!out.contains("secretTokenHere"));
        assert!(!out.contains("eyJhbGciOiJIUzI1NiJ9"));
        assert!(!out.contains("sk-proj-1234567890abcdefghij"));
        assert!(out.contains("wire_[REDACTED]"));
        assert!(out.contains("[REDACTED_WEBHOOK_URL]"));
    }

    #[test]
    fn redacts_tunnel_hostnames_but_keeps_localhost() {
        assert_eq!(
            redact_tunnel_url("https://happy-cat-42.trycloudflare.com/mcp"),
            "https://***.trycloudflare.com"
        );
        assert_eq!(
            redact_tunnel_url("https://my-host.ngrok-free.app/mcp"),
            "https://***.ngrok-free.app"
        );
        assert_eq!(
            redact_tunnel_url("http://127.0.0.1:55555/mcp"),
            "http://127.0.0.1:55555/mcp"
        );
    }

    #[test]
    fn log_ring_bounds_and_scrubs_entries() {
        let ring = LogRing::new();
        for i in 0..80 {
            ring.push_sanitized(&format!("warn #{i} wire_SECRETVALUE12345"));
        }
        let recent = ring.recent(30);
        assert_eq!(recent.len(), 30);
        assert!(recent.iter().all(|l| !l.contains("SECRETVALUE12345")));
        assert!(recent.last().unwrap().contains("warn #79"));
    }
}
