use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::process::Stdio;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::process::{Child, Command};
use tokio::sync::{watch, RwLock};
use tokio::time::Instant;
use wire_auth::{AuthStore, SECRET_CF_TOKEN, SECRET_NGROK_TOKEN};
use wire_core::{EventBus, TunnelConfig, TunnelMode, WireEvent};

const SUPERVISOR_TICK_SECS: u64 = 5;
const SLEEP_JUMP_THRESHOLD_SECS: u64 = 15;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TunnelState {
    Local,
    Starting,
    Online,
    Restarting,
    MissingBinary,
    Error,
}

impl TunnelState {
    pub fn as_str(&self) -> &'static str {
        match self {
            TunnelState::Local => "local",
            TunnelState::Starting => "starting",
            TunnelState::Online => "online",
            TunnelState::Restarting => "restarting",
            TunnelState::MissingBinary => "missing_binary",
            TunnelState::Error => "error",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TunnelStatus {
    pub mode: TunnelMode,
    pub state: TunnelState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub public_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub binary_hint: Option<String>,
    pub restarts: u32,
    pub has_cf_token: bool,
    pub has_ngrok_token: bool,
}

/// Extract `https://<random>.trycloudflare.com` from `cloudflared` stderr output.
pub fn extract_trycloudflare_url(line: &str) -> Option<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"https://[a-z0-9-]+\.trycloudflare\.com").expect("valid trycloudflare regex")
    });
    re.find(line).map(|m| m.as_str().to_string())
}

/// Return `true` when wall-clock time jumped significantly ahead of monotonic time (sleep/wake).
pub fn detect_sleep_wake_jump(
    mono_elapsed: Duration,
    wall_elapsed: Duration,
    threshold: Duration,
) -> bool {
    wall_elapsed > mono_elapsed.saturating_add(threshold)
}

/// Exponential backoff sequence: `2s -> 5s -> 15s`.
pub fn backoff_delay_secs(attempt: u32) -> u64 {
    match attempt {
        0 => 2,
        1 => 5,
        _ => 15,
    }
}

pub fn install_hint(mode: TunnelMode) -> &'static str {
    match mode {
        TunnelMode::CloudflareQuick | TunnelMode::CloudflareNamed => {
            if cfg!(windows) {
                "Install cloudflared: winget install --id Cloudflare.cloudflared"
            } else {
                "Install cloudflared: brew install cloudflared (or https://developers.cloudflare.com/cloudflare-one/connections/connect-networks/downloads/)"
            }
        }
        TunnelMode::Ngrok => {
            if cfg!(windows) {
                "Install ngrok: winget install ngrok.ngrok"
            } else {
                "Install ngrok: brew install ngrok (or https://ngrok.com/download)"
            }
        }
        TunnelMode::Local => "",
    }
}

fn normalize_domain_url(domain: Option<&str>) -> Option<String> {
    let d = domain?.trim().trim_end_matches('/');
    if d.is_empty() {
        return None;
    }
    if d.starts_with("https://") || d.starts_with("http://") {
        Some(d.to_string())
    } else {
        Some(format!("https://{d}"))
    }
}

pub struct TunnelSupervisor {
    mcp_port: u16,
    auth: Arc<AuthStore>,
    events: Arc<EventBus>,
    status: Arc<RwLock<TunnelStatus>>,
    cfg_tx: watch::Sender<(TunnelConfig, u64)>,
    shutdown_tx: watch::Sender<bool>,
}

impl TunnelSupervisor {
    pub fn new(
        initial_cfg: TunnelConfig,
        mcp_port: u16,
        auth: Arc<AuthStore>,
        events: Arc<EventBus>,
    ) -> Self {
        let initial_url = if initial_cfg.mode == TunnelMode::Local {
            Some(format!("http://127.0.0.1:{mcp_port}"))
        } else {
            None
        };
        let initial_state = if initial_cfg.mode == TunnelMode::Local {
            TunnelState::Local
        } else {
            TunnelState::Starting
        };
        let status = TunnelStatus {
            mode: initial_cfg.mode,
            state: initial_state,
            public_url: initial_url,
            domain: initial_cfg.domain.clone(),
            error: None,
            binary_hint: None,
            restarts: 0,
            has_cf_token: auth.has_secret(SECRET_CF_TOKEN),
            has_ngrok_token: auth.has_secret(SECRET_NGROK_TOKEN),
        };

        let (cfg_tx, _) = watch::channel((initial_cfg, 0u64));
        let (shutdown_tx, _) = watch::channel(false);

        Self {
            mcp_port,
            auth,
            events,
            status: Arc::new(RwLock::new(status)),
            cfg_tx,
            shutdown_tx,
        }
    }

