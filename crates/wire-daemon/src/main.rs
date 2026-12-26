mod admin;
mod doctor;
mod metrics;
mod notifier;
mod server;
mod service;
mod state;

use admin::build_admin_router;
use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use metrics::METRICS_SAMPLE_INTERVAL_SECS;
use notifier::spawn_notify_listener;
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
use wire_auth::{AuthStore, SECRET_CF_TOKEN, SECRET_NGROK_TOKEN};
use wire_core::{
    default_config_path, is_valid_slug, load_config, save_config, RouteConfig, TunnelConfig,
    TunnelMode, UndoStore, WireConfig, DEFAULT_ADMIN_PORT, DEFAULT_BIND, DEFAULT_MCP_PORT,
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
        /// Tunnel mode: local | cloudflare-quick | cloudflare-named | ngrok
        #[arg(long, default_value = "local")]
        tunnel: String,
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
    /// Inspect or configure Cloudflare / ngrok tunnels
    Tunnel {
        #[command(subcommand)]
        action: TunnelCmd,
    },
    /// Install or remove OS background daemon service
    Service {
        #[command(subcommand)]
        action: ServiceCmd,
    },
    /// Run local diagnostics (config, vault key, ports, binaries, warm shell latency)
    Doctor,
    /// Start MCP server, Mission Control dashboard, and tunnel supervisor
    Start,
    /// Ping /health and print uptime, version, and registered routes
    Status,
}

#[derive(Subcommand)]
enum ServiceCmd {
    /// Install auto-starting user daemon service (systemd / LaunchAgent / Windows Startup)
    Install,
    /// Remove the installed user daemon service
    Uninstall,
}

