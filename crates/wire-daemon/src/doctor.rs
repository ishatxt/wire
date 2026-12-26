use anyhow::Result;
use std::net::TcpListener as StdTcpListener;
use std::path::Path;
use std::process::Command;
use std::time::Instant;
use wire_core::{
    default_config_dir, load_config, SensitiveMode, DEFAULT_ADMIN_PORT, DEFAULT_MCP_PORT,
};
use wire_tools::WarmShellPool;

pub struct DoctorCheckRow {
    pub name: &'static str,
    pub status: &'static str,
    pub detail: String,
}

type CheckRow = DoctorCheckRow;

/// Run end-to-end local diagnostics for config, vault permissions, ports, tools, and warm shell.
pub async fn run_doctor(cfg_path: &Path) -> Result<()> {
    let rows = collect_doctor_rows(cfg_path).await;
    println!();
    println!("wire doctor v{}", env!("CARGO_PKG_VERSION"));
    println!("{:-<76}", "");
    println!("{:<14} {:<8} DETAIL", "CHECK", "STATUS");
    println!("{:-<76}", "");
    let mut warnings = 0usize;
    for r in &rows {
        if r.status != "PASS" {
            warnings += 1;
        }
        println!("{:<14} {:<8} {}", r.name, r.status, r.detail);
    }
    println!("{:-<76}", "");
    if warnings == 0 {
        println!("all checks passed.");
    } else {
        println!("{warnings} warning(s) reported.");
    }
    println!();
    Ok(())
}

/// Collect diagnostic rows without printing, shared by CLI `wire doctor` and the desktop GUI.
pub async fn collect_doctor_rows(cfg_path: &Path) -> Vec<DoctorCheckRow> {
    let mut rows = Vec::new();
    let mut mcp_port = DEFAULT_MCP_PORT;
    let mut admin_port = DEFAULT_ADMIN_PORT;
    let mut shell_cwd = std::env::current_dir().unwrap_or_else(|_| ".".into());

    // 1. Config validity
    if cfg_path.exists() {
        match load_config(cfg_path) {
            Ok(cfg) => {
                mcp_port = cfg.mcp_port;
                admin_port = cfg.admin_port;
                if cfg.default_root.exists() {
                    shell_cwd = cfg.default_root.clone();
                }
                rows.push(CheckRow {
                    name: "config",
                    status: "PASS",
                    detail: format!(
                        "{} (routes: {}, guard: {:?}, tunnel: {})",
                        cfg_path.display(),
                        cfg.routes.len(),
                        cfg.guard_mode,
                        cfg.tunnel.mode.as_str()
                    ),
                });
            }
            Err(err) => {
                rows.push(CheckRow {
                    name: "config",
                    status: "WARN",
                    detail: format!("failed to parse {}: {err}", cfg_path.display()),
                });
            }
        }
    } else {
        rows.push(CheckRow {
            name: "config",
            status: "WARN",
            detail: format!("not found at {} (run `wire init`)", cfg_path.display()),
        });
    }

    // 2. Vault master key permissions
    let key_path = default_config_dir().join("master.key");
    if key_path.exists() {
        rows.push(check_key_permissions(&key_path));
    } else {
        rows.push(CheckRow {
            name: "vault key",
            status: "WARN",
            detail: format!(
                "{} not created yet (initialized on first key/secret write)",
                key_path.display()
            ),
        });
    }

    // 3. Port availability
    rows.push(check_port("mcp port", mcp_port));
    rows.push(check_port("admin port", admin_port));

    // 4. Optional & core binaries on PATH + OS sandbox capability
    rows.push(check_binary("git", &["--version"]));
    rows.push(check_binary("cloudflared", &["--version"]));
    rows.push(check_binary("ngrok", &["version"]));
    let sb = wire_sandbox::detect_capabilities();
    rows.push(CheckRow {
        name: "sandbox",
        status: if sb.available { "PASS" } else { "WARN" },
        detail: format!("{} ({})", sb.mechanism, sb.detail),
    });

    // 5. Warm shell round-trip latency test
    let pool = WarmShellPool::new();
    let probe_cmd = if cfg!(windows) {
        "Write-Output wire_ok"
    } else {
        "echo wire_ok"
    };
    let warm_res = pool
        .run(
            "doctor",
            &shell_cwd,
            probe_cmd,
            Some(5),
            SensitiveMode::Strict,
        )
        .await;
    match warm_res {
        Ok(_) => {
            let t0 = Instant::now();
            let second = pool
                .run(
                    "doctor",
                    &shell_cwd,
                    probe_cmd,
                    Some(5),
                    SensitiveMode::Strict,
                )
                .await;
            let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
            pool.kill_all().await;
            match second {
                Ok(out) if out.stdout.contains("wire_ok") => {
                    rows.push(CheckRow {
                        name: "warm shell",
                        status: "PASS",
                        detail: format!("round-trip {:.2} ms (persistent pipe)", elapsed_ms),
                    });
                }
                Ok(out) => {
                    rows.push(CheckRow {
                        name: "warm shell",
                        status: "WARN",
                        detail: format!("unexpected output (exit {})", out.exit_code),
                    });
                }
                Err(err) => {
                    rows.push(CheckRow {
                        name: "warm shell",
                        status: "WARN",
                        detail: format!("second call failed: {err}"),
                    });
                }
            }
        }
        Err(err) => {
            pool.kill_all().await;
            rows.push(CheckRow {
                name: "warm shell",
                status: "WARN",
                detail: format!("spawn failed: {err}"),
            });
        }
    }

    rows
}

