//! `wire-gui` — ultra-lightweight pure-Rust native WebView shell (`tao` + `wry`)
//! with live system tray, minimize-to-tray, and `--minimized` startup support.

pub mod icon;
pub mod state;

pub use icon::{
    build_tao_icon, build_tray_icon, build_tray_icon_rgba, build_wire_icon_rgba, TrayBadge,
    ICON_SIZE, TRAY_ICON_SIZE,
};
pub use state::{
    ensure_first_run_config, load_preferences, mcp_config_snippet, preferences_path,
    save_preferences, slugify_folder_name, GuiPreferences,
};

use std::net::{SocketAddr, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::window::WindowBuilder;
use tokio::sync::oneshot;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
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

/// Callback triggered when the user clicks a tray menu action or daemon requests clean shutdown.
pub type TrayActionCallback = Arc<dyn Fn() + Send + Sync>;

/// Live daemon status snapshot rendered in the system tray icon, tooltip, and menu labels.
#[derive(Debug, Clone, PartialEq)]
pub struct TrayStatus {
    pub guarded: bool,
    pub panic: bool,
    pub pending_approvals: usize,
    pub avg_latency_ms: f64,
}

impl Default for TrayStatus {
    fn default() -> Self {
        Self {
            guarded: true,
            panic: false,
            pending_approvals: 0,
            avg_latency_ms: 0.0_f64,
        }
    }
}

impl TrayStatus {
    pub fn badge(&self) -> TrayBadge {
        if self.panic {
            TrayBadge::PanicLocked
        } else if self.pending_approvals > 0 {
            TrayBadge::PendingApproval
        } else {
            TrayBadge::Online
        }
    }

    pub fn tooltip(&self) -> String {
        if self.panic {
            "wire — PANIC LOCKED".to_string()
        } else if self.pending_approvals > 0 {
            "wire — Approval Waiting".to_string()
        } else {
            format!("wire — Online ({:.1}ms)", self.avg_latency_ms)
        }
    }

    pub fn guard_menu_label(&self) -> &'static str {
        if self.guarded {
            "Disable Guarded Mode"
        } else {
            "Enable Guarded Mode"
        }
    }

    pub fn panic_menu_label(&self) -> &'static str {
        if self.panic {
            "Unlock Panic"
        } else {
            "Panic Lock"
        }
    }
}

/// Handle passed to the background daemon host so it can push live tray updates or exit cleanly.
#[derive(Clone)]
pub struct GuiHandle {
    proxy: EventLoopProxy<UserEvent>,
}

impl GuiHandle {
    pub fn pick_folder_callback(&self) -> FolderPickerCallback {
        let proxy = self.proxy.clone();
        Arc::new(move |reply_tx| {
            let _ = proxy.send_event(UserEvent::PickFolder(reply_tx));
        })
    }

    pub fn update_tray(&self, status: TrayStatus) {
        let _ = self.proxy.send_event(UserEvent::TrayState(status));
    }

    pub fn show_window(&self) {
        let _ = self.proxy.send_event(UserEvent::ShowWindow);
    }

    pub fn request_quit(&self) {
        let _ = self.proxy.send_event(UserEvent::Quit);
    }
}

/// Window & startup configuration for the native desktop shell.
pub struct GuiLaunchOptions {
    pub title: String,
    pub url: String,
    pub wait_addr: SocketAddr,
    pub start_minimized: bool,
    pub initial_status: TrayStatus,
}

/// Actions invoked by the system tray context menu on the background daemon.
pub struct TrayCallbacks {
    pub toggle_guarded: TrayActionCallback,
    pub toggle_panic: TrayActionCallback,
}

