mod server;

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use serde_json::Value;
use server::{build_router, AppState};
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tracing_subscriber::EnvFilter;
use wire_core::{
    default_config_path, is_valid_slug, load_config, save_config, RouteConfig, WireConfig,
    DEFAULT_ADMIN_PORT, DEFAULT_BIND, DEFAULT_MCP_PORT,
};

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[derive(Parser)]
#[command(
    name = "wire",
    version,
    about = "wire — ultra-fast, lightweight Rust MCP device controller"
)]
struct Cli {
    /// Override config path (defaults to ~/.wire/config.json)
    #[arg(long, global = true)]
    config: Option<PathBuf>,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Create default ~/.wire/config.json
    Init {
        #[arg(long, default_value_t = DEFAULT_MCP_PORT)]
        mcp_port: u16,
        #[arg(long, default_value_t = DEFAULT_ADMIN_PORT)]
        admin_port: u16,
        /// Overwrite existing config file
        #[arg(long)]
        force: bool,
    },
    /// Register, list, or remove hard-jailed repo routes (/mcp/d/{slug})
    Route {
        #[command(subcommand)]
        action: RouteCmd,
    },
    /// Start the stateless MCP HTTP server with graceful shutdown
    Start,
    /// Ping /health and print uptime, version, and registered routes
    Status,
}

#[derive(Subcommand)]
enum RouteCmd {
    /// Register a hard-jailed repository route
    Add {
        slug: String,
        path: PathBuf,
        /// Disallow write_file and edit_file on this route
        #[arg(long)]
        read_only: bool,
        /// Optional human-readable description
        #[arg(long)]
        description: Option<String>,
    },
    /// Remove a registered route by slug
    Remove { slug: String },
    /// List registered routes
    List,
}

#[tokio::main]
async fn main() -> Result<()> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .init();

    let cli = Cli::parse();
    let cfg_path = cli.config.unwrap_or_else(default_config_path);

    match cli.command {
        Commands::Init {
            mcp_port,
            admin_port,
            force,
        } => cmd_init(&cfg_path, mcp_port, admin_port, force),
        Commands::Route { action } => cmd_route(&cfg_path, action),
        Commands::Start => cmd_start(&cfg_path).await,
        Commands::Status => cmd_status(&cfg_path).await,
    }
}

fn cmd_init(cfg_path: &Path, mcp_port: u16, admin_port: u16, force: bool) -> Result<()> {
    if cfg_path.exists() && !force {
        bail!(
            "config already exists at {} (pass --force to overwrite)",
            cfg_path.display()
        );
    }

    let cfg = WireConfig {
        mcp_port,
        admin_port,
        ..WireConfig::default()
    };
    save_config(cfg_path, &cfg)?;

    println!("initialized wire config at {}", cfg_path.display());
    println!("  mcp_port:   {}", cfg.mcp_port);
    println!("  admin_port: {}", cfg.admin_port);
    println!("  root:       {}", cfg.default_root.display());
    println!("  mode:       {:?}", cfg.sensitive_mode);
    Ok(())
}

fn cmd_route(cfg_path: &Path, action: RouteCmd) -> Result<()> {
    let mut cfg = load_config(cfg_path)?;

    match action {
        RouteCmd::Add {
            slug,
            path,
            read_only,
            description,
        } => {
            if !is_valid_slug(&slug) {
                bail!("invalid slug '{slug}': use 1..=64 ASCII letters, digits, '-' or '_' (no leading '-')");
            }
            if !path.exists() {
                bail!("route path does not exist: {}", path.display());
            }
            let canonical = fs::canonicalize(&path)
                .with_context(|| format!("failed to canonicalize {}", path.display()))?;
            if !canonical.is_dir() {
                bail!("route path is not a directory: {}", canonical.display());
            }

            cfg.routes.insert(
                slug.clone(),
                RouteConfig {
                    path: canonical.clone(),
                    read_only,
                    sensitive_mode: None,
                    description,
                },
            );
            save_config(cfg_path, &cfg)?;
            let mode = if read_only { "ro" } else { "rw" };
            println!("added route /mcp/d/{slug} [{mode}] -> {}", canonical.display());
        }
        RouteCmd::Remove { slug } => {
            if cfg.routes.remove(&slug).is_none() {
                bail!("route '{slug}' not found");
            }
            save_config(cfg_path, &cfg)?;
            println!("removed route '{slug}'");
        }
        RouteCmd::List => {
            if cfg.routes.is_empty() {
                println!("no routes registered (use `wire route add <slug> <path>`)");
                return Ok(());
            }
            for (slug, route) in &cfg.routes {
                let mode = if route.read_only { "ro" } else { "rw" };
                println!("/mcp/d/{slug} [{mode}] -> {}", route.path.display());
            }
        }
    }

    Ok(())
}

