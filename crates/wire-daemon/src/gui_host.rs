//! Background Tokio engine host powering the native `tao` + `wry` WebView shell and live tray.

use crate::{build_engine_state, format_host_port, serve_engine};
use anyhow::{Context, Result};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;
use wire_auth::AuthStore;
use wire_core::{save_config, GuardMode, UndoStore, WireEvent};
use wire_gui::{
    ensure_first_run_config, launch_webview_with_tray, GuiHandle, GuiLaunchOptions, TrayCallbacks,
    TrayStatus,
};

const WINDOW_TITLE: &str = "wire — Direct OS Control";

/// Initialize safe first-run defaults & vault silently if missing, start the background
/// Tokio `wire-daemon` (`:55555` MCP + `:5555` Admin/Dashboard), register the live system
/// tray icon, and open (unless `start_minimized`) the dark native WebView window.
pub fn run_desktop_gui(cfg_path: PathBuf, start_minimized: bool) -> Result<()> {
    let (cfg, _created) = ensure_first_run_config(&cfg_path).map_err(|e| anyhow::anyhow!(e))?;
    let auth = Arc::new(AuthStore::open_default()?);
    let undo = Arc::new(UndoStore::default_store());

    // Zero-setup first run: ensure at least one active API key exists in the encrypted vault.
    if auth.active_key_count() == 0 {
        let _ = auth.create_key("desktop-default", "*", "never");
    }

    let mcp_bind = format_host_port(&cfg.bind, cfg.mcp_port);
    let mcp_addr: SocketAddr = mcp_bind
        .parse()
        .with_context(|| format!("invalid MCP bind address {mcp_bind}"))?;
    let admin_addr: SocketAddr = format!("127.0.0.1:{}", cfg.admin_port)
        .parse()
        .context("invalid admin bind address")?;
    let dashboard_url = format!("http://127.0.0.1:{}/", cfg.admin_port);
    let initial_status = TrayStatus {
        guarded: cfg.guard_mode == GuardMode::Guarded,
        panic: false,
        pending_approvals: 0,
        avg_latency_ms: 0.0_f64,
    };

    let opts = GuiLaunchOptions {
        title: WINDOW_TITLE.to_string(),
        url: dashboard_url,
        wait_addr: admin_addr,
        start_minimized,
        initial_status,
    };

    launch_webview_with_tray(opts, move |gui_handle| {
        spawn_daemon_thread(cfg, cfg_path, auth, undo, mcp_addr, admin_addr, gui_handle)
    })
    .map_err(|e| anyhow::anyhow!("desktop WebView error: {e}"))
}

