//! Background Tokio engine host powering the pure-Rust `wire-gui` desktop app.

use crate::doctor::collect_doctor_rows;
use crate::service;
use crate::state::AppState;
use crate::{build_engine_state, serve_engine};
use anyhow::Result;
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{watch, RwLock};
use tokio::task::JoinHandle;
use wire_auth::{AuthStore, SECRET_CF_TOKEN, SECRET_NGROK_TOKEN, SECRET_WEBHOOK_URL};
use wire_core::{
    is_valid_slug, load_config, mask_webhook_url, save_config, validate_webhook_url, RouteConfig,
    SensitiveMode, TunnelConfig, UndoStore, WireConfig, WireEvent,
};
use wire_gui::{
    ensure_first_run_config, launch_gui, load_preferences, preferences_path, save_preferences,
    ApprovalItem, DiagnosticRow, FleetNodeSummary, GuiBridge, GuiCommand, GuiPreferences,
    GuiSnapshot, KeySummary, RouteSummary,
};

struct RunningEngine {
    state: Arc<AppState>,
    shutdown_tx: watch::Sender<bool>,
    task: JoinHandle<()>,
}

/// Initialize config/vault silently on first run, spawn the Tokio engine host,
/// and run the native `eframe` Control Center on the main thread.
pub fn run_desktop_gui(cfg_path: PathBuf) -> Result<()> {
    let (cfg, cfg_created) =
        ensure_first_run_config(&cfg_path).map_err(|e| anyhow::anyhow!(e))?;
    let auth = Arc::new(AuthStore::open_default()?);
    let undo = Arc::new(UndoStore::default_store());

    let mut first_run_key: Option<String> = None;
    if auth.active_key_count() == 0 {
        if let Ok(created) = auth.create_key("desktop-default", "*", "never") {
            first_run_key = Some(created.key);
        }
    }

    let prefs_file = preferences_path();
    let prefs = load_preferences(&prefs_file);

    let mut initial = GuiSnapshot {
        version: env!("CARGO_PKG_VERSION").to_string(),
        bind: cfg.bind.clone(),
        mcp_port: cfg.mcp_port,
        admin_port: cfg.admin_port,
        guard_mode: cfg.guard_mode,
        sensitive_mode: cfg.sensitive_mode,
        panic_locked: auth.is_panic(),
        tunnel_mode: cfg.tunnel.mode,
        tunnel_state: cfg.tunnel.mode.as_str().to_string(),
        tunnel_domain: cfg.tunnel.domain.clone(),
        has_cf_token: auth.has_secret(SECRET_CF_TOKEN),
        has_ngrok_token: auth.has_secret(SECRET_NGROK_TOKEN),
        webhook_masked: auth.get_secret(SECRET_WEBHOOK_URL).map(|u| mask_webhook_url(&u)),
        has_webhook: auth.has_secret(SECRET_WEBHOOK_URL),
        auto_start_engine: prefs.auto_start_engine,
        routes: routes_from_config(&cfg),
        keys: keys_from_auth(&auth),
        newly_created_key: first_run_key,
        ..GuiSnapshot::default()
    };
    if cfg_created {
        initial.status_banner = Some((
            "Welcome to wire! Safe defaults initialized (Guarded mode, local tunnel).".to_string(),
            false,
        ));
    }

    let (bridge, mut cmd_rx) = GuiBridge::new(initial);
    let host_bridge = bridge.clone();
    let host_cfg_path = cfg_path.clone();
    let host_auth = Arc::clone(&auth);
    let host_undo = Arc::clone(&undo);

    let host_thread = std::thread::spawn(move || {
        let rt = match tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
        {
            Ok(rt) => rt,
            Err(err) => {
                host_bridge.update_snapshot(|s| {
                    s.status_banner = Some((format!("Tokio runtime error: {err}"), true));
                });
                return;
            }
        };

        rt.block_on(async move {
            let mut engine: Option<RunningEngine> = None;
            let cfg_cache = Arc::new(RwLock::new(cfg));

            if prefs.auto_start_engine {
                engine = start_engine_bg(&host_cfg_path, &host_auth, &host_undo, &host_bridge).await;
            }

            let mut tick = tokio::time::interval(Duration::from_millis(400));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

            loop {
                tokio::select! {
                    _ = tick.tick() => {
                        if let Some(eng) = &engine {
                            if eng.task.is_finished() {
                                engine = None;
                                host_bridge.update_snapshot(|s| {
                                    s.running = false;
                                });
                            } else {
                                refresh_snapshot_live(&host_bridge, &eng.state, &host_auth, &prefs_file).await;
                            }
                        } else {
                            let cur_cfg = cfg_cache.read().await.clone();
                            refresh_snapshot_stopped(&host_bridge, &cur_cfg, &host_auth, &prefs_file);
                        }
                    }
                    maybe_cmd = cmd_rx.recv() => {
                        let Some(cmd) = maybe_cmd else {
                            break;
                        };
                        match cmd {
                            GuiCommand::Shutdown => {
                                stop_engine_bg(&mut engine, &host_bridge).await;
                                break;
                            }
                            GuiCommand::StartEngine => {
                                if engine.is_none() {
                                    engine = start_engine_bg(&host_cfg_path, &host_auth, &host_undo, &host_bridge).await;
                                }
                            }
                            GuiCommand::StopEngine => {
                                stop_engine_bg(&mut engine, &host_bridge).await;
                            }
                            GuiCommand::SetGuardMode(mode) => {
                                if let Some(eng) = &engine {
                                    eng.state.guard.set_mode(mode).await;
                                    let mut w = eng.state.config.write().await;
                                    w.guard_mode = mode;
                                    let _ = save_config(&host_cfg_path, &w);
                                    *cfg_cache.write().await = w.clone();
                                } else {
                                    let mut w = cfg_cache.write().await;
                                    w.guard_mode = mode;
                                    let _ = save_config(&host_cfg_path, &w);
                                }
                                host_bridge.update_snapshot(|s| {
                                    s.guard_mode = mode;
                                    s.status_banner = Some((format!("Mode set to {mode:?}"), false));
                                });
                            }
                            GuiCommand::SetPanic(locked) => {
                                host_auth.set_panic(locked);
                                if let Some(eng) = &engine {
                                    if locked {
                                        eng.state.guard.deny_all();
                                        eng.state.tasks.cancel_all().await;
                                        eng.state.shells.kill_all().await;
                                    }
                                    eng.state.events.publish(WireEvent::PanicChanged { panic: locked });
                                }
                                host_bridge.update_snapshot(|s| {
                                    s.panic_locked = locked;
                                    s.status_banner = Some((
                                        if locked {
                                            "PANIC LOCK engaged — all agent operations halted."
                                        } else {
                                            "Panic lock cleared — engine ready."
                                        }
                                        .to_string(),
                                        locked,
                                    ));
                                });
                            }
                            GuiCommand::ResolveApproval { id, approved } => {
                                if let Some(eng) = &engine {
                                    let ok = eng.state.guard.resolve(&id, approved);
                                    if ok {
                                        host_bridge.update_snapshot(|s| {
                                            s.approvals.retain(|a| a.id != id);
                                            s.status_banner = Some((
                                                if approved {
                                                    "Approved guarded action."
                                                } else {
                                                    "Denied guarded action."
                                                }
                                                .to_string(),
                                                false,
                                            ));
                                        });
                                    }
                                }
                            }
                            GuiCommand::AddRoute {
                                slug,
                                path,
                                read_only,
                                strict_secrets,
                                sandbox,
                            } => {
                                if !is_valid_slug(&slug) {
                                    host_bridge.update_snapshot(|s| {
                                        s.status_banner = Some((format!("Invalid folder slug '{slug}'"), true));
                                    });
                                    continue;
                                }
                                let canonical = fs::canonicalize(&path).unwrap_or(path);
                                let rc = RouteConfig {
                                    path: canonical.clone(),
                                    read_only,
                                    sandbox,
                                    sensitive_mode: Some(if strict_secrets {
                                        SensitiveMode::Strict
                                    } else {
                                        SensitiveMode::Off
                                    }),
                                    description: None,
                                };
                                let updated_cfg = if let Some(eng) = &engine {
                                    let mut w = eng.state.config.write().await;
                                    w.routes.insert(slug.clone(), rc);
                                    let res = save_config(&host_cfg_path, &w);
                                    eng.state.index.watch_repo(
                                        slug.clone(),
                                        canonical,
                                        if strict_secrets {
                                            SensitiveMode::Strict
                                        } else {
                                            SensitiveMode::Off
                                        },
                                    );
                                    let cloned = w.clone();
                                    drop(w);
                                    (cloned, res)
                                } else {
                                    let mut w = cfg_cache.write().await;
                                    w.routes.insert(slug.clone(), rc);
                                    let res = save_config(&host_cfg_path, &w);
                                    (w.clone(), res)
                                };
                                *cfg_cache.write().await = updated_cfg.0.clone();
                                host_bridge.update_snapshot(|s| {
                                    s.routes = routes_from_config(&updated_cfg.0);
                                    s.status_banner = Some(match updated_cfg.1 {
                                        Ok(()) => (format!("Added folder jail /mcp/d/{slug}"), false),
                                        Err(e) => (format!("Failed to save route: {e}"), true),
                                    });
                                });
                            }
                            GuiCommand::UpdateRoute {
                                slug,
                                read_only,
                                strict_secrets,
                                sandbox,
                            } => {
                                let smode = if strict_secrets {
                                    SensitiveMode::Strict
                                } else {
                                    SensitiveMode::Off
                                };
                                let updated_cfg = if let Some(eng) = &engine {
                                    let mut w = eng.state.config.write().await;
                                    if let Some(rc) = w.routes.get_mut(&slug) {
                                        rc.read_only = read_only;
                                        rc.sensitive_mode = Some(smode);
                                        rc.sandbox = sandbox;
                                    }
                                    let res = save_config(&host_cfg_path, &w);
                                    (w.clone(), res)
                                } else {
                                    let mut w = cfg_cache.write().await;
                                    if let Some(rc) = w.routes.get_mut(&slug) {
                                        rc.read_only = read_only;
                                        rc.sensitive_mode = Some(smode);
                                        rc.sandbox = sandbox;
                                    }
                                    let res = save_config(&host_cfg_path, &w);
                                    (w.clone(), res)
                                };
                                *cfg_cache.write().await = updated_cfg.0.clone();
                                host_bridge.update_snapshot(|s| {
                                    s.routes = routes_from_config(&updated_cfg.0);
                                    if let Err(e) = updated_cfg.1 {
                                        s.status_banner = Some((format!("Save failed: {e}"), true));
                                    }
                                });
                            }
                            GuiCommand::RemoveRoute { slug } => {
                                let updated_cfg = if let Some(eng) = &engine {
                                    let mut w = eng.state.config.write().await;
                                    w.routes.remove(&slug);
                                    let res = save_config(&host_cfg_path, &w);
                                    (w.clone(), res)
                                } else {
                                    let mut w = cfg_cache.write().await;
                                    w.routes.remove(&slug);
                                    let res = save_config(&host_cfg_path, &w);
                                    (w.clone(), res)
                                };
                                *cfg_cache.write().await = updated_cfg.0.clone();
                                host_bridge.update_snapshot(|s| {
                                    s.routes = routes_from_config(&updated_cfg.0);
                                    s.status_banner = Some(match updated_cfg.1 {
                                        Ok(()) => (format!("Removed folder jail '{slug}'"), false),
                                        Err(e) => (format!("Remove failed: {e}"), true),
                                    });
                                });
                            }
                            GuiCommand::CreateKey { label, scope, ttl } => {
                                match host_auth.create_key(&label, &scope, &ttl) {
                                    Ok(created) => {
                                        host_bridge.update_snapshot(|s| {
                                            s.newly_created_key = Some(created.key);
                                            s.keys = keys_from_auth(&host_auth);
                                            s.status_banner = Some((
                                                format!("Created API key '{}'", created.record.label),
                                                false,
                                            ));
                                        });
                                    }
                                    Err(e) => {
                                        host_bridge.update_snapshot(|s| {
                                            s.status_banner = Some((format!("Key error: {e}"), true));
                                        });
                                    }
                                }
                            }
                            GuiCommand::ClearCreatedKey => {
                                host_bridge.update_snapshot(|s| {
                                    s.newly_created_key = None;
                                });
                            }
                            GuiCommand::RevokeKey { id } => {
                                match host_auth.revoke_key(&id) {
                                    Ok(rev) => {
                                        host_bridge.update_snapshot(|s| {
                                            s.keys = keys_from_auth(&host_auth);
                                            s.status_banner = Some((
                                                format!("Revoked key '{}'", rev.label),
                                                false,
                                            ));
                                        });
                                    }
                                    Err(e) => {
                                        host_bridge.update_snapshot(|s| {
                                            s.status_banner = Some((format!("Revoke failed: {e}"), true));
                                        });
                                    }
                                }
                            }
                            GuiCommand::SetTunnel { mode, token, domain } => {
                                let tcfg = TunnelConfig { mode, domain: domain.clone() };
                                if let Some(raw_tok) = token {
                                    let secret_name = match mode {
                                        wire_core::TunnelMode::CloudflareNamed => Some(SECRET_CF_TOKEN),
                                        wire_core::TunnelMode::Ngrok => Some(SECRET_NGROK_TOKEN),
                                        _ => None,
                                    };
                                    if let Some(name) = secret_name {
                                        if let Err(e) = host_auth.set_secret(name, &raw_tok) {
                                            host_bridge.update_snapshot(|s| {
                                                s.status_banner = Some((format!("Vault error: {e}"), true));
                                            });
                                            continue;
                                        }
                                    }
                                }
                                let save_res = if let Some(eng) = &engine {
                                    let mut w = eng.state.config.write().await;
                                    w.tunnel = tcfg.clone();
                                    let res = save_config(&host_cfg_path, &w);
                                    *cfg_cache.write().await = w.clone();
                                    eng.state.tunnel.reconfigure(tcfg);
                                    res
                                } else {
                                    let mut w = cfg_cache.write().await;
                                    w.tunnel = tcfg;
                                    save_config(&host_cfg_path, &w)
                                };
                                host_bridge.update_snapshot(|s| {
                                    s.tunnel_mode = mode;
                                    s.tunnel_domain = domain;
                                    s.has_cf_token = host_auth.has_secret(SECRET_CF_TOKEN);
                                    s.has_ngrok_token = host_auth.has_secret(SECRET_NGROK_TOKEN);
                                    s.status_banner = Some(match save_res {
                                        Ok(()) => (format!("Tunnel set to {}", mode.as_str()), false),
                                        Err(e) => (format!("Tunnel save failed: {e}"), true),
                                    });
                                });
                            }
                            GuiCommand::SetWebhook { url } => {
                                match validate_webhook_url(&url) {
                                    Ok(valid) => {
                                        match host_auth.set_secret(SECRET_WEBHOOK_URL, &valid) {
                                            Ok(()) => {
                                                host_bridge.update_snapshot(|s| {
                                                    s.has_webhook = true;
                                                    s.webhook_masked = Some(mask_webhook_url(&valid));
                                                    s.status_banner = Some((
                                                        "Saved encrypted webhook URL.".to_string(),
                                                        false,
                                                    ));
                                                });
                                            }
                                            Err(e) => {
                                                host_bridge.update_snapshot(|s| {
                                                    s.status_banner = Some((format!("Vault error: {e}"), true));
                                                });
                                            }
                                        }
                                    }
                                    Err(e) => {
                                        host_bridge.update_snapshot(|s| {
                                            s.status_banner = Some((format!("Invalid webhook: {e}"), true));
                                        });
                                    }
                                }
                            }
                            GuiCommand::TestWebhook => {
                                let Some(url) = host_auth.get_secret(SECRET_WEBHOOK_URL) else {
                                    host_bridge.update_snapshot(|s| {
                                        s.status_banner = Some(("Save a webhook URL first.".to_string(), true));
                                    });
                                    continue;
                                };
                                let notifier = crate::notifier::Notifier::new();
                                let b = host_bridge.clone();
                                tokio::spawn(async move {
                                    let res = notifier.send_test(&url).await;
                                    b.update_snapshot(|s| {
                                        s.status_banner = Some(match res {
                                            Ok(kind) => (format!("Test alert sent via {kind}."), false),
                                            Err(e) => (format!("Test alert failed: {e}"), true),
                                        });
                                    });
                                });
                            }
                            GuiCommand::SetAutoStart(enabled) => {
                                let next = GuiPreferences {
                                    auto_start_engine: enabled,
                                };
                                let res = save_preferences(&prefs_file, &next);
                                host_bridge.update_snapshot(|s| {
                                    s.auto_start_engine = enabled;
                                    if let Err(e) = res {
                                        s.status_banner = Some((format!("Prefs save failed: {e}"), true));
                                    }
                                });
                            }
                            GuiCommand::InstallService => {
                                let res = service::install_service(Some(&host_cfg_path));
                                host_bridge.update_snapshot(|s| {
                                    s.status_banner = Some(match res {
                                        Ok(()) => ("Background service installed.".to_string(), false),
                                        Err(e) => (format!("Service install failed: {e}"), true),
                                    });
                                });
                            }
                            GuiCommand::RunDoctor => {
                                host_bridge.update_snapshot(|s| {
                                    s.doctor_running = true;
                                });
                                let b = host_bridge.clone();
                                let p = host_cfg_path.clone();
                                tokio::spawn(async move {
                                    let rows = collect_doctor_rows(&p)
                                        .await
                                        .into_iter()
                                        .map(|r| DiagnosticRow {
                                            name: r.name.to_string(),
                                            status: r.status.to_string(),
                                            detail: r.detail,
                                        })
                                        .collect();
                                    b.update_snapshot(|s| {
                                        s.doctor_rows = rows;
                                        s.doctor_running = false;
                                    });
                                });
                            }
                            GuiCommand::ClearBanner => {
                                host_bridge.update_snapshot(|s| {
                                    s.status_banner = None;
                                });
                            }
                        }
                    }
                }
            }
        });
    });

    let gui_res = launch_gui(bridge).map_err(|e| anyhow::anyhow!("desktop GUI error: {e}"));
    let _ = host_thread.join();
    gui_res
}