async fn cmd_start(cfg_path: &Path) -> Result<()> {
    let cfg = load_config(cfg_path)?;
    let bind_str = format_host_port(&cfg.bind, cfg.mcp_port);
    let addr: SocketAddr = bind_str
        .parse()
        .with_context(|| format!("invalid bind address {bind_str}"))?;

    let route_count = cfg.routes.len();
    let mode = cfg.sensitive_mode;
    let state = Arc::new(AppState::new(cfg));
    let app = build_router(state);

    let listener = TcpListener::bind(addr)
        .await
        .with_context(|| format!("failed to bind {addr}"))?;

    tracing::info!(
        "wire v{} listening on http://{addr} (routes: {route_count}, sensitive_mode: {mode:?})",
        env!("CARGO_PKG_VERSION")
    );
    tracing::info!("global MCP endpoint: http://{addr}/mcp");

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .context("server exited with error")?;

    Ok(())
}

async fn cmd_status(cfg_path: &Path) -> Result<()> {
    let cfg = if cfg_path.exists() {
        load_config(cfg_path)?
    } else {
        WireConfig {
            bind: DEFAULT_BIND.to_string(),
            mcp_port: DEFAULT_MCP_PORT,
            ..WireConfig::default()
        }
    };

    let connect_host = match cfg.bind.as_str() {
        "0.0.0.0" => "127.0.0.1",
        "::" => "::1",
        other => other,
    };
    let target = format_host_port(connect_host, cfg.mcp_port);

    match fetch_health(&target).await {
        Ok(health) => {
            let status = health
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            let version = health
                .get("version")
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            let uptime = health
                .get("uptime_secs")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            println!("wire status: {status} (v{version}, uptime {uptime}s)");
            println!("endpoint:    http://{target}/mcp");
            println!("routes:      {}", cfg.routes.len());
            for (slug, route) in &cfg.routes {
                let mode = if route.read_only { "ro" } else { "rw" };
                println!("  /mcp/d/{slug} [{mode}] -> {}", route.path.display());
            }
            Ok(())
        }
        Err(err) => {
            bail!("wire daemon unreachable at http://{target}/health: {err}");
        }
    }
}

fn format_host_port(host: &str, port: u16) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

async fn fetch_health(target: &str) -> Result<Value> {
    let mut stream = tokio::time::timeout(Duration::from_secs(2), TcpStream::connect(target))
        .await
        .context("connection timed out")?
        .context("connection refused")?;

    let req = format!("GET /health HTTP/1.0\r\nHost: {target}\r\nConnection: close\r\n\r\n");
    stream.write_all(req.as_bytes()).await?;

    let mut raw = Vec::new();
    tokio::time::timeout(Duration::from_secs(2), stream.read_to_end(&mut raw))
        .await
        .context("read timed out")??;

    let text = String::from_utf8(raw).context("non-UTF-8 health response")?;
    let body = text
        .split_once("\r\n\r\n")
        .or_else(|| text.split_once("\n\n"))
        .map(|(_, b)| b)
        .unwrap_or("");
    serde_json::from_str(body).context("invalid JSON in /health response")
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut sig) => {
                sig.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => {},
        () = terminate => {},
    }
    tracing::info!("shutdown signal received, stopping wire daemon");
}
