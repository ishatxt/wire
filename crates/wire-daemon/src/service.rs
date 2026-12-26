use anyhow::{Context, Result};
use std::fs;
use std::path::PathBuf;

/// Install `wire` as an auto-starting user background service for the current OS.
pub fn install_service(config_path: Option<&std::path::Path>) -> Result<()> {
    let exe = std::env::current_exe().context("failed to determine current wire binary path")?;
    let exe_str = exe.display().to_string();
    #[cfg(not(target_os = "macos"))]
    let cfg_arg = config_path
        .map(|p| format!(" --config {}", shell_quote(&p.display().to_string())))
        .unwrap_or_default();

    #[cfg(target_os = "linux")]
    {
        let unit_dir = home_dir()
            .context("could not resolve home directory")?
            .join(".config")
            .join("systemd")
            .join("user");
        fs::create_dir_all(&unit_dir)
            .with_context(|| format!("failed to create {}", unit_dir.display()))?;
        let unit_path = unit_dir.join("wire.service");
        let unit = format!(
            "[Unit]\n\
Description=wire MCP device controller daemon\n\
After=network-online.target\n\
\n\
[Service]\n\
Type=simple\n\
ExecStart={exe_str}{cfg_arg} start\n\
Restart=on-failure\n\
RestartSec=3\n\
Environment=RUST_LOG=info\n\
\n\
[Install]\n\
WantedBy=default.target\n"
        );
        fs::write(&unit_path, unit)
            .with_context(|| format!("failed to write {}", unit_path.display()))?;
        println!("installed systemd user service: {}", unit_path.display());
        println!("enable and start with:");
        println!("  systemctl --user daemon-reload && systemctl --user enable --now wire");
        Ok(())
    }

    #[cfg(target_os = "macos")]
    {
        let agents_dir = home_dir()
            .context("could not resolve home directory")?
            .join("Library")
            .join("LaunchAgents");
        fs::create_dir_all(&agents_dir)
            .with_context(|| format!("failed to create {}", agents_dir.display()))?;
        let plist_path = agents_dir.join("dev.wire.daemon.plist");
        let mut args_xml = format!("    <string>{}</string>\n", xml_escape(&exe_str));
        if let Some(p) = config_path {
            args_xml.push_str("    <string>--config</string>\n");
            args_xml.push_str(&format!(
                "    <string>{}</string>\n",
                xml_escape(&p.display().to_string())
            ));
        }
        args_xml.push_str("    <string>start</string>\n");

        let plist = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
\"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<plist version=\"1.0\">\n\
<dict>\n\
  <key>Label</key>\n\
  <string>dev.wire.daemon</string>\n\
  <key>ProgramArguments</key>\n\
  <array>\n\
{args_xml}  </array>\n\
  <key>RunAtLoad</key>\n\
  <true/>\n\
  <key>KeepAlive</key>\n\
  <true/>\n\
  <key>StandardOutPath</key>\n\
  <string>/tmp/wire.out.log</string>\n\
  <key>StandardErrorPath</key>\n\
  <string>/tmp/wire.err.log</string>\n\
</dict>\n\
</plist>\n"
        );
        fs::write(&plist_path, plist)
            .with_context(|| format!("failed to write {}", plist_path.display()))?;
        println!("installed LaunchAgent: {}", plist_path.display());
        println!("load now with:");
        println!("  launchctl load -w {}", plist_path.display());
        Ok(())
    }

    #[cfg(target_os = "windows")]
    {
        let startup_dir = windows_startup_dir()?;
        fs::create_dir_all(&startup_dir)
            .with_context(|| format!("failed to create {}", startup_dir.display()))?;
        let launcher_path = startup_dir.join("wire-daemon.cmd");
        let cmd = format!("@echo off\r\nstart \"\" /B \"{exe_str}\"{cfg_arg} start\r\n");
        fs::write(&launcher_path, cmd)
            .with_context(|| format!("failed to write {}", launcher_path.display()))?;
        println!(
            "installed Windows startup launcher: {}",
            launcher_path.display()
        );
        println!("or register a Scheduled Task manually:");
        println!("  schtasks /Create /SC ONLOGON /TN wire /TR \"\\\"{exe_str}\\\" start\" /F");
        Ok(())
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let _ = (exe_str, cfg_arg);
        anyhow::bail!("automatic service installation is not supported on this OS")
    }
}

/// Remove the user background service installed by `wire service install`.
pub fn uninstall_service() -> Result<()> {
    let target = service_file_path()?;
    if target.exists() {
        fs::remove_file(&target)
            .with_context(|| format!("failed to remove {}", target.display()))?;
        println!("removed service file: {}", target.display());
    } else {
        println!("no service file found at {}", target.display());
    }

    #[cfg(target_os = "linux")]
    println!("disable active unit with: systemctl --user disable --now wire");
    #[cfg(target_os = "macos")]
    println!(
        "unload agent with: launchctl unload -w {}",
        target.display()
    );
    #[cfg(target_os = "windows")]
    println!("if you created a Scheduled Task, remove with: schtasks /Delete /TN wire /F");

    Ok(())
}

fn service_file_path() -> Result<PathBuf> {
    #[cfg(target_os = "linux")]
    {
        Ok(home_dir()
            .context("could not resolve home directory")?
            .join(".config")
            .join("systemd")
            .join("user")
            .join("wire.service"))
    }
    #[cfg(target_os = "macos")]
    {
        Ok(home_dir()
            .context("could not resolve home directory")?
            .join("Library")
            .join("LaunchAgents")
            .join("dev.wire.daemon.plist"))
    }
    #[cfg(target_os = "windows")]
    {
        Ok(windows_startup_dir()?.join("wire-daemon.cmd"))
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        anyhow::bail!("unsupported OS")
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

#[cfg(target_os = "windows")]
fn windows_startup_dir() -> Result<PathBuf> {
    let appdata = std::env::var_os("APPDATA").context("APPDATA environment variable is missing")?;
    Ok(PathBuf::from(appdata)
        .join("Microsoft")
        .join("Windows")
        .join("Start Menu")
        .join("Programs")
        .join("Startup"))
}

#[cfg(target_os = "linux")]
fn shell_quote(s: &str) -> String {
    if s.contains([' ', '\t', '"', '\'']) {
        format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        s.to_string()
    }
}

#[cfg(not(target_os = "linux"))]
#[allow(dead_code)]
fn shell_quote(s: &str) -> String {
    s.to_string()
}

#[cfg(target_os = "macos")]
fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
