//! `wire-gui` — ultra-lightweight pure-Rust native WebView shell (`tao` + `wry`)
//! hosting the embedded `wire` dashboard directly at `http://127.0.0.1:<admin_port>`.

pub mod icon;
pub mod state;

pub use icon::{build_tao_icon, build_wire_icon_rgba, ICON_SIZE};
pub use state::{
    ensure_first_run_config, load_preferences, mcp_config_snippet, preferences_path,
    save_preferences, slugify_folder_name, GuiPreferences,
};

use std::net::{SocketAddr, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::window::WindowBuilder;
use tokio::sync::oneshot;
use wry::WebViewBuilder;

/// Dark canvas background matching `dashboard.html` (`#050506`) to avoid any white flash.
const VOID_BG_RGBA: (u8, u8, u8, u8) = (5, 5, 6, 255);
const DEFAULT_WIDTH: f64 = 1280.0_f64;
const DEFAULT_HEIGHT: f64 = 820.0_f64;
const MIN_WIDTH: f64 = 920.0_f64;
const MIN_HEIGHT: f64 = 620.0_f64;
const READY_TIMEOUT: Duration = Duration::from_secs(3);
const READY_POLL_INTERVAL: Duration = Duration::from_millis(25);

/// Main-thread folder picker callback passed into `wire-daemon` so GTK3 dialogs always run
/// safely on the UI thread on Linux (X11 & Wayland) as well as Windows.
pub type FolderPickerCallback = Arc<dyn Fn(oneshot::Sender<Option<String>>) + Send + Sync>;

/// Custom events routed to the `tao` main event loop from background daemon tasks.
#[derive(Debug)]
pub enum UserEvent {
    PickFolder(oneshot::Sender<Option<String>>),
}

/// Poll `addr` via TCP until the local admin HTTP server accepts connections or `timeout` elapses.
pub fn wait_for_tcp(addr: SocketAddr, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if TcpStream::connect_timeout(&addr, Duration::from_millis(120)).is_ok() {
            return true;
        }
        std::thread::sleep(READY_POLL_INTERVAL);
    }
    false
}

/// Start the background daemon host, wait briefly for `wait_addr` to listen, and open
/// a dark native `tao` + `wry` WebView window displaying `url`.
pub fn launch_webview_with_host<H, S>(
    title: &str,
    url: String,
    wait_addr: SocketAddr,
    start_host: H,
) -> Result<(), String>
where
    H: FnOnce(FolderPickerCallback) -> Result<S, String>,
    S: FnOnce() + 'static,
{
    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let picker: FolderPickerCallback = Arc::new(move |reply_tx| {
        let _ = proxy.send_event(UserEvent::PickFolder(reply_tx));
    });

    let shutdown = start_host(picker)?;

    // Wait briefly (up to 3s, polling every 25ms) so the WebView connects on the very first load.
    let _ = wait_for_tcp(wait_addr, READY_TIMEOUT);

    let mut win_builder = WindowBuilder::new()
        .with_title(title)
        .with_inner_size(LogicalSize::new(DEFAULT_WIDTH, DEFAULT_HEIGHT))
        .with_min_inner_size(LogicalSize::new(MIN_WIDTH, MIN_HEIGHT))
        .with_background_color(VOID_BG_RGBA)
        .with_resizable(true);

    if let Some(icon) = build_tao_icon() {
        win_builder = win_builder.with_window_icon(Some(icon));
    }

    let window = win_builder
        .build(&event_loop)
        .map_err(|e| format!("failed to create native window: {e}"))?;

    let web_builder = WebViewBuilder::new()
        .with_url(&url)
        .with_background_color(VOID_BG_RGBA);

    #[cfg(debug_assertions)]
    let web_builder = web_builder.with_devtools(true);

    #[cfg(target_os = "linux")]
    let webview = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        let vbox = window
            .default_vbox()
            .ok_or_else(|| "GTK default vbox missing on tao window".to_string())?;
        web_builder
            .build_gtk(vbox)
            .map_err(|e| format!("failed to create WebKitGTK webview: {e}"))?
    };

    #[cfg(not(target_os = "linux"))]
    let webview = web_builder
        .build(&window)
        .map_err(|e| format!("failed to create native webview: {e}"))?;

    let mut webview_slot = Some(webview);
    let _keep_window = window;
    let mut shutdown_slot = Some(shutdown);

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::UserEvent(UserEvent::PickFolder(reply_tx)) => {
                let picked = rfd::FileDialog::new()
                    .set_title("Select Project Folder for wire")
                    .pick_folder()
                    .map(|p| p.to_string_lossy().into_owned());
                let _ = reply_tx.send(picked);
            }
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                // Drop WebView before shutting down the local server so sockets tear down cleanly.
                let _ = webview_slot.take();
                if let Some(stop) = shutdown_slot.take() {
                    stop();
                }
                *control_flow = ControlFlow::Exit;
            }
            _ => {}
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use tempfile::tempdir;
    use wire_core::{GuardMode, TunnelMode};

    #[test]
    fn first_run_auto_initializes_guarded_local_config() {
        let dir = tempdir().expect("tempdir");
        let cfg_path = dir.path().join("config.json");
        let (cfg, created) = ensure_first_run_config(&cfg_path).expect("init");
        assert!(created);
        assert!(cfg_path.exists());
        assert_eq!(cfg.guard_mode, GuardMode::Guarded);
        assert_eq!(cfg.tunnel.mode, TunnelMode::Local);

        let (_cfg2, created_again) = ensure_first_run_config(&cfg_path).expect("reload");
        assert!(!created_again);
    }

    #[test]
    fn gui_preferences_round_trip_serialization() {
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("gui.json");
        let prefs = GuiPreferences {
            auto_start_engine: false,
            show_welcome: false,
        };
        save_preferences(&path, &prefs).expect("save");
        let loaded = load_preferences(&path);
        assert_eq!(loaded, prefs);
    }

    #[test]
    fn slugify_folder_name_produces_valid_slugs() {
        assert_eq!(
            slugify_folder_name(Path::new("/home/ishan/My Cool App!")),
            "my-cool-app"
        );
        assert_eq!(slugify_folder_name(Path::new("/")), "project");
        assert_eq!(slugify_folder_name(Path::new("wire_v3")), "wire_v3");
    }

    #[test]
    fn mcp_config_snippet_embeds_url_and_bearer_token() {
        let snippet = mcp_config_snippet("http://127.0.0.1:55555/mcp", Some("wire_abc123"));
        assert!(snippet.contains("http://127.0.0.1:55555/mcp"));
        assert!(snippet.contains("Bearer wire_abc123"));
    }

    #[test]
    fn embedded_icon_is_64x64_rgba_with_pearl_dot() {
        let rgba = build_wire_icon_rgba();
        assert_eq!(rgba.len(), 64 * 64 * 4);
        // Sample center of the Blush Pearl dot at (52, 15).
        let idx = (15 * 64 + 52) * 4;
        assert_eq!([rgba[idx], rgba[idx + 1], rgba[idx + 2]], [0xF2, 0xB5, 0xD4]);
        assert_eq!(rgba[idx + 3], 255);
    }
}
