//! Background Tokio engine host powering the native `tao` + `wry` WebView shell.

use crate::{build_engine_state, format_host_port, serve_engine};
use anyhow::{Context, Result};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::watch;
use wire_auth::AuthStore;
use wire_core::UndoStore;
use wire_gui::{ensure_first_run_config, launch_webview_with_host, FolderPickerCallback};

const WINDOW_TITLE: &str = "wire — Direct OS Control";

/// Initialize safe first-run defaults & vault silently if missing, start the background
/// Tokio `wire-daemon` (`:55555` MCP + `:5555` Admin/Dashboard), and open the native
/// dark WebView window directly at `http://127.0.0.1:<admin_port>/`.
pub fn run_desktop_gui(cfg_path: PathBuf) -> Result<()> {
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

    launch_webview_with_host(WINDOW_TITLE, dashboard_url, admin_addr, move |picker| {
        spawn_daemon_thread(cfg, cfg_path, auth, undo, mcp_addr, admin_addr, picker)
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
    picker: FolderPickerCallback,
) -> std::result::Result<impl FnOnce() + 'static, String> {
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<std::result::Result<(), String>>();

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

            rt.block_on(async move {
                let state = match build_engine_state(cfg, &cfg_path, auth, undo).await {
                    Ok(s) => s,
                    Err(err) => {
                        let _ = ready_tx.send(Err(format!("failed to initialize engine: {err}")));
                        return;
                    }
                };
                // Attach main-thread OS folder picker so POST /api/pick-folder stays GTK3-safe.
                state.set_folder_picker(picker);
                let _ = ready_tx.send(Ok(()));

                if let Err(err) = serve_engine(state, mcp_addr, admin_addr, shutdown_rx).await {
                    tracing::error!("wire-daemon host exited with error: {err}");
                }
            });
        })
        .map_err(|e| format!("failed to spawn daemon thread: {e}"))?;

    match ready_rx.recv() {
        Ok(Ok(())) => {}
        Ok(Err(err)) => {
            let _ = handle.join();
            return Err(err);
        }
        Err(_) => {
            let _ = handle.join();
            return Err("daemon host thread exited before initialization finished".to_string());
        }
    }

    Ok(move || {
        let _ = shutdown_tx.send(true);
        let _ = handle.join();
    })
}