    pub async fn status(&self) -> TunnelStatus {
        let mut s = self.status.read().await.clone();
        s.has_cf_token = self.auth.has_secret(SECRET_CF_TOKEN);
        s.has_ngrok_token = self.auth.has_secret(SECRET_NGROK_TOKEN);
        s
    }

    /// Reconfigure tunnel mode/domain (or trigger restart after updating encrypted token).
    pub fn reconfigure(&self, cfg: TunnelConfig) {
        let next_gen = self.cfg_tx.borrow().1.wrapping_add(1);
        let _ = self.cfg_tx.send((cfg, next_gen));
    }

    pub fn shutdown(&self) {
        let _ = self.shutdown_tx.send(true);
    }

    pub fn start(&self) {
        let mcp_port = self.mcp_port;
        let auth = Arc::clone(&self.auth);
        let events = Arc::clone(&self.events);
        let status = Arc::clone(&self.status);
        let mut cfg_rx = self.cfg_tx.subscribe();
        let mut shutdown_rx = self.shutdown_tx.subscribe();

        tokio::spawn(async move {
            let mut active_child: Option<Child> = None;
            let mut restarts: u32 = 0;
            let mut attempt: u32 = 0;
            let mut blocked_missing_binary = false;
            let mut last_mono = Instant::now();
            let mut last_wall = SystemTime::now();

            loop {
                if *shutdown_rx.borrow() {
                    stop_child(&mut active_child).await;
                    break;
                }

                let (cfg, run_gen) = cfg_rx.borrow().clone();
                if cfg.mode == TunnelMode::Local {
                    stop_child(&mut active_child).await;
                    blocked_missing_binary = false;
                    attempt = 0;
                    update_status(
                        &status,
                        &events,
                        &auth,
                        TunnelStatus {
                            mode: TunnelMode::Local,
                            state: TunnelState::Local,
                            public_url: Some(format!("http://127.0.0.1:{mcp_port}")),
                            domain: cfg.domain.clone(),
                            error: None,
                            binary_hint: None,
                            restarts,
                            has_cf_token: false,
                            has_ngrok_token: false,
                        },
                    )
                    .await;

                    tokio::select! {
                        _ = cfg_rx.changed() => continue,
                        _ = shutdown_rx.changed() => {
                            if *shutdown_rx.borrow() { break; }
                        }
                    }
                    continue;
                }

                if blocked_missing_binary {
                    tokio::select! {
                        _ = cfg_rx.changed() => {
                            blocked_missing_binary = false;
                            attempt = 0;
                            continue;
                        }
                        _ = shutdown_rx.changed() => {
                            if *shutdown_rx.borrow() { break; }
                        }
                    }
                    continue;
                }

                update_status(
                    &status,
                    &events,
                    &auth,
                    TunnelStatus {
                        mode: cfg.mode,
                        state: if attempt == 0 {
                            TunnelState::Starting
                        } else {
                            TunnelState::Restarting
                        },
                        public_url: None,
                        domain: cfg.domain.clone(),
                        error: None,
                        binary_hint: None,
                        restarts,
                        has_cf_token: false,
                        has_ngrok_token: false,
                    },
                )
                .await;

                let spawn_ctx = SpawnCtx {
                    mcp_port,
                    auth: &auth,
                    status: &status,
                    events: &events,
                    restarts,
                    cfg_rx: cfg_rx.clone(),
                    run_gen,
                };
                match spawn_tunnel_process(&cfg, spawn_ctx).await {
                    Ok(child) => {
                        active_child = Some(child);
                        attempt = 0;
                        last_mono = Instant::now();
                        last_wall = SystemTime::now();
                    }
                    Err(SpawnErr::MissingBinary(msg)) => {
                        blocked_missing_binary = true;
                        update_status(
                            &status,
                            &events,
                            &auth,
                            TunnelStatus {
                                mode: cfg.mode,
                                state: TunnelState::MissingBinary,
                                public_url: None,
                                domain: cfg.domain.clone(),
                                error: Some(msg),
                                binary_hint: Some(install_hint(cfg.mode).to_string()),
                                restarts,
                                has_cf_token: false,
                                has_ngrok_token: false,
                            },
                        )
                        .await;
                        continue;
                    }
                    Err(SpawnErr::Other(msg)) => {
                        let wait = backoff_delay_secs(attempt);
                        attempt = attempt.saturating_add(1);
                        restarts = restarts.saturating_add(1);
                        update_status(
                            &status,
                            &events,
                            &auth,
                            TunnelStatus {
                                mode: cfg.mode,
                                state: TunnelState::Error,
                                public_url: None,
                                domain: cfg.domain.clone(),
                                error: Some(msg),
                                binary_hint: None,
                                restarts,
                                has_cf_token: false,
                                has_ngrok_token: false,
                            },
                        )
                        .await;

                        tokio::select! {
                            _ = tokio::time::sleep(Duration::from_secs(wait)) => continue,
                            _ = cfg_rx.changed() => { attempt = 0; continue; }
                            _ = shutdown_rx.changed() => {
                                if *shutdown_rx.borrow() { break; }
                            }
                        }
                        continue;
                    }
                }

                // 5-second sleep/wake + child liveness supervisor loop.
                let mut reconfig_or_restart = false;
                while !reconfig_or_restart {
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_secs(SUPERVISOR_TICK_SECS)) => {
                            let now_mono = Instant::now();
                            let now_wall = SystemTime::now();
                            let mono_elapsed = now_mono.duration_since(last_mono);
                            let wall_elapsed = now_wall
                                .duration_since(last_wall)
                                .unwrap_or(Duration::ZERO);
                            last_mono = now_mono;
                            last_wall = now_wall;

                            if detect_sleep_wake_jump(
                                mono_elapsed,
                                wall_elapsed,
                                Duration::from_secs(SLEEP_JUMP_THRESHOLD_SECS),
                            ) {
                                tracing::warn!("sleep/wake clock jump detected; restarting tunnel");
                                stop_child(&mut active_child).await;
                                restarts = restarts.saturating_add(1);
                                let wait = backoff_delay_secs(attempt);
                                attempt = attempt.saturating_add(1);
                                tokio::time::sleep(Duration::from_secs(wait)).await;
                                reconfig_or_restart = true;
                                continue;
                            }

                            if let Some(child) = active_child.as_mut() {
                                if let Ok(Some(exit)) = child.try_wait() {
                                    tracing::warn!("tunnel process exited ({exit}); restarting");
                                    active_child = None;
                                    restarts = restarts.saturating_add(1);
                                    let wait = backoff_delay_secs(attempt);
                                    attempt = attempt.saturating_add(1);
                                    tokio::time::sleep(Duration::from_secs(wait)).await;
                                    reconfig_or_restart = true;
                                }
                            }
                        }
                        _ = cfg_rx.changed() => {
                            stop_child(&mut active_child).await;
                            attempt = 0;
                            blocked_missing_binary = false;
                            reconfig_or_restart = true;
                        }
                        _ = shutdown_rx.changed() => {
                            if *shutdown_rx.borrow() {
                                stop_child(&mut active_child).await;
                                return;
                            }
                        }
                    }
                }
            }
        });
    }
}

