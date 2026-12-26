use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WebhookKind {
    Ntfy,
    Discord,
    Slack,
    Generic,
}

impl WebhookKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            WebhookKind::Ntfy => "ntfy",
            WebhookKind::Discord => "discord",
            WebhookKind::Slack => "slack",
            WebhookKind::Generic => "generic",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AlertMessage {
    pub event: String,
    pub title: String,
    pub route: String,
    pub tool: String,
    pub target: String,
    pub severity: String,
    pub timestamp: DateTime<Utc>,
}

impl AlertMessage {
    pub fn approval(route: &str, tool: &str, target: &str) -> Self {
        Self {
            event: "approval_required".to_string(),
            title: "wire approval required".to_string(),
            route: route.to_string(),
            tool: tool.to_string(),
            target: truncate_target(target, 240),
            severity: "warning".to_string(),
            timestamp: Utc::now(),
        }
    }

    pub fn panic_lock() -> Self {
        Self {
            event: "panic_lock".to_string(),
            title: "wire Panic Kill-Switch engaged".to_string(),
            route: "global".to_string(),
            tool: "panic".to_string(),
            target: "All MCP requests blocked with 503; tasks & shells terminated.".to_string(),
            severity: "critical".to_string(),
            timestamp: Utc::now(),
        }
    }

    pub fn test() -> Self {
        Self {
            event: "test_alert".to_string(),
            title: "wire test notification".to_string(),
            route: "global".to_string(),
            tool: "notify".to_string(),
            target: "Push alert bridge is configured and reachable.".to_string(),
            severity: "info".to_string(),
            timestamp: Utc::now(),
        }
    }

    pub fn summary_line(&self) -> String {
        format!(
            "[{}] {} on {} — {}",
            self.route, self.tool, self.title, self.target
        )
    }
}

fn truncate_target(raw: &str, max_chars: usize) -> String {
    let single_line = raw.lines().next().unwrap_or(raw).trim();
    if single_line.chars().count() <= max_chars {
        single_line.to_string()
    } else {
        let clipped: String = single_line.chars().take(max_chars).collect();
        format!("{clipped}...")
    }
}

/// Validate a user-supplied webhook URL (HTTPS or loopback HTTP only).
pub fn validate_webhook_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("webhook URL must not be empty".to_string());
    }
    if trimmed.len() > 2048 {
        return Err("webhook URL is too long".to_string());
    }
    if let Some(rest) = trimmed.strip_prefix("https://") {
        if rest.is_empty() || rest.starts_with('/') || rest.contains(char::is_whitespace) {
            return Err("invalid https:// webhook URL".to_string());
        }
        return Ok(trimmed.to_string());
    }
    if let Some(rest) = trimmed.strip_prefix("http://") {
        let host = rest.split(['/', ':', '?']).next().unwrap_or("");
        if host == "127.0.0.1" || host == "localhost" {
            return Ok(trimmed.to_string());
        }
        return Err("plain http:// webhooks are allowed only for localhost/127.0.0.1".to_string());
    }
    Err("webhook URL must start with https://".to_string())
}

pub fn detect_webhook_kind(url: &str) -> WebhookKind {
    let lower = url.to_ascii_lowercase();
    if lower.contains("discord.com/api/webhooks") || lower.contains("discordapp.com/api/webhooks") {
        WebhookKind::Discord
    } else if lower.contains("hooks.slack.com/") {
        WebhookKind::Slack
    } else if lower.contains("ntfy.sh/") || lower.contains("/ntfy/") {
        WebhookKind::Ntfy
    } else {
        WebhookKind::Generic
    }
}

