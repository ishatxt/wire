use crate::state::AppState;
use std::sync::Arc;
use std::time::Duration;
use wire_auth::SECRET_WEBHOOK_URL;
use wire_core::{build_webhook_payload, validate_webhook_url, AlertMessage, WireEvent};

#[derive(Clone)]
pub struct Notifier {
    client: reqwest::Client,
}

impl Default for Notifier {
    fn default() -> Self {
        Self::new()
    }
}

impl Notifier {
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(5))
            .user_agent(concat!("wire/", env!("CARGO_PKG_VERSION")))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self { client }
    }

    pub fn dispatch_async(&self, url: String, msg: AlertMessage) {
        let client = self.client.clone();
        tokio::spawn(async move {
            if let Err(err) = send_once(&client, &url, &msg).await {
                tracing::warn!("webhook alert failed ({}): {err}", msg.event);
            }
        });
    }

    pub async fn send_test(&self, url: &str) -> Result<String, String> {
        let valid = validate_webhook_url(url)?;
        let msg = AlertMessage::test();
        let kind = send_once(&self.client, &valid, &msg).await?;
        Ok(kind.to_string())
    }
}

async fn send_once(
    client: &reqwest::Client,
    raw_url: &str,
    msg: &AlertMessage,
) -> Result<&'static str, String> {
    let valid_url = validate_webhook_url(raw_url)?;
    let (kind, payload) = build_webhook_payload(&valid_url, msg);
    let resp = client
        .post(&valid_url)
        .json(&payload)
        .send()
        .await
        .map_err(|e| format!("request failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("webhook returned HTTP {}", resp.status()));
    }
    Ok(kind.as_str())
}

/// Fire a non-blocking native OS desktop popup notification for a pending Guarded approval.
/// Fails silently on headless servers or environments without a notification daemon.
pub fn send_desktop_approval_popup(tool: &str, path: &str, summary: &str) {
    let body = format_approval_popup_body(tool, path, summary);
    tokio::task::spawn_blocking(move || {
        let res = notify_rust::Notification::new()
            .appname("wire")
            .summary("wire — Approval Required")
            .body(&body)
            .timeout(notify_rust::Timeout::Milliseconds(10_000))
            .show();
        if let Err(err) = res {
            tracing::debug!("desktop popup notification skipped: {err}");
        }
    });
}

/// Build a concise human-readable notification body for a pending approval.
pub fn format_approval_popup_body(tool: &str, path: &str, summary: &str) -> String {
    let target = if !path.trim().is_empty() {
        path.trim()
    } else if !summary.trim().is_empty() {
        summary.trim()
    } else {
        "requested action"
    };
    let lower = tool.to_ascii_lowercase();
    let raw = if lower.contains("shell") || lower.contains("exec") || lower.contains("task") {
        format!("AI wants to run: {target}")
    } else if lower.contains("git") {
        format!("AI wants to run git: {target}")
    } else if lower.contains("delete") || lower.contains("remove") {
        format!("AI wants to delete: {target}")
    } else {
        format!("AI wants to edit: {target}")
    };
    let clipped: String = raw.chars().take(160).collect();
    clipped
}

/// Subscribe to `EventBus` and fire non-blocking desktop popups and webhook alerts on approvals and panic lock.
pub fn spawn_notify_listener(
    state: Arc<AppState>,
    mut shutdown_rx: tokio::sync::watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    let mut rx = state.events.subscribe();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                evt = rx.recv() => {
                    match evt {
                        Ok(WireEvent::PendingApproval(view)) => {
                            let (webhook_enabled, desktop_enabled) = {
                                let cfg = state.config.read().await;
                                (
                                    cfg.notify.notify_on_approval,
                                    cfg.notify.desktop_notifications,
                                )
                            };
                            if desktop_enabled {
                                send_desktop_approval_popup(&view.tool, &view.path, &view.summary);
                            }
                            if webhook_enabled {
                                if let Some(url) = state.auth.get_secret(SECRET_WEBHOOK_URL) {
                                    let target = if view.path.is_empty() {
                                        view.summary.clone()
                                    } else {
                                        view.path.clone()
                                    };
                                    state.notifier.dispatch_async(
                                        url,
                                        AlertMessage::approval(&view.route, &view.tool, &target),
                                    );
                                }
                            }
                        }
                        Ok(WireEvent::PanicChanged { panic: true }) => {
                            let enabled = state.config.read().await.notify.notify_on_panic;
                            if enabled {
                                if let Some(url) = state.auth.get_secret(SECRET_WEBHOOK_URL) {
                                    state.notifier.dispatch_async(url, AlertMessage::panic_lock());
                                }
                            }
                        }
                        Ok(_) => {}
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    }
                }
                _ = shutdown_rx.changed() => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_concise_approval_popup_messages() {
        assert_eq!(
            format_approval_popup_body("run_shell", "", "cargo test"),
            "AI wants to run: cargo test"
        );
        assert_eq!(
            format_approval_popup_body("edit_file", "src/main.rs", ""),
            "AI wants to edit: src/main.rs"
        );
        assert_eq!(
            format_approval_popup_body("git_commit", "fix: tray", ""),
            "AI wants to run git: fix: tray"
        );
    }
}