enum SpawnErr {
    MissingBinary(String),
    Other(String),
}

struct SpawnCtx<'a> {
    mcp_port: u16,
    auth: &'a Arc<AuthStore>,
    status: &'a Arc<RwLock<TunnelStatus>>,
    events: &'a Arc<EventBus>,
    restarts: u32,
    cfg_rx: watch::Receiver<(TunnelConfig, u64)>,
    run_gen: u64,
}

async fn spawn_tunnel_process(cfg: &TunnelConfig, ctx: SpawnCtx<'_>) -> Result<Child, SpawnErr> {
    let SpawnCtx {
        mcp_port,
        auth,
        status,
        events,
        restarts,
        cfg_rx,
        run_gen,
    } = ctx;
    match cfg.mode {
        TunnelMode::Local => Err(SpawnErr::Other("local mode has no child process".to_string())),
        TunnelMode::CloudflareQuick => {
            let mut cmd = Command::new("cloudflared");
            cmd.args(["tunnel", "--url", &format!("http://127.0.0.1:{mcp_port}")])
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .kill_on_drop(true);

            let mut child = cmd.spawn().map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    SpawnErr::MissingBinary("cloudflared binary not found on PATH".to_string())
                } else {
                    SpawnErr::Other(format!("failed to start cloudflared: {e}"))
                }
            })?;

            if let Some(stderr) = child.stderr.take() {
                let status_c = Arc::clone(status);
                let events_c = Arc::clone(events);
                let auth_c = Arc::clone(auth);
                let domain_c = cfg.domain.clone();
                let cfg_rx_c = cfg_rx.clone();
                tokio::spawn(async move {
                    let mut lines = BufReader::new(stderr).lines();
                    while let Ok(Some(line)) = lines.next_line().await {
                        if cfg_rx_c.borrow().1 != run_gen {
                            break;
                        }
                        if let Some(url) = extract_trycloudflare_url(&line) {
                            update_status(
                                &status_c,
                                &events_c,
                                &auth_c,
                                TunnelStatus {
                                    mode: TunnelMode::CloudflareQuick,
                                    state: TunnelState::Online,
                                    public_url: Some(url),
                                    domain: domain_c.clone(),
                                    error: None,
                                    binary_hint: None,
                                    restarts,
                                    has_cf_token: false,
                                    has_ngrok_token: false,
                                },
                            )
                            .await;
                        }
                    }
                });
            }

            Ok(child)
        }
        TunnelMode::CloudflareNamed => {
            let Some(token) = auth.get_secret(SECRET_CF_TOKEN) else {
                return Err(SpawnErr::Other(
                    "missing Cloudflare tunnel token (set via Tunnels tab or `wire tunnel set`)"
                        .to_string(),
                ));
            };

            let mut cmd = Command::new("cloudflared");
            // Pass token via env var rather than CLI argument to avoid leaking in process lists.
            cmd.args(["tunnel", "run"])
                .env("TUNNEL_TOKEN", token)
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .kill_on_drop(true);

            let child = cmd.spawn().map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    SpawnErr::MissingBinary("cloudflared binary not found on PATH".to_string())
                } else {
                    SpawnErr::Other(format!("failed to start cloudflared: {e}"))
                }
            })?;

            update_status(
                status,
                events,
                auth,
                TunnelStatus {
                    mode: TunnelMode::CloudflareNamed,
                    state: TunnelState::Online,
                    public_url: normalize_domain_url(cfg.domain.as_deref()),
                    domain: cfg.domain.clone(),
                    error: None,
                    binary_hint: None,
                    restarts,
                    has_cf_token: false,
                    has_ngrok_token: false,
                },
            )
            .await;

            Ok(child)
        }
        TunnelMode::Ngrok => {
            let mut cmd = Command::new("ngrok");
            cmd.arg("http");
            if let Some(domain) = cfg.domain.as_deref().filter(|s| !s.trim().is_empty()) {
                cmd.args(["--domain", domain.trim()]);
            }
            cmd.arg(mcp_port.to_string())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .kill_on_drop(true);

            if let Some(token) = auth.get_secret(SECRET_NGROK_TOKEN) {
                cmd.env("NGROK_AUTHTOKEN", token);
            }

            let child = cmd.spawn().map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    SpawnErr::MissingBinary("ngrok binary not found on PATH".to_string())
                } else {
                    SpawnErr::Other(format!("failed to start ngrok: {e}"))
                }
            })?;

            let status_c = Arc::clone(status);
            let events_c = Arc::clone(events);
            let auth_c = Arc::clone(auth);
            let domain_c = cfg.domain.clone();
            let cfg_rx_c = cfg_rx.clone();
            tokio::spawn(async move {
                for _ in 0..20 {
                    if cfg_rx_c.borrow().1 != run_gen {
                        return;
                    }
                    if let Some(url) = poll_ngrok_public_url().await {
                        if cfg_rx_c.borrow().1 != run_gen {
                            return;
                        }
                        update_status(
                            &status_c,
                            &events_c,
                            &auth_c,
                            TunnelStatus {
                                mode: TunnelMode::Ngrok,
                                state: TunnelState::Online,
                                public_url: Some(url),
                                domain: domain_c,
                                error: None,
                                binary_hint: None,
                                restarts,
                                has_cf_token: false,
                                has_ngrok_token: false,
                            },
                        )
                        .await;
                        return;
                    }
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
            });

            Ok(child)
        }
    }
}

