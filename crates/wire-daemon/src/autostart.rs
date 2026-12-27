//! Cross-platform Launch-on-Boot (autostart) management for `wire`.
//!
//! - Linux: `~/.config/autostart/wire.desktop` (prefers `$APPIMAGE` when running as an AppImage)
//! - Windows: `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\wire` (per-user, no UAC prompt)

use anyhow::Result;
use serde::Serialize;

#[cfg(target_os = "linux")]
use anyhow::Context;
#[cfg(target_os = "linux")]
use std::fs;
#[cfg(target_os = "linux")]
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize)]
pub struct AutostartStatus {
    pub enabled: bool,
    pub supported: bool,
    pub mechanism: &'static str,
    pub target: Option<String>,
}

/// Resolve the executable path to register for OS login startup.
/// Prefers `$APPIMAGE` on Linux when it points to an existing regular file.
#[cfg(any(target_os = "linux", target_os = "windows"))]
fn resolve_launch_binary() -> Result<String> {
    #[cfg(target_os = "linux")]
    if let Some(appimage) = std::env::var_os("APPIMAGE") {
        let p = PathBuf::from(&appimage);
        if p.is_file() {
            return Ok(p.to_string_lossy().into_owned());
        }
    }

    let exe = std::env::current_exe().map_err(|e| anyhow::anyhow!("resolve current_exe: {e}"))?;
    Ok(exe.to_string_lossy().into_owned())
}

#[cfg(target_os = "linux")]
fn autostart_desktop_path() -> Result<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|h| h.join(".config")))
        .context("could not resolve XDG autostart directory")?;
    Ok(base.join("autostart").join("wire.desktop"))
}

#[cfg(target_os = "linux")]
fn escape_desktop_exec(path: &str) -> String {
    let clean: String = path.chars().filter(|c| !c.is_control()).collect();
    if clean.contains([' ', '\t', '"', '\'', '\\', '$', '`']) {
        let escaped = clean
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('$', "\\$")
            .replace('`', "\\`");
        format!("\"{escaped}\"")
    } else {
        clean
    }
}

#[cfg(target_os = "linux")]
pub fn get_autostart_status() -> AutostartStatus {
    let path = autostart_desktop_path().ok();
    let enabled = path.as_ref().is_some_and(|p| p.exists());
    AutostartStatus {
        enabled,
        supported: true,
        mechanism: "xdg-autostart",
        target: path.map(|p| p.to_string_lossy().into_owned()),
    }
}

#[cfg(target_os = "linux")]
pub fn set_autostart_enabled(enabled: bool) -> Result<AutostartStatus> {
    let path = autostart_desktop_path()?;
    if enabled {
        let bin = resolve_launch_binary()?;
        let exec = format!("{} --minimized", escape_desktop_exec(&bin));
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("create autostart directory {}", parent.display()))?;
        }
        let desktop = format!(
            "[Desktop Entry]\n\
Type=Application\n\
Version=1.0\n\
Name=wire\n\
Comment=Direct OS Control MCP Engine\n\
Exec={exec}\n\
Icon=wire\n\
Terminal=false\n\
Categories=Development;Utility;\n\
X-GNOME-Autostart-enabled=true\n"
        );
        fs::write(&path, desktop).with_context(|| format!("write {}", path.display()))?;
    } else if path.exists() {
        fs::remove_file(&path).with_context(|| format!("remove {}", path.display()))?;
    }
    Ok(get_autostart_status())
}

#[cfg(target_os = "windows")]
const WIN_RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
#[cfg(target_os = "windows")]
const WIN_VALUE_NAME: &str = "wire";

#[cfg(target_os = "windows")]
pub fn get_autostart_status() -> AutostartStatus {
    use winreg::enums::KEY_READ;
    use winreg::HKCU;

    let enabled = HKCU
        .open_subkey_with_flags(WIN_RUN_KEY, KEY_READ)
        .and_then(|key| key.get_value::<String, _>(WIN_VALUE_NAME))
        .is_ok();
    AutostartStatus {
        enabled,
        supported: true,
        mechanism: "hkcu-run",
        target: Some(format!(r"HKCU\{WIN_RUN_KEY}\{WIN_VALUE_NAME}")),
    }
}

#[cfg(target_os = "windows")]
pub fn set_autostart_enabled(enabled: bool) -> Result<AutostartStatus> {
    use winreg::enums::{KEY_READ, KEY_SET_VALUE};
    use winreg::HKCU;

    if enabled {
        let bin = resolve_launch_binary()?;
        let sanitized: String = bin.chars().filter(|c| !c.is_control()).collect();
        let command = format!("\"{sanitized}\" --minimized");
        let (key, _disp) = HKCU
            .create_subkey(WIN_RUN_KEY)
            .map_err(|e| anyhow::anyhow!("open HKCU Run key: {e}"))?;
        key.set_value(WIN_VALUE_NAME, &command)
            .map_err(|e| anyhow::anyhow!("write HKCU Run value: {e}"))?;
    } else if let Ok(key) = HKCU.open_subkey_with_flags(WIN_RUN_KEY, KEY_READ | KEY_SET_VALUE) {
        let _ = key.delete_value(WIN_VALUE_NAME);
    }
    Ok(get_autostart_status())
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
pub fn get_autostart_status() -> AutostartStatus {
    AutostartStatus {
        enabled: false,
        supported: false,
        mechanism: "unsupported",
        target: None,
    }
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
pub fn set_autostart_enabled(_enabled: bool) -> Result<AutostartStatus> {
    anyhow::bail!("launch-on-boot is currently supported on Linux and Windows")
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn desktop_exec_escapes_spaces_and_strips_newlines() {
        assert_eq!(escape_desktop_exec("/usr/bin/wire"), "/usr/bin/wire");
        assert_eq!(
            escape_desktop_exec("/opt/my apps/wire.AppImage"),
            "\"/opt/my apps/wire.AppImage\""
        );
        assert_eq!(
            escape_desktop_exec("/tmp/wire\nExec=evil"),
            "/tmp/wireExec=evil"
        );
    }
}