async fn start_engine_bg(
    cfg_path: &Path,
    auth: &Arc<AuthStore>,
    undo: &Arc<UndoStore>,
    bridge: &GuiBridge,
) -> Option<RunningEngine> {
    let cfg = match load_config(cfg_path) {
        Ok(c) => c,
        Err(e) => {
            bridge.update_snapshot(|s| {
                s.status_banner = Some((format!("Failed to load config: {e}"), true));
            });
            return None;
        }
    };
    let mcp_bind = crate::format_host_port(&cfg.bind, cfg.mcp_port);
    let mcp_addr: SocketAddr = match mcp_bind.parse() {
        Ok(a) => a,
        Err(e) => {
            bridge.update_snapshot(|s| {
                s.status_banner = Some((format!("Invalid MCP bind {mcp_bind}: {e}"), true));
            });
            return None;
        }
    };
    let admin_addr: SocketAddr = match format!("127.0.0.1:{}", cfg.admin_port).parse() {
        Ok(a) => a,
        Err(e) => {
            bridge.update_snapshot(|s| {
                s.status_banner = Some((format!("Invalid admin port: {e}"), true));
            });
            return None;
        }
    };

    let state = match build_engine_state(cfg, cfg_path, Arc::clone(auth), Arc::clone(undo)).await {
        Ok(s) => s,
        Err(e) => {
            bridge.update_snapshot(|s| {
                s.status_banner = Some((format!("Engine init failed: {e}"), true));
            });
            return None;
        }
    };

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let task_state = Arc::clone(&state);
    let task_bridge = bridge.clone();
    let task = tokio::spawn(async move {
        if let Err(err) = serve_engine(task_state, mcp_addr, admin_addr, shutdown_rx).await {
            task_bridge.update_snapshot(|s| {
                s.running = false;
                s.status_banner = Some((format!("Engine stopped: {err}"), true));
            });
        }
    });

    bridge.update_snapshot(|s| {
        s.running = true;
    });

    Some(RunningEngine {
        state,
        shutdown_tx,
        task,
    })
}