async fn poll_ngrok_public_url() -> Option<String> {
    let mut stream =
        tokio::time::timeout(Duration::from_secs(1), TcpStream::connect("127.0.0.1:4040"))
            .await
            .ok()?
            .ok()?;

    let req = "GET /api/tunnels HTTP/1.0\r\nHost: 127.0.0.1:4040\r\nConnection: close\r\n\r\n";
    stream.write_all(req.as_bytes()).await.ok()?;

    let mut raw = Vec::new();
    tokio::time::timeout(Duration::from_secs(1), stream.read_to_end(&mut raw))
        .await
        .ok()?
        .ok()?;

    let text = String::from_utf8(raw).ok()?;
    let body = text
        .split_once("\r\n\r\n")
        .or_else(|| text.split_once("\n\n"))
        .map(|(_, b)| b)?;
    let json: Value = serde_json::from_str(body).ok()?;
    let tunnels = json.get("tunnels")?.as_array()?;
    tunnels
        .iter()
        .filter_map(|t| t.get("public_url").and_then(Value::as_str))
        .find(|u| u.starts_with("https://"))
        .map(str::to_string)
}

async fn stop_child(slot: &mut Option<Child>) {
    if let Some(mut child) = slot.take() {
        let _ = child.kill().await;
        let _ = child.wait().await;
    }
}

