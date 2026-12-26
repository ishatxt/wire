//! `wire-gui` — pure-Rust native desktop Control Center for `wire` v3.0.

pub mod app;
pub mod state;
pub mod theme;

pub use app::WireGuiApp;
pub use state::{
    ensure_first_run_config, load_preferences, mcp_config_snippet, preferences_path,
    save_preferences, slugify_folder_name, ApprovalItem, DiagnosticRow, FleetNodeSummary,
    GuiBridge, GuiCommand, GuiPreferences, GuiSnapshot, GuiTab, KeySummary, RouteSummary,
};
pub use theme::build_wire_icon;

use std::sync::Arc;

/// Launch the native `wire` desktop Control Center window (`960×640`, resizable, centered).
pub fn launch_gui(bridge: GuiBridge) -> eframe::Result<()> {
    let icon = build_wire_icon();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([960.0, 640.0])
            .with_min_inner_size([780.0, 520.0])
            .with_title("wire — Control Center")
            .with_icon(Arc::new(icon)),
        centered: true,
        ..Default::default()
    };

    eframe::run_native(
        "wire",
        options,
        Box::new(move |cc| Ok(Box::new(WireGuiApp::new(cc, bridge)))),
    )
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
    fn embedded_icon_is_64x64_rgba() {
        let icon = build_wire_icon();
        assert_eq!(icon.width, 64);
        assert_eq!(icon.height, 64);
        assert_eq!(icon.rgba.len(), 64 * 64 * 4);
    }
}