async fn stop_engine_bg(engine: &mut Option<RunningEngine>, bridge: &GuiBridge) {
    if let Some(eng) = engine.take() {
        let _ = eng.shutdown_tx.send(true);
        let _ = tokio::time::timeout(Duration::from_secs(4), eng.task).await;
    }
    bridge.update_snapshot(|s| {
        s.running = false;
    });
}

async fn refresh_snapshot_live(
    bridge: &GuiBridge,
    state: &Arc<AppState>,
    auth: &AuthStore,
    prefs_file: &Path,
) {
    let cfg = state.config.read().await.clone();
    let (cpu_pct, sys_ram_mb, proc_ram_mb) = state.system.sample_cpu_ram();
    let guard_mode = state.guard.mode().await;
    let approvals: Vec<ApprovalItem> = state
        .guard
        .list_pending()
        .into_iter()
        .map(|a| ApprovalItem {
            id: a.id,
            tool: a.tool,
            route: a.route,
            path: a.path,
            summary: a.summary,
            diff: a.diff,
        })
        .collect();
    let tunnel = state.tunnel.status().await;
    let fleet = state.fleet.snapshot().await;
    let fleet_nodes: Vec<FleetNodeSummary> = fleet
        .nodes
        .into_iter()
        .map(|n| FleetNodeSummary {
            name: n.name,
            addr: n.addr,
            transport: format!("{:?}", n.transport).to_lowercase(),
            os: n.os,
            online: n.online,
            ping_ms: n.ping_ms,
            cpu_percent: n.cpu_percent,
            ram_percent: n.ram_percent,
        })
        .collect();
    let prefs = load_preferences(prefs_file);

    bridge.update_snapshot(|s| {
        s.running = true;
        s.bind = cfg.bind;
        s.mcp_port = cfg.mcp_port;
        s.admin_port = cfg.admin_port;
        s.uptime_secs = state.started_at.elapsed().as_secs();
        s.cpu_pct = cpu_pct;
        s.sys_ram_mb = sys_ram_mb;
        s.proc_ram_mb = proc_ram_mb;
        s.avg_latency_ms = state.events.avg_latency_ms();
        s.total_requests = state.events.total_requests();
        s.guard_mode = guard_mode;
        s.sensitive_mode = cfg.sensitive_mode;
        s.panic_locked = auth.is_panic();
        s.tunnel_mode = tunnel.mode;
        s.tunnel_state = tunnel.state.as_str().to_string();
        s.tunnel_url = tunnel.public_url;
        s.tunnel_domain = tunnel.domain;
        s.tunnel_error = tunnel.error.or(tunnel.binary_hint);
        s.has_cf_token = tunnel.has_cf_token;
        s.has_ngrok_token = tunnel.has_ngrok_token;
        s.has_webhook = auth.has_secret(SECRET_WEBHOOK_URL);
        s.webhook_masked = auth
            .get_secret(SECRET_WEBHOOK_URL)
            .map(|u| mask_webhook_url(&u));
        s.auto_start_engine = prefs.auto_start_engine;
        s.routes = cfg
            .routes
            .iter()
            .map(|(slug, r)| RouteSummary {
                slug: slug.clone(),
                path: r.path.clone(),
                read_only: r.read_only,
                strict_secrets: r.sensitive_mode.unwrap_or(cfg.sensitive_mode)
                    == SensitiveMode::Strict,
                sandbox: r.sandbox,
            })
            .collect();
        s.keys = keys_from_auth(auth);
        s.approvals = approvals;
        s.fleet_local_node = fleet.local_node;
        s.fleet_nodes = fleet_nodes;
    });
}