fn spawn_daemon_thread(
    cfg: wire_core::WireConfig,
    cfg_path: PathBuf,
    auth: Arc<AuthStore>,
    undo: Arc<UndoStore>,
    mcp_addr: SocketAddr,
    admin_addr: SocketAddr,
    gui_handle: GuiHandle,
) -> std::result::Result<(impl FnOnce() + 'static, TrayCallbacks), String> {
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let (ready_tx, ready_rx) =
        std::sync::mpsc::channel::<std::result::Result<TrayCallbacks, String>>();

    let handle = std::thread::Builder::new()
        .name("wire-daemon-host".to_string())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(err) => {
                    let _ = ready_tx.send(Err(format!("failed to start Tokio runtime: {err}")));
                    return;
                }
            };

            let rt_handle = rt.handle().clone();
            rt.block_on(async move {
                let state = match build_engine_state(cfg, &cfg_path, auth, undo).await {
                    Ok(s) => s,
                    Err(err) => {
                        let _ = ready_tx.send(Err(format!("failed to initialize engine: {err}")));
                        return;
                    }
                };
                // Attach main-thread OS folder picker & clean quit handle.
                state.set_folder_picker(gui_handle.pick_folder_callback());
                let quit_handle = gui_handle.clone();
                state.set_quit_callback(Arc::new(move || {
                    quit_handle.request_quit();
                }));

                // Build tray menu callbacks backed by the running Tokio runtime.
                let guard_state = Arc::clone(&state);
                let guard_rt = rt_handle.clone();
                let toggle_guarded = Arc::new(move || {
                    let st = Arc::clone(&guard_state);
                    guard_rt.spawn(async move {
                        let next = match st.guard.mode().await {
                            GuardMode::Guarded => GuardMode::Turbo,
                            GuardMode::Turbo => GuardMode::Guarded,
                        };
                        st.guard.set_mode(next).await;
                        let mut cfg = st.config.write().await;
                        cfg.guard_mode = next;
                        let _ = save_config(&st.config_path, &cfg);
                    });
                });

                let panic_state = Arc::clone(&state);
                let panic_rt = rt_handle;
                let toggle_panic = Arc::new(move || {
                    let st = Arc::clone(&panic_state);
                    panic_rt.spawn(async move {
                        let next = !st.auth.is_panic();
                        st.auth.set_panic(next);
                        if next {
                            st.guard.deny_all();
                            st.tasks.cancel_all().await;
                            st.shells.kill_all().await;
                            let pty = Arc::clone(&st.pty);
                            let _ = tokio::task::spawn_blocking(move || pty.kill_all()).await;
                        }
                        st.events.publish(WireEvent::PanicChanged { panic: next });
                    });
                });

                let tray_callbacks = TrayCallbacks {
                    toggle_guarded,
                    toggle_panic,
                };

                // Push live tray icon/tooltip/menu updates whenever daemon state changes.
                let tray_sync_state = Arc::clone(&state);
                let tray_sync_rx = shutdown_rx.clone();
                tokio::spawn(async move {
                    run_tray_sync_loop(tray_sync_state, gui_handle, tray_sync_rx).await;
                });

                let _ = ready_tx.send(Ok(tray_callbacks));

                if let Err(err) = serve_engine(state, mcp_addr, admin_addr, shutdown_rx).await {
                    tracing::error!("wire-daemon host exited with error: {err}");
                }
            });
        })
        .map_err(|e| format!("failed to spawn daemon thread: {e}"))?;

    let tray_callbacks = match ready_rx.recv() {
        Ok(Ok(cb)) => cb,
        Ok(Err(err)) => {
            let _ = handle.join();
            return Err(err);
        }
        Err(_) => {
            let _ = handle.join();
            return Err("daemon host thread exited before initialization finished".to_string());
        }
    };

    Ok((
        move || {
            let _ = shutdown_tx.send(true);
            let _ = handle.join();
        },
        tray_callbacks,
    ))
}

async fn run_tray_sync_loop(
    state: Arc<crate::state::AppState>,
    gui: GuiHandle,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let mut rx = state.events.subscribe();
    let mut ticker = tokio::time::interval(Duration::from_secs(3));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    let mut last = TrayStatus {
        guarded: state.guard.mode().await == GuardMode::Guarded,
        panic: state.auth.is_panic(),
        pending_approvals: state.guard.list_pending().len(),
        avg_latency_ms: state.events.avg_latency_ms(),
    };
    gui.update_tray(last.clone());

    loop {
        let should_push = tokio::select! {
            ev = rx.recv() => {
                match ev {
                    Ok(
                        WireEvent::PendingApproval(_)
                        | WireEvent::ApprovalResolved { .. }
                        | WireEvent::ModeChanged { .. }
                        | WireEvent::PanicChanged { .. }
                        | WireEvent::Audit(_),
                    ) => true,
                    Ok(_) => false,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => true,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
            _ = ticker.tick() => true,
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    break;
                }
                false
            }
        };

        if !should_push {
            continue;
        }

        let next = TrayStatus {
            guarded: state.guard.mode().await == GuardMode::Guarded,
            panic: state.auth.is_panic(),
            pending_approvals: state.guard.list_pending().len(),
            avg_latency_ms: state.events.avg_latency_ms(),
        };
        if next != last {
            gui.update_tray(next.clone());
            last = next;
        }
    }
}
