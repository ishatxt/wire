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

/// Subscribe to `EventBus` and fire non-blocking webhook alerts on approvals and panic lock.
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
                            let enabled = state.config.read().await.notify.notify_on_approval;
                            if enabled {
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