fn refresh_snapshot_stopped(
    bridge: &GuiBridge,
    cfg: &WireConfig,
    auth: &AuthStore,
    prefs_file: &Path,
) {
    let prefs = load_preferences(prefs_file);
    bridge.update_snapshot(|s| {
        s.running = false;
        s.bind = cfg.bind.clone();
        s.mcp_port = cfg.mcp_port;
        s.admin_port = cfg.admin_port;
        s.guard_mode = cfg.guard_mode;
        s.sensitive_mode = cfg.sensitive_mode;
        s.panic_locked = auth.is_panic();
        s.tunnel_mode = cfg.tunnel.mode;
        s.tunnel_state = cfg.tunnel.mode.as_str().to_string();
        s.tunnel_domain = cfg.tunnel.domain.clone();
        s.has_cf_token = auth.has_secret(SECRET_CF_TOKEN);
        s.has_ngrok_token = auth.has_secret(SECRET_NGROK_TOKEN);
        s.has_webhook = auth.has_secret(SECRET_WEBHOOK_URL);
        s.webhook_masked = auth
            .get_secret(SECRET_WEBHOOK_URL)
            .map(|u| mask_webhook_url(&u));
        s.auto_start_engine = prefs.auto_start_engine;
        s.routes = routes_from_config(cfg);
        s.keys = keys_from_auth(auth);
        s.approvals.clear();
    });
}

fn routes_from_config(cfg: &WireConfig) -> Vec<RouteSummary> {
    cfg.routes
        .iter()
        .map(|(slug, r)| RouteSummary {
            slug: slug.clone(),
            path: r.path.clone(),
            read_only: r.read_only,
            strict_secrets: r.sensitive_mode.unwrap_or(cfg.sensitive_mode)
                == SensitiveMode::Strict,
            sandbox: r.sandbox,
        })
        .collect()
}

fn keys_from_auth(auth: &AuthStore) -> Vec<KeySummary> {
    auth.list_keys()
        .into_iter()
        .map(|k| KeySummary {
            id: k.id,
            label: k.label,
            key_prefix: k.key_prefix,
            scope: k.scope,
            active: !k.revoked && !k.expired,
            revoked: k.revoked,
            expired: k.expired,
        })
        .collect()
}
