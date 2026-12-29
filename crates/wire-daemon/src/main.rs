#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod admin;
mod autostart;
mod context_caps;
mod diagnostics;
mod doctor;
mod fuzzy_edit;
mod gpu;
mod gui_host;
mod metrics;
mod notifier;
mod oauth;
mod pty_manager;
mod server;
mod service;
mod state;
mod updater;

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
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::EnvFilter;
use wire_auth::{AuthStore, SECRET_CF_TOKEN, SECRET_NGROK_TOKEN};
use wire_core::{
    default_config_dir, default_config_path, is_valid_slug, load_config, save_config, RouteConfig,
    TunnelConfig, TunnelMode, UndoStore, WireConfig, DEFAULT_ADMIN_PORT, DEFAULT_BIND,
    DEFAULT_MCP_PORT,
};
use wire_mesh::{ensure_node_identity, start_quic_listener};
use wire_trace::{replay_trace, TraceRecorder};
use wire_wasm::PluginManager;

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

    /// Start minimized to the system tray when launching the desktop GUI
    #[arg(long)]
    minimized: bool,

    #[command(subcommand)]
    command: Option<Commands>,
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
    /// Manage multi-device P2P QUIC fleet mesh
    Fleet {
        #[command(subcommand)]
        action: FleetCmd,
    },
    /// Join a remote wire hub using a one-time join token
    Join {
        hub_addr: String,
        #[arg(long)]
        name: String,
        #[arg(long)]
        token: String,
    },
    /// Manage sandboxed WASM plugins
    Plugin {
        #[command(subcommand)]
        action: PluginCmd,
    },
    /// Inspect recorded .wiretrace macro sessions
    Trace {
        #[command(subcommand)]
        action: TraceCmd,
    },
    /// Replay a recorded .wiretrace macro session
    Replay {
        trace_id: String,
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        slug: Option<String>,
    },
    /// Launch the native wire desktop Control Center GUI
    Gui {
        /// Start silently in the system tray without opening the main window
        #[arg(long)]
        minimized: bool,
    },
    /// Start MCP server, Mission Control dashboard, and tunnel supervisor
    Start,
    /// Ping /health and print uptime, version, and registered routes
    Status,
}

#[derive(Subcommand)]
enum FleetCmd {
    /// Initialize local node TLS identity and emit a join token command
    Init,
    /// List fleet nodes from the running daemon
    List,
}

#[derive(Subcommand)]
enum PluginCmd {
    /// List installed WASM plugins
    List,
    /// Install a .wasm plugin and sidecar .json manifest
    Add { wasm: PathBuf, manifest: PathBuf },
    /// Enable or disable an installed WASM plugin
    Toggle { name: String },
    /// Remove an installed WASM plugin
    Remove { name: String },
}

