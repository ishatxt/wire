mod admin;
mod server;
mod state;

use admin::build_admin_router;
use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use serde_json::Value;
use server::build_mcp_router;
use state::AppState;
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tracing_subscriber::EnvFilter;
use wire_auth::AuthStore;
use wire_core::{
    default_config_path, is_valid_slug, load_config, save_config, RouteConfig, UndoStore,
    WireConfig, DEFAULT_ADMIN_PORT, DEFAULT_BIND, DEFAULT_MCP_PORT,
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
    /// Create, list, or revoke encrypted API keys
    Key {
        #[command(subcommand)]
        action: KeyCmd,
    },
    /// Inspect or restore Time-Travel Undo snapshots
    Undo {
        #[command(subcommand)]
        action: UndoCmd,
    },
    /// Start both the MCP HTTP server and local Mission Control dashboard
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

#[derive(Subcommand)]
enum KeyCmd {
    /// Create a new scoped API key (plaintext shown once)
    Create {
        #[arg(long)]
        label: String,
        /// Key scope: '*' (global) or 'd/<slug>' (single repo)
        #[arg(long, default_value = "*")]
        scope: String,
        /// Lifetime: never, 10m, 24h, 30d, etc.
        #[arg(long, default_value = "never")]
        ttl: String,
    },
    /// List API keys (metadata and prefixes only)
    List,
    /// Revoke an API key by ID
    Revoke { id: String },
}

#[derive(Subcommand)]
enum UndoCmd {
    /// List recorded file snapshots
    List,
    /// Atomically restore a file from a snapshot ID
    Restore { snapshot_id: String },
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
        Commands::Key { action } => cmd_key(action),
        Commands::Undo { action } => cmd_undo(action),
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
    println!("  guard:      {:?}", cfg.guard_mode);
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

fn cmd_key(action: KeyCmd) -> Result<()> {
    let store = AuthStore::open_default()?;
    match action {
        KeyCmd::Create { label, scope, ttl } => {
            let created = store.create_key(&label, &scope, &ttl)?;
            println!("created API key (shown once — store it securely):");
            println!("  id:      {}", created.record.id);
            println!("  label:   {}", created.record.label);
            println!("  scope:   {}", created.record.scope);
            println!(
                "  expires: {}",
                created
                    .record
                    .expires_at
                    .map(|d| d.to_rfc3339())
                    .unwrap_or_else(|| "never".to_string())
            );
            println!("  key:     {}", created.key);
        }
        KeyCmd::List => {
            let keys = store.list_keys();
            if keys.is_empty() {
                println!("no API keys stored (use `wire key create --label <name>`)");
                return Ok(());
            }
            for k in keys {
                let status = if k.revoked {
                    "revoked"
                } else if k.expired {
                    "expired"
                } else {
                    "active"
                };
                println!(
                    "{}  {}…  [{}]  scope={}  label={}",
                    k.id, k.key_prefix, status, k.scope, k.label
                );
            }
        }
        KeyCmd::Revoke { id } => {
            let revoked = store.revoke_key(&id)?;
            println!("revoked API key {} ({})", revoked.id, revoked.label);
        }
    }
    Ok(())
}

fn cmd_undo(action: UndoCmd) -> Result<()> {
    let store = UndoStore::default_store();
    match action {
        UndoCmd::List => {
            let snaps = store.list_snapshots()?;
            if snaps.is_empty() {
                println!("no undo snapshots recorded yet");
                return Ok(());
            }
            for s in snaps {
                println!(
                    "{}  {}  {}  [{}]  {}",
                    s.id,
                    s.timestamp.format("%Y-%m-%d %H:%M:%S UTC"),
                    s.tool,
                    s.route,
                    s.display_path
                );
            }
        }
        UndoCmd::Restore { snapshot_id } => {
            let restored = store.restore_snapshot(&snapshot_id)?;
            println!(
                "{} {} (snapshot {})",
                restored.restored_action, restored.display_path, restored.id
            );
        }
    }
    Ok(())
}

async fn cmd_start(cfg_path: &Path) -> Result<()> {
    let cfg = load_config(cfg_path)?;
    let mcp_bind = format_host_port(&cfg.bind, cfg.mcp_port);
    let mcp_addr: SocketAddr = mcp_bind
        .parse()
        .with_context(|| format!("invalid MCP bind address {mcp_bind}"))?;
    let admin_addr: SocketAddr = format!("127.0.0.1:{}", cfg.admin_port)
        .parse()
        .context("invalid admin bind address")?;

    let auth = Arc::new(AuthStore::open_default()?);
    let undo = Arc::new(UndoStore::default_store());
    let route_count = cfg.routes.len();
    let active_keys = auth.active_key_count();
    let mode = cfg.sensitive_mode;
    let guard_mode = cfg.guard_mode;

    let state = Arc::new(AppState::new(cfg, cfg_path.to_path_buf(), auth, undo));
    let mcp_app = build_mcp_router(Arc::clone(&state));
    let admin_app = build_admin_router(state);

    let mcp_listener = TcpListener::bind(mcp_addr)
        .await
        .with_context(|| format!("failed to bind MCP server at {mcp_addr}"))?;
    let admin_listener = TcpListener::bind(admin_addr)
        .await
        .with_context(|| format!("failed to bind Admin dashboard at {admin_addr}"))?;

    tracing::info!(
        "wire v{} started (routes: {route_count}, keys: {active_keys}, mode: {mode:?}, guard: {guard_mode:?})",
        env!("CARGO_PKG_VERSION")
    );
    tracing::info!("MCP endpoint:      http://{mcp_addr}/mcp");
    tracing::info!("Mission Control:   http://{admin_addr}/");

    let (shutdown_tx, shutdown_rx_mcp) = tokio::sync::watch::channel(false);
    let mut shutdown_rx_admin = shutdown_tx.subscribe();
    let mut rx_mcp = shutdown_rx_mcp;

    let mcp_task = tokio::spawn(async move {
        axum::serve(mcp_listener, mcp_app)
            .with_graceful_shutdown(async move {
                while !*rx_mcp.borrow() {
                    if rx_mcp.changed().await.is_err() {
                        break;
                    }
                }
            })
            .await
    });

    let admin_task = tokio::spawn(async move {
        axum::serve(admin_listener, admin_app)
            .with_graceful_shutdown(async move {
                while !*shutdown_rx_admin.borrow() {
                    if shutdown_rx_admin.changed().await.is_err() {
                        break;
                    }
                }
            })
            .await
    });

    shutdown_signal().await;
    let _ = shutdown_tx.send(true);

    let (mcp_res, admin_res) = tokio::join!(mcp_task, admin_task);
    mcp_res.context("MCP server task panicked")??;
    admin_res.context("Admin server task panicked")??;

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
            let guard = health
                .get("guard_mode")
                .and_then(Value::as_str)
                .unwrap_or("turbo");
            println!("wire status: {status} (v{version}, uptime {uptime}s, guard {guard})");
            println!("MCP:         http://{target}/mcp");
            println!("dashboard:   http://127.0.0.1:{}/", cfg.admin_port);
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