#[derive(Subcommand)]
enum RouteCmd {
    /// Register a hard-jailed repository route
    Add {
        slug: String,
        path: PathBuf,
        /// Disallow write_file, edit_file, shell, tasks, and clipboard writes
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

#[derive(Subcommand)]
enum TunnelCmd {
    /// Show configured tunnel mode, domain, and live status (if running)
    Status,
    /// Configure tunnel mode and store tokens encrypted in vault.enc
    Set {
        /// local | cloudflare-quick | cloudflare-named | ngrok
        mode: String,
        /// Optional Cloudflare tunnel token or ngrok authtoken (stored encrypted)
        #[arg(long)]
        token: Option<String>,
        /// Optional public hostname or reserved ngrok domain
        #[arg(long)]
        domain: Option<String>,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .init();

    let cli = Cli::parse();
    let cfg_path = cli.config.clone().unwrap_or_else(default_config_path);

    match cli.command {
        Commands::Init {
            mcp_port,
            admin_port,
            tunnel,
            force,
        } => cmd_init(&cfg_path, mcp_port, admin_port, &tunnel, force),
        Commands::Route { action } => cmd_route(&cfg_path, action),
        Commands::Key { action } => cmd_key(action),
        Commands::Undo { action } => cmd_undo(action),
        Commands::Tunnel { action } => cmd_tunnel(&cfg_path, action).await,
        Commands::Service { action } => match action {
            ServiceCmd::Install => service::install_service(Some(&cfg_path)),
            ServiceCmd::Uninstall => service::uninstall_service(),
        },
        Commands::Doctor => doctor::run_doctor(&cfg_path).await,
        Commands::Start => cmd_start(&cfg_path).await,
        Commands::Status => cmd_status(&cfg_path).await,
    }
}

fn cmd_init(
    cfg_path: &Path,
    mcp_port: u16,
    admin_port: u16,
    tunnel_raw: &str,
    force: bool,
) -> Result<()> {
    if cfg_path.exists() && !force {
        bail!(
            "config already exists at {} (pass --force to overwrite)",
            cfg_path.display()
        );
    }
    let Some(tunnel_mode) = TunnelMode::parse_mode(tunnel_raw) else {
        bail!(
            "invalid tunnel mode '{tunnel_raw}': use local, cloudflare-quick, cloudflare-named, or ngrok"
        );
    };

    let cfg = WireConfig {
        mcp_port,
        admin_port,
        tunnel: TunnelConfig {
            mode: tunnel_mode,
            domain: None,
        },
        ..WireConfig::default()
    };
    save_config(cfg_path, &cfg)?;

    println!("initialized wire config at {}", cfg_path.display());
    println!("  mcp_port:   {}", cfg.mcp_port);
    println!("  admin_port: {}", cfg.admin_port);
    println!("  tunnel:     {}", cfg.tunnel.mode.as_str());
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
            println!(
                "added route /mcp/d/{slug} [{mode}] -> {}",
                canonical.display()
            );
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

async fn cmd_tunnel(cfg_path: &Path, action: TunnelCmd) -> Result<()> {
    match action {
        TunnelCmd::Status => {
            let cfg = load_config(cfg_path)?;
            let auth = AuthStore::open_default()?;
            let admin_target = format!("127.0.0.1:{}", cfg.admin_port);
            if let Ok(live) = fetch_json_path(&admin_target, "/api/tunnel").await {
                let mode = live.get("mode").and_then(Value::as_str).unwrap_or("local");
                let state = live
                    .get("state")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown");
                let url = live
                    .get("public_url")
                    .and_then(Value::as_str)
                    .unwrap_or("—");
                let restarts = live.get("restarts").and_then(Value::as_u64).unwrap_or(0);
                println!("tunnel:   {mode} [{state}] (restarts: {restarts})");
                println!("url:      {url}");
                if let Some(hint) = live.get("binary_hint").and_then(Value::as_str) {
                    println!("hint:     {hint}");
                }
                if let Some(err) = live.get("error").and_then(Value::as_str) {
                    println!("error:    {err}");
                }
            } else {
                println!(
                    "tunnel mode:     {} (daemon not running)",
                    cfg.tunnel.mode.as_str()
                );
                println!(
                    "domain:          {}",
                    cfg.tunnel.domain.as_deref().unwrap_or("none")
                );
                println!("cf token saved:  {}", auth.has_secret(SECRET_CF_TOKEN));
                println!("ngrok saved:     {}", auth.has_secret(SECRET_NGROK_TOKEN));
            }
            Ok(())
        }
        TunnelCmd::Set {
            mode,
            token,
            domain,
        } => {
            let Some(parsed) = TunnelMode::parse_mode(&mode) else {
                bail!(
                    "invalid tunnel mode '{mode}': use local, cloudflare-quick, cloudflare-named, or ngrok"
                );
            };
            let mut cfg = load_config(cfg_path)?;
            cfg.tunnel = TunnelConfig {
                mode: parsed,
                domain: domain
                    .map(|d| d.trim().to_string())
                    .filter(|d| !d.is_empty()),
            };
            save_config(cfg_path, &cfg)?;

            if let Some(raw_token) = token.as_deref() {
                let auth = AuthStore::open_default()?;
                match parsed {
                    TunnelMode::CloudflareNamed => {
                        auth.set_secret(SECRET_CF_TOKEN, raw_token)?;
                        println!("stored encrypted Cloudflare tunnel token in vault.enc");
                    }
                    TunnelMode::Ngrok => {
                        auth.set_secret(SECRET_NGROK_TOKEN, raw_token)?;
                        println!("stored encrypted ngrok authtoken in vault.enc");
                    }
                    _ => {
                        println!("note: --token is only used for cloudflare-named or ngrok modes");
                    }
                }
            }

            println!("tunnel set to {}", parsed.as_str());
            if let Some(d) = &cfg.tunnel.domain {
                println!("  domain: {d}");
            }
            Ok(())
        }
    }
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
    let tunnel_mode = cfg.tunnel.mode.as_str();

    let state = Arc::new(AppState::new(cfg, cfg_path.to_path_buf(), auth, undo));
    state.tunnel.start();

    let mcp_app = build_mcp_router(Arc::clone(&state));
    let admin_app = build_admin_router(Arc::clone(&state));

    let mcp_listener = TcpListener::bind(mcp_addr)
        .await
        .with_context(|| format!("failed to bind MCP server at {mcp_addr}"))?;
    let admin_listener = TcpListener::bind(admin_addr)
        .await
        .with_context(|| format!("failed to bind Admin dashboard at {admin_addr}"))?;

    tracing::info!(
        "wire v{} started (routes: {route_count}, keys: {active_keys}, mode: {mode:?}, guard: {guard_mode:?}, tunnel: {tunnel_mode})",
        env!("CARGO_PKG_VERSION")
    );
    tracing::info!("MCP endpoint:      http://{mcp_addr}/mcp");
    tracing::info!("Mission Control:   http://{admin_addr}/");

    let (shutdown_tx, mut rx_mcp) = tokio::sync::watch::channel(false);
    let mut rx_admin = shutdown_tx.subscribe();
    let rx_metrics = shutdown_tx.subscribe();
    let rx_notify = shutdown_tx.subscribe();

    let metrics_task = spawn_metrics_sampler(Arc::clone(&state), rx_metrics);
    let notify_task = spawn_notify_listener(Arc::clone(&state), rx_notify);

    let mcp_listener = NoDelayListener(mcp_listener);
    let admin_listener = NoDelayListener(admin_listener);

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
                while !*rx_admin.borrow() {
                    if rx_admin.changed().await.is_err() {
                        break;
                    }
                }
            })
            .await
    });