#[derive(Subcommand)]
enum TraceCmd {
    /// List recorded .wiretrace sessions
    List,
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

#[cfg(all(windows, not(debug_assertions)))]
fn attach_parent_console_if_cli() {
    if std::env::args_os().len() > 1 {
        use windows_sys::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
        // SAFETY: Best-effort attach to parent terminal so CLI flags print output on Windows.
        unsafe {
            let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

#[cfg(not(all(windows, not(debug_assertions))))]
fn attach_parent_console_if_cli() {}

static LOG_RING: std::sync::OnceLock<Arc<diagnostics::LogRing>> = std::sync::OnceLock::new();

pub(crate) fn shared_log_ring() -> Arc<diagnostics::LogRing> {
    Arc::clone(LOG_RING.get_or_init(|| Arc::new(diagnostics::LogRing::new())))
}

fn main() -> Result<()> {
    attach_parent_console_if_cli();

    let log_ring = shared_log_ring();
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = tracing_subscriber::registry()
        .with(filter)
        .with(tracing_subscriber::fmt::layer().with_target(false))
        .with(diagnostics::LogRingLayer::new(Arc::clone(&log_ring)))
        .try_init();

    let raw_args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    if raw_args.len() == 1 {
        return gui_host::run_desktop_gui(default_config_path(), false);
    }
    if raw_args.len() == 2 && raw_args[1] == "--minimized" {
        return gui_host::run_desktop_gui(default_config_path(), true);
    }

    let cli = Cli::parse();
    let cfg_path = cli.config.clone().unwrap_or_else(default_config_path);

    let Some(command) = cli.command else {
        return gui_host::run_desktop_gui(cfg_path, cli.minimized);
    };

    if let Commands::Gui { minimized } = command {
        return gui_host::run_desktop_gui(cfg_path, minimized || cli.minimized);
    }

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("failed to start Tokio runtime")?;

    rt.block_on(async move {
        match command {
            Commands::Gui { .. } => unreachable!(),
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
            Commands::Fleet { action } => cmd_fleet(&cfg_path, action).await,
            Commands::Join {
                hub_addr,
                name,
                token,
            } => cmd_join(&cfg_path, &hub_addr, &name, &token).await,
            Commands::Plugin { action } => cmd_plugin(action).await,
            Commands::Trace { action } => cmd_trace(action),
            Commands::Replay {
                trace_id,
                dry_run,
                slug,
            } => cmd_replay(&cfg_path, &trace_id, dry_run, slug.as_deref()).await,
            Commands::Start => cmd_start(&cfg_path).await,
            Commands::Status => cmd_status(&cfg_path).await,
        }
    })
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
                    sandbox: true,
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

pub(crate) async fn build_engine_state(
    cfg: WireConfig,
    cfg_path: &Path,
    auth: Arc<AuthStore>,
    undo: Arc<UndoStore>,
) -> Result<Arc<AppState>> {
    let route_entries: Vec<(String, PathBuf, wire_core::SensitiveMode)> = cfg
        .routes
        .iter()
        .map(|(slug, r)| {
            (
                slug.clone(),
                r.path.clone(),
                r.sensitive_mode.unwrap_or(cfg.sensitive_mode),
            )
        })
        .collect();

    let state = Arc::new(AppState::new_with_logs(
        cfg,
        cfg_path.to_path_buf(),
        auth,
        undo,
        shared_log_ring(),
    ));
    if let Ok(reloaded) = state.plugins.reload().await {
        tracing::info!("loaded {reloaded} WASM plugin(s)");
    }
    state.invalidate_tools_cache().await;

    for (slug, root, smode) in route_entries {
        state.index.watch_repo(slug, root, smode);
    }

    Ok(state)
}

pub(crate) async fn serve_engine(
    state: Arc<AppState>,
    mcp_addr: SocketAddr,
    admin_addr: SocketAddr,
    mut shutdown_rx: tokio::sync::watch::Receiver<bool>,
) -> Result<()> {
    let (bind, quic_port, route_count, active_keys, mode, guard_mode, tunnel_mode) = {
        let cfg = state.config.read().await;
        (
            cfg.bind.clone(),
            cfg.quic_port,
            cfg.routes.len(),
            state.auth.active_key_count(),
            cfg.sensitive_mode,
            cfg.guard_mode,
            cfg.tunnel.mode.as_str(),
        )
    };

    let quic_bind = format_host_port(&bind, quic_port);
    let quic_handle = match quic_bind.parse::<SocketAddr>() {
        Ok(qaddr) => match ensure_node_identity(&default_config_dir()) {
            Ok(identity) => match start_quic_listener(qaddr, &identity, "local".to_string()) {
                Ok(h) => {
                    tracing::info!("QUIC mesh:         udp://{} (0-RTT)", h.local_addr);
                    Some(h)
                }
                Err(err) => {
                    tracing::warn!("QUIC mesh listener skipped on udp://{qaddr}: {err}");
                    None
                }
            },
            Err(err) => {
                tracing::warn!("mesh TLS identity skipped: {err}");
                None
            }
        },
        Err(err) => {
            tracing::warn!("invalid QUIC bind address (port {quic_port}): {err}");
            None
        }
    };

    state.tunnel.start();

    let upd_state = Arc::clone(&state);
    tokio::spawn(async move {
        let _ = upd_state.updater.check(false).await;
    });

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

    let (stop_tx, mut rx_mcp) = tokio::sync::watch::channel(false);
    let mut rx_admin = stop_tx.subscribe();
    let rx_metrics = stop_tx.subscribe();
    let rx_notify = stop_tx.subscribe();

    let metrics_task = spawn_metrics_sampler(Arc::clone(&state), rx_metrics);
    let gpu_task = state.gpu.spawn_updater(stop_tx.subscribe());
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

    while !*shutdown_rx.borrow() {
        if shutdown_rx.changed().await.is_err() {
            break;
        }
    }
    let _ = stop_tx.send(true);
    if let Some(qh) = quic_handle {
        qh.abort();
    }
    state.tunnel.shutdown();
    state.tasks.cancel_all().await;
    state.shells.kill_all().await;
    state.pty.kill_all();

    let (mcp_res, admin_res) = tokio::join!(mcp_task, admin_task);
    let _ = metrics_task.await;
    let _ = gpu_task.await;
    let _ = notify_task.await;
    mcp_res.context("MCP server task panicked")??;
    admin_res.context("Admin server task panicked")??;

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
    let state = build_engine_state(cfg, cfg_path, auth, undo).await?;

    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    tokio::spawn(async move {
        shutdown_signal().await;
        let _ = shutdown_tx.send(true);
    });

    serve_engine(state, mcp_addr, admin_addr, shutdown_rx).await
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

pub(crate) fn format_host_port(host: &str, port: u16) -> String {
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

async fn cmd_fleet(cfg_path: &Path, action: FleetCmd) -> Result<()> {
    let cfg = load_config(cfg_path)?;
    match action {
        FleetCmd::Init => {
            let id = ensure_node_identity(&default_config_dir())?;
            println!(
                "mesh TLS identity ready (sha256: {})",
                &id.fingerprint_sha256[..16]
            );
            println!("QUIC listener port: udp://{}", cfg.quic_port);
            println!(
                "Issue a join token via POST http://127.0.0.1:{}/api/fleet/token",
                cfg.admin_port
            );
            Ok(())
        }
        FleetCmd::List => {
            let admin_target = format!("127.0.0.1:{}", cfg.admin_port);
            let snap = fetch_json_path(&admin_target, "/api/fleet").await?;
            println!("{}", serde_json::to_string_pretty(&snap)?);
            Ok(())
        }
    }
}

async fn cmd_join(cfg_path: &Path, hub_addr: &str, name: &str, token: &str) -> Result<()> {
    let cfg = load_config(cfg_path).unwrap_or_default();
    let id = ensure_node_identity(&default_config_dir())?;
    let base = hub_addr.trim_end_matches('/');
    let url = if base.starts_with("http://") || base.starts_with("https://") {
        format!("{base}/api/fleet/join")
    } else {
        format!("http://{base}/api/fleet/join")
    };
    let client = reqwest::Client::new();
    let resp = client
        .post(&url)
        .json(&serde_json::json!({
            "name": name,
            "addr": format!("127.0.0.1:{}", cfg.mcp_port),
            "token": token,
            "transport": "quic",
            "cert_fingerprint": id.fingerprint_sha256,
            "os": std::env::consts::OS,
            "version": env!("CARGO_PKG_VERSION"),
        }))
        .send()
        .await
        .with_context(|| format!("connect to hub {url}"))?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        bail!("hub rejected join ({status}): {text}");
    }
    println!("joined fleet mesh as @{name}: {text}");
    Ok(())
}

async fn cmd_plugin(action: PluginCmd) -> Result<()> {
    let mgr = PluginManager::new(default_config_dir().join("plugins"))?;
    let _ = mgr.reload().await?;
    match action {
        PluginCmd::List => {
            let plugins = mgr.list().await;
            if plugins.is_empty() {
                println!(
                    "no WASM plugins installed in {}",
                    mgr.plugins_dir().display()
                );
                return Ok(());
            }
            for p in plugins {
                let state = if p.enabled { "enabled" } else { "disabled" };
                println!(
                    "{}  {}  [{}]  fuel={}  mem={}KiB  {}B",
                    p.name,
                    p.tool_name,
                    state,
                    p.fuel_limit,
                    p.max_memory_bytes / 1024,
                    p.wasm_size_bytes
                );
            }
        }
        PluginCmd::Add { wasm, manifest } => {
            let info = mgr.install(&wasm, &manifest).await?;
            println!("installed plugin {} -> tool {}", info.name, info.tool_name);
        }
        PluginCmd::Toggle { name } => match mgr.toggle(&name).await? {
            Some(info) => println!(
                "plugin {} is now {}",
                info.name,
                if info.enabled { "enabled" } else { "disabled" }
            ),
            None => bail!("plugin '{name}' not found"),
        },
        PluginCmd::Remove { name } => {
            if mgr.remove(&name).await? {
                println!("removed plugin '{name}'");
            } else {
                bail!("plugin '{name}' not found");
            }
        }
    }
    Ok(())
}

fn cmd_trace(action: TraceCmd) -> Result<()> {
    let recorder = TraceRecorder::new(default_config_dir().join("traces"));
    match action {
        TraceCmd::List => {
            let traces = recorder.list_traces()?;
            if traces.is_empty() {
                println!("no traces recorded yet in {}", recorder.dir().display());
                return Ok(());
            }
            for t in traces {
                println!(
                    "{}  spans={}  total={}us  avg={}us  hits={}  errs={}",
                    t.session_id, t.span_count, t.total_us, t.avg_us, t.cache_hits, t.error_count
                );
            }
        }
    }
    Ok(())
}

async fn cmd_replay(
    cfg_path: &Path,
    trace_id: &str,
    dry_run: bool,
    slug: Option<&str>,
) -> Result<()> {
    let recorder = TraceRecorder::new(default_config_dir().join("traces"));
    let spans = recorder.load_trace(trace_id)?;
    if spans.is_empty() {
        bail!("trace '{trace_id}' not found or empty");
    }
    let cfg = load_config(cfg_path).unwrap_or_default();
    let report = replay_trace(trace_id, &spans, dry_run, slug, move |route, tool, args| {
        let cfg = cfg.clone();
        async move {
            let clean_slug = route
                .as_deref()
                .map(|r| r.strip_prefix("d/").unwrap_or(r))
                .unwrap_or("global");
            let ctx = if let Some(rc) = cfg.routes.get(clean_slug) {
                wire_tools::ToolContext::basic(
                    wire_core::AccessScope::Jailed {
                        slug: clean_slug.to_string(),
                        root: rc.path.clone(),
                    },
                    rc.sensitive_mode.unwrap_or(cfg.sensitive_mode),
                    rc.read_only,
                )
            } else {
                wire_tools::ToolContext::basic(
                    wire_core::AccessScope::Global {
                        root: cfg.default_root,
                        allow_all_partitions: cfg.allow_all_partitions,
                    },
                    cfg.sensitive_mode,
                    false,
                )
            };
            wire_tools::call_tool_detailed(&ctx, &tool, &args)
                .await
                .map(|_| ())
                .map_err(|e| e.to_string())
        }
    })
    .await;
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}