async fn update_status(
    slot: &Arc<RwLock<TunnelStatus>>,
    events: &Arc<EventBus>,
    auth: &Arc<AuthStore>,
    mut next: TunnelStatus,
) {
    next.has_cf_token = auth.has_secret(SECRET_CF_TOKEN);
    next.has_ngrok_token = auth.has_secret(SECRET_NGROK_TOKEN);
    *slot.write().await = next.clone();
    events.publish(WireEvent::TunnelStatus {
        mode: next.mode.as_str().to_string(),
        state: next.state.as_str().to_string(),
        public_url: next.public_url,
        error: next.error,
        restarts: next.restarts,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_trycloudflare_url_from_stderr_lines() {
        let line = "2026-12-25T12:00:00Z INF |  https://fast-wire-demo-123.trycloudflare.com  |";
        assert_eq!(
            extract_trycloudflare_url(line).as_deref(),
            Some("https://fast-wire-demo-123.trycloudflare.com")
        );
        assert_eq!(extract_trycloudflare_url("INF Starting tunnel"), None);
    }

    #[test]
    fn detects_sleep_wake_wall_clock_jumps() {
        let thr = Duration::from_secs(15);
        assert!(!detect_sleep_wake_jump(
            Duration::from_secs(5),
            Duration::from_secs(6),
            thr
        ));
        assert!(detect_sleep_wake_jump(
            Duration::from_secs(5),
            Duration::from_secs(25),
            thr
        ));
    }

    #[test]
    fn computes_exponential_backoff_sequence() {
        assert_eq!(backoff_delay_secs(0), 2);
        assert_eq!(backoff_delay_secs(1), 5);
        assert_eq!(backoff_delay_secs(2), 15);
        assert_eq!(backoff_delay_secs(10), 15);
    }
}