/// Format an outgoing alert payload matching `ntfy.sh`, Discord, Slack, or generic JSON.
pub fn build_webhook_payload(url: &str, msg: &AlertMessage) -> (WebhookKind, Value) {
    let kind = detect_webhook_kind(url);
    let body = match kind {
        WebhookKind::Discord => {
            let color = match msg.severity.as_str() {
                "critical" => 0xF43F5E,
                "warning" => 0xF59E0B,
                _ => 0xFF4D00,
            };
            json!({
                "username": "wire",
                "embeds": [{
                    "title": msg.title,
                    "description": msg.target,
                    "color": color,
                    "fields": [
                        { "name": "Route", "value": msg.route, "inline": true },
                        { "name": "Tool", "value": msg.tool, "inline": true },
                    ],
                    "timestamp": msg.timestamp.to_rfc3339(),
                }]
            })
        }
        WebhookKind::Slack => {
            json!({
                "text": msg.summary_line(),
                "blocks": [{
                    "type": "section",
                    "text": {
                        "type": "mrkdwn",
                        "text": format!(
                            "*{}*\n*Route:* `{}`  *Tool:* `{}`\n{}",
                            msg.title, msg.route, msg.tool, msg.target
                        ),
                    }
                }]
            })
        }
        WebhookKind::Ntfy => {
            let priority = match msg.severity.as_str() {
                "critical" => 5,
                "warning" => 4,
                _ => 3,
            };
            let tags = match msg.severity.as_str() {
                "critical" => vec!["rotating_light", "shield"],
                "warning" => vec!["warning", "lock"],
                _ => vec!["zap"],
            };
            json!({
                "title": msg.title,
                "message": format!("[{}] {} — {}", msg.route, msg.tool, msg.target),
                "priority": priority,
                "tags": tags,
            })
        }
        WebhookKind::Generic => {
            json!({
                "source": "wire",
                "event": msg.event,
                "title": msg.title,
                "route": msg.route,
                "tool": msg.tool,
                "target": msg.target,
                "severity": msg.severity,
                "timestamp": msg.timestamp.to_rfc3339(),
            })
        }
    };
    (kind, body)
}

/// Mask a webhook URL so admin APIs never leak bearer tokens to the browser.
pub fn mask_webhook_url(raw: &str) -> String {
    let Ok(valid) = validate_webhook_url(raw) else {
        return "configured".to_string();
    };
    let Some((scheme, rest)) = valid.split_once("://") else {
        return "configured".to_string();
    };
    let host = rest.split('/').next().unwrap_or(rest);
    format!("{scheme}://{host}/•••")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn webhook_url_validation_blocks_insecure_remote_http() {
        assert!(validate_webhook_url("https://ntfy.sh/my-wire-topic").is_ok());
        assert!(validate_webhook_url("https://discord.com/api/webhooks/123/abc").is_ok());
        assert!(validate_webhook_url("http://127.0.0.1:9999/hook").is_ok());
        assert!(validate_webhook_url("http://example.com/hook").is_err());
        assert!(validate_webhook_url("ftp://example.com/hook").is_err());
        assert!(validate_webhook_url("   ").is_err());
    }

    #[test]
    fn payload_formatter_matches_provider_schemas() {
        let msg = AlertMessage::approval("d/wire", "git_commit", "crates/wire-tools/src/git.rs");

        let (k_disc, v_disc) =
            build_webhook_payload("https://discord.com/api/webhooks/1/tok", &msg);
        assert_eq!(k_disc, WebhookKind::Discord);
        assert_eq!(v_disc["embeds"][0]["title"], "wire approval required");
        assert_eq!(v_disc["embeds"][0]["fields"][0]["value"], "d/wire");

        let (k_slack, v_slack) =
            build_webhook_payload("https://hooks.slack.com/services/T/B/X", &msg);
        assert_eq!(k_slack, WebhookKind::Slack);
        assert!(v_slack["text"].as_str().unwrap().contains("git_commit"));

        let (k_ntfy, v_ntfy) = build_webhook_payload("https://ntfy.sh/wire-dev", &msg);
        assert_eq!(k_ntfy, WebhookKind::Ntfy);
        assert_eq!(v_ntfy["priority"], 4);

        let (k_gen, v_gen) = build_webhook_payload("https://example.com/hooks/wire", &msg);
        assert_eq!(k_gen, WebhookKind::Generic);
        assert_eq!(v_gen["event"], "approval_required");
        assert_eq!(v_gen["tool"], "git_commit");
    }

    #[test]
    fn mask_webhook_hides_secret_path() {
        let masked = mask_webhook_url("https://discord.com/api/webhooks/12345/supersecret");
        assert_eq!(masked, "https://discord.com/•••");
        assert!(!masked.contains("supersecret"));
    }
}