    shutdown_signal().await;
    let _ = shutdown_tx.send(true);
    state.tunnel.shutdown();
    state.tasks.cancel_all().await;
    state.shells.kill_all().await;

    let (mcp_res, admin_res) = tokio::join!(mcp_task, admin_task);
    let _ = metrics_task.await;
    let _ = notify_task.await;
    mcp_res.context("MCP server task panicked")??;
    admin_res.context("Admin server task panicked")??;

    Ok(())
}

/// Thin `axum::serve::Listener` wrapper that enables `TCP_NODELAY` on every accepted socket.
struct NoDelayListener(TcpListener);

impl axum::serve::Listener for NoDelayListener {
    type Io = TcpStream;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            match self.0.accept().await {
                Ok((stream, addr)) => {
                    let _ = stream.set_nodelay(true);
                    return (stream, addr);
                }
                Err(err) => {
                    tracing::warn!("accept error: {err}");
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
            }
        }
    }

    fn local_addr(&self) -> std::io::Result<Self::Addr> {
        self.0.local_addr()
    }
}

fn spawn_metrics_sampler(
    state: Arc<AppState>,
    mut shutdown_rx: tokio::sync::watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(METRICS_SAMPLE_INTERVAL_SECS));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = ticker.tick() => {
                    let (cpu_pct, sys_ram_mb, proc_ram_mb) = state.system.sample_cpu_ram();
                    let active_tasks = state.tasks.running_count().await;
                    state.metrics.record_sample(
                        state.events.total_requests(),
                        state.events.total_errors(),
                        state.events.avg_latency_ms(),
                        cpu_pct,
                        sys_ram_mb,
                        proc_ram_mb,
                        active_tasks,
                    );
                }
                _ = shutdown_rx.changed() => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                }
            }
        }
    })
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

    match fetch_json_path(&target, "/health").await {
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
            println!("tunnel:      {}", cfg.tunnel.mode.as_str());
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

async fn fetch_json_path(target: &str, path: &str) -> Result<Value> {
    let mut stream = tokio::time::timeout(Duration::from_secs(2), TcpStream::connect(target))
        .await
        .context("connection timed out")?
        .context("connection refused")?;

    let req = format!("GET {path} HTTP/1.0\r\nHost: {target}\r\nConnection: close\r\n\r\n");
    stream.write_all(req.as_bytes()).await?;

    let mut raw = Vec::new();
    tokio::time::timeout(Duration::from_secs(2), stream.read_to_end(&mut raw))
        .await
        .context("read timed out")??;

    let text = String::from_utf8(raw).context("non-UTF-8 response")?;
    let body = text
        .split_once("\r\n\r\n")
        .or_else(|| text.split_once("\n\n"))
        .map(|(_, b)| b)
        .unwrap_or("");
    serde_json::from_str(body).context("invalid JSON response")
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