fn check_port(name: &'static str, port: u16) -> CheckRow {
    match StdTcpListener::bind(("127.0.0.1", port)) {
        Ok(listener) => {
            drop(listener);
            CheckRow {
                name,
                status: "PASS",
                detail: format!("127.0.0.1:{port} available"),
            }
        }
        Err(err) => CheckRow {
            name,
            status: "WARN",
            detail: format!("127.0.0.1:{port} busy or in use ({err})"),
        },
    }
}

fn check_binary(name: &'static str, args: &[&str]) -> CheckRow {
    match Command::new(name).args(args).output() {
        Ok(out) if out.status.success() => {
            let line = String::from_utf8_lossy(&out.stdout)
                .lines()
                .next()
                .unwrap_or("found")
                .trim()
                .to_string();
            let detail = if line.is_empty() {
                String::from_utf8_lossy(&out.stderr)
                    .lines()
                    .next()
                    .unwrap_or("found")
                    .trim()
                    .to_string()
            } else {
                line
            };
            CheckRow {
                name,
                status: "PASS",
                detail,
            }
        }
        Ok(out) => CheckRow {
            name,
            status: "WARN",
            detail: format!("exited with status {}", out.status),
        },
        Err(_) => CheckRow {
            name,
            status: "WARN",
            detail: format!("{name} not found on PATH"),
        },
    }
}

#[cfg(unix)]
fn check_key_permissions(path: &Path) -> CheckRow {
    use std::os::unix::fs::PermissionsExt;
    match std::fs::metadata(path) {
        Ok(meta) => {
            let mode = meta.permissions().mode() & 0o777;
            if mode == 0o600 {
                CheckRow {
                    name: "vault key",
                    status: "PASS",
                    detail: format!("{} (mode {:04o})", path.display(), mode),
                }
            } else {
                CheckRow {
                    name: "vault key",
                    status: "WARN",
                    detail: format!(
                        "{} has mode {:04o}; tighten with `chmod 600`",
                        path.display(),
                        mode
                    ),
                }
            }
        }
        Err(err) => CheckRow {
            name: "vault key",
            status: "WARN",
            detail: format!("stat failed: {err}"),
        },
    }
}

#[cfg(not(unix))]
fn check_key_permissions(path: &Path) -> CheckRow {
    CheckRow {
        name: "vault key",
        status: "PASS",
        detail: format!("{} present (NTFS ACL managed by OS)", path.display()),
    }
}