/// Custom events routed to the `tao` main event loop from background daemon tasks & tray handlers.
#[derive(Debug)]
pub enum UserEvent {
    PickFolder(oneshot::Sender<Option<String>>),
    TrayState(TrayStatus),
    TrayIcon(TrayIconEvent),
    Menu(MenuEvent),
    ShowWindow,
    Quit,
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

/// Start the background daemon host, register the live system tray icon, wait briefly for
/// `wait_addr` to listen, and host the dark native `tao` + `wry` WebView window.
///
/// Clicking the window close button (`X`) minimizes silently to the tray; only `Quit wire`
/// from the tray menu (or an explicit `GuiHandle::request_quit`) shuts down the daemon.
pub fn launch_webview_with_tray<H, S>(opts: GuiLaunchOptions, start_host: H) -> Result<(), String>
where
    H: FnOnce(GuiHandle) -> Result<(S, TrayCallbacks), String>,
    S: FnOnce() + 'static,
{
    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let tray_proxy = proxy.clone();
    TrayIconEvent::set_event_handler(Some(move |event| {
        let _ = tray_proxy.send_event(UserEvent::TrayIcon(event));
    }));

    let menu_proxy = proxy.clone();
    MenuEvent::set_event_handler(Some(move |event| {
        let _ = menu_proxy.send_event(UserEvent::Menu(event));
    }));

    let handle = GuiHandle { proxy };
    let (shutdown, tray_actions) = start_host(handle)?;

    // Wait briefly (up to 3s, polling every 25ms) so the WebView connects on the very first load.
    let _ = wait_for_tcp(opts.wait_addr, READY_TIMEOUT);

    let mut win_builder = WindowBuilder::new()
        .with_title(&opts.title)
        .with_inner_size(LogicalSize::new(DEFAULT_WIDTH, DEFAULT_HEIGHT))
        .with_min_inner_size(LogicalSize::new(MIN_WIDTH, MIN_HEIGHT))
        .with_background_color(VOID_BG_RGBA)
        .with_visible(!opts.start_minimized)
        .with_resizable(true);

    if let Some(icon) = build_tao_icon() {
        win_builder = win_builder.with_window_icon(Some(icon));
    }

    let window = win_builder
        .build(&event_loop)
        .map_err(|e| format!("failed to create native window: {e}"))?;

    let web_builder = WebViewBuilder::new()
        .with_url(&opts.url)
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

    // Build live system tray context menu.
    let tray_menu = Menu::new();
    let open_item = MenuItem::new("Open wire", true, None);
    let guard_item = MenuItem::new(opts.initial_status.guard_menu_label(), true, None);
    let panic_item = MenuItem::new(opts.initial_status.panic_menu_label(), true, None);
    let quit_item = MenuItem::new("Quit wire", true, None);
    let sep_top = PredefinedMenuItem::separator();
    let sep_bottom = PredefinedMenuItem::separator();
    let _ = tray_menu.append_items(&[
        &open_item,
        &sep_top,
        &guard_item,
        &panic_item,
        &sep_bottom,
        &quit_item,
    ]);

    let initial_badge = opts.initial_status.badge();
    let mut tray_builder = TrayIconBuilder::new()
        .with_menu(Box::new(tray_menu))
        .with_tooltip(opts.initial_status.tooltip());
    if let Some(icon) = build_tray_icon(initial_badge) {
        tray_builder = tray_builder.with_icon(icon);
    }
    let mut tray_slot = match tray_builder.build() {
        Ok(tray) => Some(tray),
        Err(err) => {
            // If running in a headless/no-tray session, still allow the main window to appear.
            eprintln!("wire: system tray unavailable ({err}); showing window");
            window.set_visible(true);
            None
        }
    };
    let mut current_badge = initial_badge;
    let mut webview_slot = Some(webview);
    let mut shutdown_slot = Some(shutdown);

    let open_id = open_item.id().clone();
    let guard_id = guard_item.id().clone();
    let panic_id = panic_item.id().clone();
    let quit_id = quit_item.id().clone();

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
            Event::UserEvent(UserEvent::ShowWindow) => {
                window.set_visible(true);
                window.set_focus();
            }
            Event::UserEvent(UserEvent::TrayState(status)) => {
                let next_badge = status.badge();
                if let Some(tray) = tray_slot.as_ref() {
                    if next_badge != current_badge {
                        if let Some(icon) = build_tray_icon(next_badge) {
                            let _ = tray.set_icon(Some(icon));
                        }
                        current_badge = next_badge;
                    }
                    let _ = tray.set_tooltip(Some(status.tooltip()));
                }
                guard_item.set_text(status.guard_menu_label());
                panic_item.set_text(status.panic_menu_label());
            }
            Event::UserEvent(UserEvent::TrayIcon(tray_ev)) => {
                if matches!(
                    tray_ev,
                    TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    }
                ) {
                    window.set_visible(true);
                    window.set_focus();
                }
            }
            Event::UserEvent(UserEvent::Menu(menu_ev)) => {
                if menu_ev.id == open_id {
                    window.set_visible(true);
                    window.set_focus();
                } else if menu_ev.id == guard_id {
                    (tray_actions.toggle_guarded)();
                } else if menu_ev.id == panic_id {
                    (tray_actions.toggle_panic)();
                } else if menu_ev.id == quit_id {
                    let _ = tray_slot.take();
                    let _ = webview_slot.take();
                    if let Some(stop) = shutdown_slot.take() {
                        stop();
                    }
                    *control_flow = ControlFlow::Exit;
                }
            }
            Event::UserEvent(UserEvent::Quit) => {
                let _ = tray_slot.take();
                let _ = webview_slot.take();
                if let Some(stop) = shutdown_slot.take() {
                    stop();
                }
                *control_flow = ControlFlow::Exit;
            }
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                // Keep daemon alive silently in the system tray if tray is active.
                if tray_slot.is_some() {
                    window.set_visible(false);
                } else {
                    let _ = webview_slot.take();
                    if let Some(stop) = shutdown_slot.take() {
                        stop();
                    }
                    *control_flow = ControlFlow::Exit;
                }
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
        assert_eq!(
            [rgba[idx], rgba[idx + 1], rgba[idx + 2]],
            [0xF2, 0xB5, 0xD4]
        );
        assert_eq!(rgba[idx + 3], 255);
    }

    #[test]
    fn tray_icons_and_tooltips_reflect_status_states() {
        let online = TrayStatus {
            guarded: true,
            panic: false,
            pending_approvals: 0,
            avg_latency_ms: 0.8_f64,
        };
        assert_eq!(online.badge(), TrayBadge::Online);
        assert_eq!(online.tooltip(), "wire — Online (0.8ms)");
        assert_eq!(online.guard_menu_label(), "Disable Guarded Mode");
        assert_eq!(online.panic_menu_label(), "Panic Lock");

        let waiting = TrayStatus {
            pending_approvals: 2,
            ..online.clone()
        };
        assert_eq!(waiting.badge(), TrayBadge::PendingApproval);
        assert_eq!(waiting.tooltip(), "wire — Approval Waiting");

        let panic = TrayStatus {
            panic: true,
            guarded: false,
            ..waiting
        };
        assert_eq!(panic.badge(), TrayBadge::PanicLocked);
        assert_eq!(panic.tooltip(), "wire — PANIC LOCKED");
        assert_eq!(panic.guard_menu_label(), "Enable Guarded Mode");
        assert_eq!(panic.panic_menu_label(), "Unlock Panic");

        for badge in [
            TrayBadge::Online,
            TrayBadge::PendingApproval,
            TrayBadge::PanicLocked,
        ] {
            let rgba = build_tray_icon_rgba(badge);
            assert_eq!(rgba.len(), (TRAY_ICON_SIZE * TRAY_ICON_SIZE * 4) as usize);
            // Corner dot center maps to (25, 25) in 32×32 icon space.
            let idx = (25 * 32 + 25) * 4;
            assert_eq!([rgba[idx], rgba[idx + 1], rgba[idx + 2]], badge.rgb());
            assert_eq!(rgba[idx + 3], 255);
        }
    }
}
