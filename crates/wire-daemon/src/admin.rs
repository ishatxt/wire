use crate::fuzzy_edit::{execute_batch_edit, BatchEditEnv, EditError, EditHunk};
use crate::metrics::{MAX_METRICS_BUCKETS, METRICS_SAMPLE_INTERVAL_SECS};
use crate::pty_manager::{check_blocked_command, DEFAULT_OUTPUT_LINES, WS_SNAPSHOT_LINES};
use crate::state::AppState;
use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        Path, Query, State,
    },
    http::{header, HeaderMap, StatusCode},
    response::{
        sse::{Event, KeepAlive, Sse},
        Html, IntoResponse, Response,
    },
    routing::{delete, get, patch, post},
    Json, Router,
};
use futures_util::StreamExt as FuturesStreamExt;
use serde::Deserialize;
use serde_json::{json, Value};
use std::convert::Infallible;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::Stream;
use tower_http::compression::predicate::Predicate;
use tower_http::compression::CompressionLayer;
use wire_auth::{SECRET_CF_TOKEN, SECRET_NGROK_TOKEN, SECRET_WEBHOOK_URL};
use wire_core::{
    is_valid_slug, mask_webhook_url, save_config, validate_webhook_url, AccessScope, GuardMode,
    RouteConfig, SensitiveMode, TunnelConfig, TunnelMode, WireEvent,
};
use wire_mesh::FleetTransport;
use wire_sandbox::detect_capabilities;
use wire_tools::{call_tool_detailed, ToolContext};
use wire_trace::replay_trace;

const DASHBOARD_HTML: &str = include_str!("../assets/dashboard.html");

#[derive(Clone, Copy)]
struct SkipSsePredicate;

impl Predicate for SkipSsePredicate {
    fn should_compress<B>(&self, response: &axum::http::Response<B>) -> bool {
        let ct = response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        !ct.starts_with("text/event-stream")
    }
}

pub fn build_admin_router(state: Arc<AppState>) -> Router {
    let compression = CompressionLayer::new()
        .gzip(true)
        .deflate(true)
        .compress_when(SkipSsePredicate);

    Router::new()
        .route("/", get(dashboard_handler))
        .route("/api/stats", get(stats_handler))
        .route("/api/metrics/history", get(metrics_history_handler))
        .route("/api/system", get(system_handler))
        .route("/api/tasks", get(tasks_list_handler))
        .route("/api/tasks/{id}/cancel", post(tasks_cancel_handler))
        .route(
            "/api/tunnel",
            get(tunnel_get_handler).post(tunnel_set_handler),
        )
        .route(
            "/api/notify",
            get(notify_get_handler).post(notify_set_handler),
        )
        .route("/api/notify/test", post(notify_test_handler))
        .route("/api/events", get(events_sse_handler))
        .route("/api/events/recent", get(events_recent_handler))
        .route(
            "/api/routes",
            get(routes_list_handler).post(routes_add_handler),
        )
        .route(
            "/api/routes/{slug}",
            patch(routes_update_handler).delete(routes_delete_handler),
        )
        .route(
            "/api/keys",
            get(keys_list_handler).post(keys_create_handler),
        )
        .route("/api/keys/{id}", delete(keys_revoke_handler))
        .route("/api/undo", get(undo_list_handler))
        .route("/api/undo/{id}/restore", post(undo_restore_handler))
        .route("/api/approvals", get(approvals_list_handler))
        .route(
            "/api/approvals/{id}/approve",
            post(approvals_approve_handler),
        )
        .route("/api/approvals/{id}/deny", post(approvals_deny_handler))
        .route("/api/mode", post(mode_handler))
        .route("/api/panic", post(panic_handler))
        .route("/api/pick-folder", post(pick_folder_handler))
        .route("/api/index/stats", get(index_stats_handler))
        .route("/api/ws/shell/{slug}", get(ws_shell_handler))
        .route("/api/pty/start", post(pty_start_handler))
        .route("/api/pty/list", get(pty_list_handler))
        .route("/api/pty/{id}/input", post(pty_input_handler))
        .route("/api/pty/{id}/output", get(pty_output_handler))
        .route("/api/pty/{id}/ws", get(pty_ws_handler))
        .route("/api/pty/{id}", delete(pty_kill_handler))
        .route("/api/files/edit-batch", post(files_edit_batch_handler))
        .route("/api/fleet", get(fleet_list_handler))
        .route("/api/fleet/token", post(fleet_token_handler))
        .route("/api/fleet/join", post(fleet_join_handler))
        .route("/api/fleet/{node_id}", delete(fleet_delete_handler))
        .route("/api/plugins", get(plugins_list_handler))
        .route("/api/plugins/reload", post(plugins_reload_handler))
        .route("/api/plugins/{name}/toggle", post(plugins_toggle_handler))
        .route("/api/plugins/{name}", delete(plugins_delete_handler))
        .route("/api/traces", get(traces_list_handler))
        .route("/api/traces/{id}", get(traces_get_handler))
        .route("/api/traces/{id}/replay", post(traces_replay_handler))
        .route(
            "/api/settings/autostart",
            get(autostart_get_handler).post(autostart_set_handler),
        )
        .route("/api/update/status", get(update_status_handler))
        .route("/api/update/apply", post(update_apply_handler))
        .route("/api/diagnostics", get(diagnostics_get_handler))
        .layer(compression)
        .with_state(state)
}

/// Guard state-mutating loopback admin endpoints against cross-origin browser requests.
fn check_same_origin(headers: &HeaderMap, admin_port: u16) -> Option<Response> {
    let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) else {
        // Non-browser local clients (curl, CLI) omit Origin.
        return None;
    };
    let ok_127 = format!("http://127.0.0.1:{admin_port}");
    let ok_local = format!("http://localhost:{admin_port}");
    if origin == ok_127 || origin == ok_local {
        None
    } else {
        Some(
            (
                StatusCode::FORBIDDEN,
                Json(json!({ "error": "cross-origin admin request rejected" })),
            )
                .into_response(),
        )
    }
}

async fn dashboard_handler() -> impl IntoResponse {
    ([(header::CACHE_CONTROL, "no-store")], Html(DASHBOARD_HTML))
}

async fn stats_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let cfg = state.config.read().await;
    let guard_mode = state.guard.mode().await;
    let pending_count = state.guard.list_pending().len();
    let running_tasks = state.tasks.running_count().await;
    let tunnel = state.tunnel.status().await;
    let process_ram_mb = state.system.process_ram_mb();
    let tunnel_state = tunnel.state.as_str().to_string();
    let public_url = tunnel.public_url.clone();
    let active_shells = state.shells.active_count();
    let index_stats = state.index.stats();
    let delta_stats = state.delta.stats();
    let fleet_snap = state.fleet.snapshot().await;
    let sandbox_caps = detect_capabilities();
    let gpu = state.gpu.snapshot();
    Json(json!({
        "name": "wire",
        "version": env!("CARGO_PKG_VERSION"),
        "uptime_secs": state.started_at.elapsed().as_secs(),
        "bind": cfg.bind,
        "mcp_port": cfg.mcp_port,
        "admin_port": cfg.admin_port,
        "quic_port": cfg.quic_port,
        "routes_count": cfg.routes.len(),
        "keys_count": state.auth.active_key_count(),
        "snapshots_count": state.undo.count_snapshots(),
        "pending_approvals": pending_count,
        "running_tasks": running_tasks,
        "active_shells": active_shells,
        "warm_shells_active": active_shells,
        "total_requests": state.events.total_requests(),
        "error_count": state.events.total_errors(),
        "avg_latency_ms": state.events.avg_latency_ms(),
        "process_ram_mb": process_ram_mb,
        "gpu_percent": gpu.gpu_percent,
        "gpu_name": gpu.gpu_name,
        "gpu_temp_c": gpu.gpu_temp_c,
        "sensitive_mode": cfg.sensitive_mode,
        "guard_mode": guard_mode,
        "panic": state.auth.is_panic(),
        "tunnel_state": tunnel_state,
        "public_url": public_url,
        "tunnel": tunnel,
        "index": index_stats,
        "delta": delta_stats,
        "fleet": {
            "online_count": fleet_snap.online_count,
            "total_count": fleet_snap.total_count,
        },
        "sandbox": sandbox_caps,
    }))
}

#[derive(Deserialize, Default)]
struct HistoryQuery {
    #[serde(default)]
    limit: Option<usize>,
}

async fn metrics_history_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<HistoryQuery>,
) -> impl IntoResponse {
    let mut buckets = state.metrics.snapshot();
    if let Some(limit) = query.limit {
        let keep = limit.min(MAX_METRICS_BUCKETS);
        if keep < buckets.len() {
            let drop_n = buckets.len() - keep;
            buckets.drain(0..drop_n);
        }
    }
    Json(json!({
        "buckets": buckets,
        "interval_secs": METRICS_SAMPLE_INTERVAL_SECS,
        "max_buckets": MAX_METRICS_BUCKETS,
    }))
}

async fn system_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let snap = state.system.snapshot(state.shells.active_count());
    Json(snap)
}

async fn tasks_list_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let tasks = state.tasks.list_tasks().await;
    Json(json!({ "tasks": tasks }))
}

async fn tasks_cancel_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let admin_port = state.config.read().await.admin_port;
    if let Some(resp) = check_same_origin(&headers, admin_port) {
        return resp;
    }

    match state.tasks.cancel(&id).await {
        Ok(status) => Json(json!({ "id": id, "status": status })).into_response(),
        Err(err) => (StatusCode::NOT_FOUND, Json(json!({ "error": err }))).into_response(),
    }
}

async fn tunnel_get_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    Json(state.tunnel.status().await)
}

async fn notify_get_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let cfg = state.config.read().await;
    let url = state.auth.get_secret(SECRET_WEBHOOK_URL);
    Json(json!({
        "configured": url.is_some(),
        "webhook_masked": url.as_deref().map(mask_webhook_url),
        "notify_on_approval": cfg.notify.notify_on_approval,
        "notify_on_panic": cfg.notify.notify_on_panic,
        "desktop_notifications": cfg.notify.desktop_notifications,
    }))
}

#[derive(Deserialize)]
struct SetNotifyReq {
    #[serde(default)]
    webhook_url: Option<String>,
    #[serde(default)]
    clear_webhook: bool,
    #[serde(default)]
    notify_on_approval: Option<bool>,
    #[serde(default)]
    notify_on_panic: Option<bool>,
    #[serde(default)]
    desktop_notifications: Option<bool>,
}

async fn notify_set_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<SetNotifyReq>,
) -> Response {
    let admin_port = state.config.read().await.admin_port;
    if let Some(resp) = check_same_origin(&headers, admin_port) {
        return resp;
    }

    if req.clear_webhook {
        if let Err(err) = state.auth.delete_secret(SECRET_WEBHOOK_URL) {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": err.to_string() })),
            )
                .into_response();
        }
    } else if let Some(raw) = req.webhook_url.as_deref().map(str::trim) {
        if !raw.is_empty() {
            match validate_webhook_url(raw) {
                Ok(valid) => {
                    if let Err(err) = state.auth.set_secret(SECRET_WEBHOOK_URL, &valid) {
                        return (
                            StatusCode::INTERNAL_SERVER_ERROR,
                            Json(json!({ "error": err.to_string() })),
                        )
                            .into_response();
                    }
                }
                Err(err) => {
                    return (StatusCode::BAD_REQUEST, Json(json!({ "error": err })))
                        .into_response();
                }
            }
        }
    }

    let (notify_on_approval, notify_on_panic, desktop_notifications) = {
        let mut cfg = state.config.write().await;
        if let Some(v) = req.notify_on_approval {
            cfg.notify.notify_on_approval = v;
        }
        if let Some(v) = req.notify_on_panic {
            cfg.notify.notify_on_panic = v;
        }
        if let Some(v) = req.desktop_notifications {
            cfg.notify.desktop_notifications = v;
        }
        let _ = save_config(&state.config_path, &cfg);
        (
            cfg.notify.notify_on_approval,
            cfg.notify.notify_on_panic,
            cfg.notify.desktop_notifications,
        )
    };

    let url = state.auth.get_secret(SECRET_WEBHOOK_URL);
    Json(json!({
        "configured": url.is_some(),
        "webhook_masked": url.as_deref().map(mask_webhook_url),
        "notify_on_approval": notify_on_approval,
        "notify_on_panic": notify_on_panic,
        "desktop_notifications": desktop_notifications,
    }))
    .into_response()
}

#[derive(Deserialize, Default)]
struct TestNotifyReq {
    #[serde(default)]
    webhook_url: Option<String>,
}

async fn notify_test_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: Option<Json<TestNotifyReq>>,
) -> Response {
    let admin_port = state.config.read().await.admin_port;
    if let Some(resp) = check_same_origin(&headers, admin_port) {
        return resp;
    }

    let override_url = body
        .and_then(|Json(b)| b.webhook_url)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let Some(target_url) = override_url.or_else(|| state.auth.get_secret(SECRET_WEBHOOK_URL))
    else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "no webhook URL configured yet" })),
        )
            .into_response();
    };

    match state.notifier.send_test(&target_url).await {
        Ok(kind) => Json(json!({ "ok": true, "provider": kind })).into_response(),
        Err(err) => (StatusCode::BAD_GATEWAY, Json(json!({ "error": err }))).into_response(),
    }
}

#[derive(Deserialize)]
struct SetTunnelReq {
    mode: TunnelMode,
    #[serde(default)]
    domain: Option<String>,
    #[serde(default)]
    token: Option<String>,
}

async fn tunnel_set_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<SetTunnelReq>,
) -> Response {
    let admin_port = state.config.read().await.admin_port;
    if let Some(resp) = check_same_origin(&headers, admin_port) {
        return resp;
    }

    if let Some(raw_token) = req.token.as_deref() {
        let trimmed = raw_token.trim();
        if !trimmed.is_empty() {
            let secret_name = match req.mode {
                TunnelMode::CloudflareNamed => Some(SECRET_CF_TOKEN),
                TunnelMode::Ngrok => Some(SECRET_NGROK_TOKEN),
                _ => None,
            };
            if let Some(name) = secret_name {
                if let Err(err) = state.auth.set_secret(name, trimmed) {
                    return (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        Json(json!({ "error": format!("failed to store tunnel token: {err}") })),
                    )
                        .into_response();
                }
            }
        }
    }

    let cleaned_domain = req
        .domain
        .map(|d| d.trim().to_string())
        .filter(|d| !d.is_empty());
    let next_cfg = TunnelConfig {
        mode: req.mode,
        domain: cleaned_domain,
    };

    {
        let mut cfg = state.config.write().await;
        cfg.tunnel = next_cfg.clone();
        if let Err(err) = save_config(&state.config_path, &cfg) {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": format!("failed to save config: {err}") })),
            )
                .into_response();
        }
    }

    state.tunnel.reconfigure(next_cfg);
    // Give supervisor a brief moment to emit initial state transition for snappy UI feedback.
    tokio::time::sleep(Duration::from_millis(80)).await;
    Json(state.tunnel.status().await).into_response()
}

async fn events_recent_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    Json(json!({ "events": state.events.recent_events() }))
}

async fn events_sse_handler(
    State(state): State<Arc<AppState>>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let rx = state.events.subscribe();
    let stream = tokio_stream::StreamExt::filter_map(BroadcastStream::new(rx), |res| match res {
        Ok(ev) => {
            let event_name = ev.event_name();
            serde_json::to_string(&ev)
                .ok()
                .map(|data| Ok(Event::default().event(event_name).data(data)))
        }
        Err(_) => None,
    });

    Sse::new(stream).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .text("keepalive"),
    )
}

async fn routes_list_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let cfg = state.config.read().await;
    let routes: Vec<Value> = cfg
        .routes
        .iter()
        .map(|(slug, r)| {
            json!({
                "slug": slug,
                "path": r.path,
                "read_only": r.read_only,
                "sandbox": r.sandbox,
                "sensitive_mode": r.sensitive_mode.unwrap_or(cfg.sensitive_mode),
                "description": r.description,
                "endpoint": format!("/mcp/d/{slug}"),
            })
        })
        .collect();
    Json(json!({ "routes": routes }))
}

#[derive(Deserialize)]
struct AddRouteReq {
    slug: String,
    path: String,
    #[serde(default)]
    read_only: bool,
    #[serde(default = "default_sandbox_true")]
    sandbox: bool,
    #[serde(default)]
    sensitive_mode: Option<SensitiveMode>,
    #[serde(default)]
    description: Option<String>,
}

fn default_sandbox_true() -> bool {
    true
}

async fn routes_add_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<AddRouteReq>,
) -> Response {
    let admin_port = state.config.read().await.admin_port;
    if let Some(resp) = check_same_origin(&headers, admin_port) {
        return resp;
    }

    let slug = req.slug.trim().to_string();
    if !is_valid_slug(&slug) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid slug; use 1..=64 ASCII letters, digits, '-' or '_'" })),
        )
            .into_response();
    }

    let raw_path = PathBuf::from(req.path.trim());
    if !raw_path.exists() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": format!("directory does not exist: {}", raw_path.display()) })),
        )
            .into_response();
    }
    let canonical = match fs::canonicalize(&raw_path) {
        Ok(p) if p.is_dir() => p,
        Ok(p) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": format!("path is not a directory: {}", p.display()) })),
            )
                .into_response();
        }
        Err(err) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": format!("failed to canonicalize path: {err}") })),
            )
                .into_response();
        }
    };

    let route = RouteConfig {
        path: canonical.clone(),
        read_only: req.read_only,
        sandbox: req.sandbox,
        sensitive_mode: req.sensitive_mode,
        description: req.description.filter(|s| !s.trim().is_empty()),
    };

    let mut cfg = state.config.write().await;
    cfg.routes.insert(slug.clone(), route.clone());
    if let Err(err) = save_config(&state.config_path, &cfg) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("failed to save config: {err}") })),
        )
            .into_response();
    }
    state.index.watch_repo(
        slug.clone(),
        canonical.clone(),
        route.sensitive_mode.unwrap_or(cfg.sensitive_mode),
    );

    (
        StatusCode::CREATED,
        Json(json!({
            "slug": slug,
            "path": canonical,
            "read_only": route.read_only,
            "sandbox": route.sandbox,
            "sensitive_mode": route.sensitive_mode.unwrap_or(cfg.sensitive_mode),
            "description": route.description,
            "endpoint": format!("/mcp/d/{slug}"),
        })),
    )
        .into_response()
}

#[derive(Deserialize)]
struct UpdateRouteReq {
    read_only: Option<bool>,
    sandbox: Option<bool>,
    sensitive_mode: Option<SensitiveMode>,
}

async fn routes_update_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(slug): Path<String>,
    Json(req): Json<UpdateRouteReq>,
) -> Response {
    let admin_port = state.config.read().await.admin_port;
    if let Some(resp) = check_same_origin(&headers, admin_port) {
        return resp;
    }

    let mut cfg = state.config.write().await;
    let fallback_mode = cfg.sensitive_mode;
    let Some(route) = cfg.routes.get_mut(&slug) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("route '{slug}' not found") })),
        )
            .into_response();
    };
    if let Some(ro) = req.read_only {
        route.read_only = ro;
    }
    if let Some(sb) = req.sandbox {
        route.sandbox = sb;
    }
    if let Some(mode) = req.sensitive_mode {
        route.sensitive_mode = Some(mode);
    }
    let updated = route.clone();

    if let Err(err) = save_config(&state.config_path, &cfg) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("failed to save config: {err}") })),
        )
            .into_response();
    }

    Json(json!({
        "slug": slug,
        "path": updated.path,
        "read_only": updated.read_only,
        "sandbox": updated.sandbox,
        "sensitive_mode": updated.sensitive_mode.unwrap_or(fallback_mode),
        "description": updated.description,
        "endpoint": format!("/mcp/d/{slug}"),
    }))
    .into_response()
}

async fn routes_delete_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(slug): Path<String>,
) -> Response {
    let admin_port = state.config.read().await.admin_port;
    if let Some(resp) = check_same_origin(&headers, admin_port) {
        return resp;
    }

    let mut cfg = state.config.write().await;
    if cfg.routes.remove(&slug).is_none() {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("route '{slug}' not found") })),
        )
            .into_response();
    }
    if let Err(err) = save_config(&state.config_path, &cfg) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("failed to save config: {err}") })),
        )
            .into_response();
    }
    state.index.unwatch_repo(&slug);

    Json(json!({ "removed": slug })).into_response()
}

async fn keys_list_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    Json(json!({ "keys": state.auth.list_keys() }))
}

#[derive(Deserialize)]
struct CreateKeyReq {
    label: String,
    #[serde(default = "default_scope")]
    scope: String,
    #[serde(default = "default_ttl")]
    ttl: String,
}

fn default_scope() -> String {
    "*".to_string()
}

fn default_ttl() -> String {
    "never".to_string()
}

async fn keys_create_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<CreateKeyReq>,
) -> Response {
    let admin_port = state.config.read().await.admin_port;
    if let Some(resp) = check_same_origin(&headers, admin_port) {
        return resp;
    }

    match state.auth.create_key(&req.label, &req.scope, &req.ttl) {
        Ok(created) => (StatusCode::CREATED, Json(created)).into_response(),
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

async fn keys_revoke_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let admin_port = state.config.read().await.admin_port;
    if let Some(resp) = check_same_origin(&headers, admin_port) {
        return resp;
    }

    match state.auth.revoke_key(&id) {
        Ok(record) => Json(json!({ "revoked": record })).into_response(),
        Err(err) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

async fn undo_list_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    match state.undo.list_snapshots() {
        Ok(snapshots) => (StatusCode::OK, Json(json!({ "snapshots": snapshots }))).into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

async fn undo_restore_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let admin_port = state.config.read().await.admin_port;
    if let Some(resp) = check_same_origin(&headers, admin_port) {
        return resp;
    }

    match state.undo.restore_snapshot(&id) {
        Ok(summary) => {
            state.events.publish(WireEvent::UndoRestored {
                snapshot_id: summary.id.clone(),
                path: summary.display_path.clone(),
            });
            Json(json!({ "restored": summary })).into_response()
        }
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

async fn approvals_list_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    Json(json!({ "approvals": state.guard.list_pending() }))
}

async fn approvals_approve_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let admin_port = state.config.read().await.admin_port;
    if let Some(resp) = check_same_origin(&headers, admin_port) {
        return resp;
    }

    if state.guard.resolve(&id, true) {
        Json(json!({ "id": id, "status": "approved" })).into_response()
    } else {
        (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "approval request not found or already resolved" })),
        )
            .into_response()
    }
}

async fn approvals_deny_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let admin_port = state.config.read().await.admin_port;
    if let Some(resp) = check_same_origin(&headers, admin_port) {
        return resp;
    }

    if state.guard.resolve(&id, false) {
        Json(json!({ "id": id, "status": "denied" })).into_response()
    } else {
        (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "approval request not found or already resolved" })),
        )
            .into_response()
    }
}

#[derive(Deserialize)]
struct ModeReq {
    guard_mode: Option<GuardMode>,
}

async fn mode_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: Option<Json<ModeReq>>,
) -> Response {
    let admin_port = state.config.read().await.admin_port;
    if let Some(resp) = check_same_origin(&headers, admin_port) {
        return resp;
    }

    let next = match body.and_then(|Json(b)| b.guard_mode) {
        Some(m) => m,
        None => match state.guard.mode().await {
            GuardMode::Turbo => GuardMode::Guarded,
            GuardMode::Guarded => GuardMode::Turbo,
        },
    };
    state.guard.set_mode(next).await;

    let mut cfg = state.config.write().await;
    cfg.guard_mode = next;
    let _ = save_config(&state.config_path, &cfg);

    Json(json!({ "guard_mode": next })).into_response()
}

#[derive(Deserialize)]
struct PanicReq {
    panic: Option<bool>,
}

async fn panic_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: Option<Json<PanicReq>>,
) -> Response {
    let admin_port = state.config.read().await.admin_port;
    if let Some(resp) = check_same_origin(&headers, admin_port) {
        return resp;
    }

    let next = match body.and_then(|Json(b)| b.panic) {
        Some(flag) => flag,
        None => !state.auth.is_panic(),
    };
    state.auth.set_panic(next);
    if next {
        state.guard.deny_all();
        state.tasks.cancel_all().await;
        state.shells.kill_all().await;
        let pty = Arc::clone(&state.pty);
        let _ = tokio::task::spawn_blocking(move || pty.kill_all()).await;
    }
    state
        .events
        .publish(WireEvent::PanicChanged { panic: next });
    Json(json!({ "panic": next })).into_response()
}

/// Open a native OS folder picker dialog.
///
/// Inside the desktop WebView shell, the request is dispatched to the main UI thread
/// (required for GTK3 thread safety on Linux X11/Wayland). In standalone daemon mode,
/// falls back to `spawn_blocking` when a graphical session is detected.
async fn pick_folder_handler(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let admin_port = state.config.read().await.admin_port;
    if let Some(resp) = check_same_origin(&headers, admin_port) {
        return resp;
    }

    if let Some(picker) = state.folder_picker() {
        let (tx, rx) = tokio::sync::oneshot::channel();
        picker(tx);
        return match rx.await {
            Ok(path) => Json(json!({ "path": path })).into_response(),
            Err(_) => Json(json!({ "path": Value::Null, "unavailable": true })).into_response(),
        };
    }

    #[cfg(target_os = "linux")]
    let has_display =
        std::env::var_os("DISPLAY").is_some() || std::env::var_os("WAYLAND_DISPLAY").is_some();
    #[cfg(not(target_os = "linux"))]
    let has_display = true;

    if !has_display {
        return Json(json!({ "path": Value::Null, "unavailable": true })).into_response();
    }

    let picked = tokio::task::spawn_blocking(|| {
        rfd::FileDialog::new()
            .set_title("Select Project Folder for wire")
            .pick_folder()
            .map(|p| p.to_string_lossy().into_owned())
    })
    .await;

    match picked {
        Ok(path) => Json(json!({ "path": path })).into_response(),
        Err(_) => Json(json!({ "path": Value::Null, "unavailable": true })).into_response(),
    }
}

// ---------------------------------------------------------------------------
// v2.0 Admin Handlers: Index, Live Terminal WS, Fleet Mesh, WASM, Traces
// ---------------------------------------------------------------------------

async fn index_stats_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    Json(json!({
        "index": state.index.stats(),
        "delta": state.delta.stats(),
        "sandbox": detect_capabilities(),
    }))
}

async fn ws_shell_handler(
    ws: WebSocketUpgrade,
    State(state): State<Arc<AppState>>,
    Path(slug): Path<String>,
) -> Response {
    ws.on_upgrade(move |socket| handle_ws_shell(socket, state, slug))
}

async fn handle_ws_shell(mut socket: WebSocket, state: Arc<AppState>, slug: String) {
    let key = if slug == "global" {
        "global".to_string()
    } else {
        format!("d/{slug}")
    };
    let (cwd, mode, sandbox) = {
        let cfg = state.config.read().await;
        if let Some(route) = cfg.routes.get(&slug) {
            (
                route.path.clone(),
                route.sensitive_mode.unwrap_or(cfg.sensitive_mode),
                route.sandbox,
            )
        } else {
            (cfg.default_root.clone(), cfg.sensitive_mode, true)
        }
    };

    let init_msg = json!({
        "type": "state",
        "slug": slug,
        "takeover": state.shells.is_takeover(&key),
    });
    let _ = socket
        .send(Message::Text(init_msg.to_string().into()))
        .await;

    let mut rx = state.shells.subscribe_output(&key);
    loop {
        tokio::select! {
            out = rx.recv() => {
                match out {
                    Ok(line) => {
                        let frame = json!({ "type": "output", "line": line }).to_string();
                        if socket.send(Message::Text(frame.into())).await.is_err() {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                }
            }
            incoming = FuturesStreamExt::next(&mut socket) => {
                let Some(Ok(msg)) = incoming else { break };
                let text = match msg {
                    Message::Text(t) => t.to_string(),
                    Message::Close(_) => break,
                    _ => continue,
                };
                if let Ok(val) = serde_json::from_str::<Value>(&text) {
                    match val.get("type").and_then(Value::as_str) {
                        Some("takeover") => {
                            let active = val.get("active").and_then(Value::as_bool).unwrap_or(false);
                            state.shells.set_takeover(&key, active);
                            state.events.publish(WireEvent::ShellTakeover {
                                slug: slug.clone(),
                                active,
                            });
                            let reply = json!({ "type": "state", "slug": slug, "takeover": active });
                            let _ = socket.send(Message::Text(reply.to_string().into())).await;
                        }
                        Some("stdin") => {
                            if let Some(line) = val.get("line").and_then(Value::as_str) {
                                if !line.trim().is_empty() {
                                    let _ = state.shells.inject_stdin(&key, &cwd, line, mode, sandbox).await;
                                }
                            }
                        }
                        _ => {}
                    }
                } else if !text.trim().is_empty() {
                    let _ = state.shells.inject_stdin(&key, &cwd, &text, mode, sandbox).await;
                }
            }
        }
    }
}

async fn fleet_list_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    Json(state.fleet.snapshot().await)
}

async fn fleet_token_handler(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let admin_port = state.config.read().await.admin_port;
    if let Some(resp) = check_same_origin(&headers, admin_port) {
        return resp;
    }
    let cfg = state.config.read().await;
    let tok = state.fleet.issue_token(600).await;
    let hub = format!("{}:{}", cfg.bind, cfg.quic_port);
    let cmd = format!("wire join {hub} --name <device> --token {}", tok.token);
    Json(json!({
        "token": tok.token,
        "expires_at": tok.expires_at,
        "join_command": cmd,
    }))
    .into_response()
}

#[derive(Deserialize)]
struct FleetJoinReq {
    name: String,
    addr: String,
    token: String,
    #[serde(default)]
    transport: Option<FleetTransport>,
    #[serde(default)]
    cert_fingerprint: Option<String>,
    #[serde(default)]
    os: Option<String>,
    #[serde(default)]
    version: Option<String>,
}

async fn fleet_join_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<FleetJoinReq>,
) -> Response {
    if !state.fleet.consume_token(&req.token).await {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "invalid or expired join token" })),
        )
            .into_response();
    }
    let node = state
        .fleet
        .upsert_node(
            req.name,
            req.addr,
            req.transport.unwrap_or(FleetTransport::Quic),
            req.cert_fingerprint,
            req.os.unwrap_or_else(|| "unknown".to_string()),
            req.version.unwrap_or_else(|| "2.0.0".to_string()),
        )
        .await;
    let snap = state.fleet.snapshot().await;
    state.events.publish(WireEvent::FleetUpdated {
        online_count: snap.online_count,
        total_count: snap.total_count,
    });
    (StatusCode::CREATED, Json(node)).into_response()
}

async fn fleet_delete_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(node_id): Path<String>,
) -> Response {
    let admin_port = state.config.read().await.admin_port;
    if let Some(resp) = check_same_origin(&headers, admin_port) {
        return resp;
    }
    if state.fleet.remove_node(&node_id).await {
        let snap = state.fleet.snapshot().await;
        state.events.publish(WireEvent::FleetUpdated {
            online_count: snap.online_count,
            total_count: snap.total_count,
        });
        Json(json!({ "removed": node_id })).into_response()
    } else {
        (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("node '{node_id}' not found or protected") })),
        )
            .into_response()
    }
}

async fn plugins_list_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let plugins = state.plugins.list().await;
    Json(json!({ "plugins": plugins }))
}

async fn plugins_reload_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Response {
    let admin_port = state.config.read().await.admin_port;
    if let Some(resp) = check_same_origin(&headers, admin_port) {
        return resp;
    }
    match state.plugins.reload().await {
        Ok(count) => {
            state.invalidate_tools_cache().await;
            Json(json!({ "reloaded": count, "plugins": state.plugins.list().await }))
                .into_response()
        }
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

async fn plugins_toggle_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Response {
    let admin_port = state.config.read().await.admin_port;
    if let Some(resp) = check_same_origin(&headers, admin_port) {
        return resp;
    }
    match state.plugins.toggle(&name).await {
        Ok(Some(info)) => {
            state.invalidate_tools_cache().await;
            Json(info).into_response()
        }
        Ok(None) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("plugin '{name}' not found") })),
        )
            .into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

async fn plugins_delete_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Response {
    let admin_port = state.config.read().await.admin_port;
    if let Some(resp) = check_same_origin(&headers, admin_port) {
        return resp;
    }
    match state.plugins.remove(&name).await {
        Ok(true) => {
            state.invalidate_tools_cache().await;
            Json(json!({ "removed": name })).into_response()
        }
        Ok(false) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("plugin '{name}' not found") })),
        )
            .into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

async fn traces_list_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    match state.tracer.list_traces() {
        Ok(traces) => Json(json!({ "traces": traces })).into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

async fn traces_get_handler(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Response {
    match state.tracer.load_trace(&id) {
        Ok(spans) => Json(json!({ "session_id": id, "spans": spans })).into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Deserialize, Default)]
struct ReplayReq {
    #[serde(default)]
    dry_run: bool,
    #[serde(default)]
    slug: Option<String>,
}

async fn traces_replay_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Option<Json<ReplayReq>>,
) -> Response {
    let admin_port = state.config.read().await.admin_port;
    if let Some(resp) = check_same_origin(&headers, admin_port) {
        return resp;
    }
    let req = body.map(|Json(r)| r).unwrap_or_default();
    let spans = match state.tracer.load_trace(&id) {
        Ok(s) if !s.is_empty() => s,
        Ok(_) => {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": format!("trace '{id}' not found or empty") })),
            )
                .into_response();
        }
        Err(err) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": err.to_string() })),
            )
                .into_response();
        }
    };

    let state_clone = Arc::clone(&state);
    let report = replay_trace(
        &id,
        &spans,
        req.dry_run,
        req.slug.as_deref(),
        move |route, tool, args| {
            let st = Arc::clone(&state_clone);
            async move {
                let cfg = st.config.read().await.clone();
                let clean_slug = route
                    .as_deref()
                    .map(|r| r.strip_prefix("d/").unwrap_or(r))
                    .unwrap_or("global");
                let ctx = if let Some(rc) = cfg.routes.get(clean_slug) {
                    ToolContext {
                        scope: AccessScope::Jailed {
                            slug: clean_slug.to_string(),
                            root: rc.path.clone(),
                        },
                        sensitive_mode: rc.sensitive_mode.unwrap_or(cfg.sensitive_mode),
                        read_only: rc.read_only,
                        sandbox: rc.sandbox,
                        route_label: format!("d/{clean_slug}"),
                        undo: Some(Arc::clone(&st.undo)),
                        guard: Some(Arc::clone(&st.guard)),
                        shells: Some(Arc::clone(&st.shells)),
                        tasks: Some(Arc::clone(&st.tasks)),
                        system: Some(st.system.clone()),
                        index: Some(Arc::clone(&st.index)),
                        delta: Some(Arc::clone(&st.delta)),
                    }
                } else {
                    ToolContext {
                        scope: AccessScope::Global {
                            root: cfg.default_root,
                            allow_all_partitions: cfg.allow_all_partitions,
                        },
                        sensitive_mode: cfg.sensitive_mode,
                        read_only: false,
                        sandbox: true,
                        route_label: "global".to_string(),
                        undo: Some(Arc::clone(&st.undo)),
                        guard: Some(Arc::clone(&st.guard)),
                        shells: Some(Arc::clone(&st.shells)),
                        tasks: Some(Arc::clone(&st.tasks)),
                        system: Some(st.system.clone()),
                        index: Some(Arc::clone(&st.index)),
                        delta: Some(Arc::clone(&st.delta)),
                    }
                };
                call_tool_detailed(&ctx, &tool, &args)
                    .await
                    .map(|_| ())
                    .map_err(|e| e.to_string())
            }
        },
    )
    .await;

    Json(report).into_response()
}

// ---------------------------------------------------------------------------
// v3.1 Admin Handlers: Autostart, Auto-Updater, Redacted Diagnostics
// ---------------------------------------------------------------------------

async fn autostart_get_handler() -> impl IntoResponse {
    Json(crate::autostart::get_autostart_status())
}

#[derive(Deserialize)]
struct SetAutostartReq {
    enabled: bool,
}

async fn autostart_set_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<SetAutostartReq>,
) -> Response {
    let admin_port = state.config.read().await.admin_port;
    if let Some(resp) = check_same_origin(&headers, admin_port) {
        return resp;
    }

    match crate::autostart::set_autostart_enabled(req.enabled) {
        Ok(status) => Json(status).into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Deserialize, Default)]
struct UpdateQuery {
    #[serde(default)]
    refresh: Option<String>,
}

async fn update_status_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<UpdateQuery>,
) -> impl IntoResponse {
    let force = matches!(
        query.refresh.as_deref(),
        Some("1") | Some("true") | Some("yes")
    );
    Json(state.updater.check(force).await)
}

async fn update_apply_handler(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let admin_port = state.config.read().await.admin_port;
    if let Some(resp) = check_same_origin(&headers, admin_port) {
        return resp;
    }

    match state.updater.download_and_apply().await {
        Ok(result) => {
            let st = Arc::clone(&state);
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(600)).await;
                if !st.request_quit() {
                    std::process::exit(0);
                }
            });
            Json(result).into_response()
        }
        Err(err) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

async fn diagnostics_get_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let report = crate::diagnostics::build_diagnostics_report(&state).await;
    ([(header::CACHE_CONTROL, "no-store")], Json(report))
}

#[derive(Deserialize)]
struct PtyStartReq {
    command: String,
    cwd: Option<String>,
    route: Option<String>,
    cols: Option<u16>,
    rows: Option<u16>,
}

async fn pty_start_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<PtyStartReq>,
) -> Response {
    let cfg = state.config.read().await.clone();
    if let Some(resp) = check_same_origin(&headers, cfg.admin_port) {
        return resp;
    }
    if state.auth.is_panic() {
        return (
            StatusCode::LOCKED,
            Json(json!({ "error": "panic lock is active" })),
        )
            .into_response();
    }
    if let Err(reason) = check_blocked_command(&body.command) {
        return (StatusCode::FORBIDDEN, Json(json!({ "error": reason }))).into_response();
    }

    let (scope, route_label) = match body.route.as_deref() {
        Some(slug) if !slug.trim().is_empty() => {
            if !is_valid_slug(slug) {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": "invalid route slug" })),
                )
                    .into_response();
            }
            let Some(route) = cfg.routes.get(slug) else {
                return (
                    StatusCode::NOT_FOUND,
                    Json(json!({ "error": format!("route '{slug}' not found") })),
                )
                    .into_response();
            };
            (
                AccessScope::Jailed {
                    slug: slug.to_string(),
                    root: route.path.clone(),
                },
                format!("d/{slug}"),
            )
        }
        _ => (
            AccessScope::Global {
                root: cfg.default_root.clone(),
                allow_all_partitions: cfg.allow_all_partitions,
            },
            "global".to_string(),
        ),
    };

    let raw_cwd = body.cwd.as_deref().unwrap_or(".");
    let resolved_cwd = match scope.resolve(raw_cwd) {
        Ok(p) => p,
        Err(err) => {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({ "error": err.to_string() })),
            )
                .into_response();
        }
    };

    let cwd_display = resolved_cwd.display().to_string();
    let summary = format!(
        "Start interactive PTY process: {}",
        if body.command.trim().is_empty() {
            "(default shell)"
        } else {
            body.command.trim()
        }
    );
    if let Err(err) = state
        .guard
        .request_approval("start_process", &route_label, &cwd_display, "", &summary)
        .await
    {
        return (StatusCode::FORBIDDEN, Json(json!({ "error": err }))).into_response();
    }

    let pty_id = match state
        .pty
        .start(&body.command, &resolved_cwd, body.cols, body.rows)
    {
        Ok(id) => id,
        Err(err) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": err })),
            )
                .into_response();
        }
    };

    tokio::time::sleep(Duration::from_millis(120)).await;
    match state.pty.initial_snapshot(&pty_id) {
        Ok(snap) => (StatusCode::OK, Json(snap)).into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": err })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct PtyInputReq {
    input: String,
    wait_ms: Option<u64>,
    compress: Option<bool>,
}

async fn pty_input_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<PtyInputReq>,
) -> Response {
    let admin_port = state.config.read().await.admin_port;
    if let Some(resp) = check_same_origin(&headers, admin_port) {
        return resp;
    }
    if state.auth.is_panic() {
        return (
            StatusCode::LOCKED,
            Json(json!({ "error": "panic lock is active" })),
        )
            .into_response();
    }
    if let Err(reason) = check_blocked_command(&body.input) {
        return (StatusCode::FORBIDDEN, Json(json!({ "error": reason }))).into_response();
    }

    let offset = match state.pty.write_input(&id, &body.input) {
        Ok(off) => off,
        Err(err) => {
            let status = if err.contains("not found") {
                StatusCode::NOT_FOUND
            } else {
                StatusCode::BAD_REQUEST
            };
            return (status, Json(json!({ "error": err }))).into_response();
        }
    };

    let wait_ms = body.wait_ms.unwrap_or(200).min(5_000);
    if wait_ms > 0 {
        tokio::time::sleep(Duration::from_millis(wait_ms)).await;
    }
    let compress = body.compress.unwrap_or(true);
    match state.pty.read_after_interact(&id, offset, compress) {
        Ok(resp) => (StatusCode::OK, Json(resp)).into_response(),
        Err(err) => (StatusCode::NOT_FOUND, Json(json!({ "error": err }))).into_response(),
    }
}

#[derive(Deserialize)]
struct PtyOutputQuery {
    offset: Option<usize>,
    length: Option<usize>,
    compress: Option<bool>,
}

async fn pty_output_handler(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Query(query): Query<PtyOutputQuery>,
) -> Response {
    let offset = query.offset.unwrap_or(0);
    let length = query.length.unwrap_or(DEFAULT_OUTPUT_LINES);
    let compress = query.compress.unwrap_or(true);
    match state.pty.read_output(&id, offset, length, compress) {
        Ok(resp) => (StatusCode::OK, Json(resp)).into_response(),
        Err(err) => (StatusCode::NOT_FOUND, Json(json!({ "error": err }))).into_response(),
    }
}

async fn pty_list_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    Json(json!({ "processes": state.pty.list() }))
}

async fn pty_kill_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let admin_port = state.config.read().await.admin_port;
    if let Some(resp) = check_same_origin(&headers, admin_port) {
        return resp;
    }

    let pty = Arc::clone(&state.pty);
    let target = id.clone();
    let res = tokio::task::spawn_blocking(move || pty.kill(&target)).await;
    match res {
        Ok(Ok(resp)) => (StatusCode::OK, Json(resp)).into_response(),
        Ok(Err(err)) => {
            let status = if err.contains("not found") {
                StatusCode::NOT_FOUND
            } else {
                StatusCode::INTERNAL_SERVER_ERROR
            };
            (status, Json(json!({ "error": err }))).into_response()
        }
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("kill task failed: {err}") })),
        )
            .into_response(),
    }
}

fn needs_guarded_approval(data: &str) -> bool {
    if data == "\x03" || data == "\x04" || data == "\r" || data == "\n" || data == "\r\n" {
        return false;
    }
    let trimmed = data.trim();
    if trimmed.is_empty() {
        return false;
    }
    !matches!(
        trimmed.to_ascii_lowercase().as_str(),
        "y" | "n" | "yes" | "no"
    )
}

async fn pty_ws_handler(
    ws: WebSocketUpgrade,
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let admin_port = state.config.read().await.admin_port;
    if let Some(resp) = check_same_origin(&headers, admin_port) {
        return resp;
    }
    let rx = match state.pty.subscribe(&id) {
        Ok(rx) => rx,
        Err(err) => {
            return (StatusCode::NOT_FOUND, Json(json!({ "error": err }))).into_response();
        }
    };
    let Ok(snapshot) = state.pty.ws_snapshot(&id, WS_SNAPSHOT_LINES) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("process session '{id}' not found") })),
        )
            .into_response();
    };
    ws.on_upgrade(move |socket| handle_pty_ws(socket, state, id, rx, snapshot))
}

async fn handle_pty_ws(
    mut socket: WebSocket,
    state: Arc<AppState>,
    id: String,
    mut rx: tokio::sync::broadcast::Receiver<crate::pty_manager::PtyEvent>,
    snapshot: crate::pty_manager::PtySnapshotResponse,
) {
    let mut last_status = (
        snapshot.is_running,
        snapshot.waiting_for_input,
        snapshot.exit_code,
    );
    let snap_frame = json!({
        "type": "snapshot",
        "session_id": snapshot.session_id,
        "pid": snapshot.pid,
        "command": snapshot.command,
        "cwd": snapshot.cwd,
        "lines": snapshot.lines,
        "total_lines": snapshot.total_lines,
        "is_running": snapshot.is_running,
        "waiting_for_input": snapshot.waiting_for_input,
        "exit_code": snapshot.exit_code,
    });
    if socket
        .send(Message::Text(snap_frame.to_string().into()))
        .await
        .is_err()
    {
        return;
    }

    let (feedback_tx, mut feedback_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    let mut status_tick = tokio::time::interval(Duration::from_millis(250));
    status_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            ev = rx.recv() => {
                match ev {
                    Ok(event) => {
                        if let crate::pty_manager::PtyEvent::Status {
                            is_running,
                            waiting_for_input,
                            exit_code,
                        } = &event
                        {
                            last_status = (*is_running, *waiting_for_input, *exit_code);
                        }
                        if let Ok(frame) = serde_json::to_string(&event) {
                            if socket.send(Message::Text(frame.into())).await.is_err() {
                                break;
                            }
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                }
            }
            Some(msg) = feedback_rx.recv() => {
                if socket.send(Message::Text(msg.into())).await.is_err() {
                    break;
                }
            }
            _ = status_tick.tick() => {
                match state.pty.status_tuple(&id) {
                    Some(cur) if cur != last_status => {
                        last_status = cur;
                        let frame = json!({
                            "type": "status",
                            "is_running": cur.0,
                            "waiting_for_input": cur.1,
                            "exit_code": cur.2,
                        });
                        if socket.send(Message::Text(frame.to_string().into())).await.is_err() {
                            break;
                        }
                    }
                    Some(_) => {}
                    None => {
                        let frame = json!({
                            "type": "status",
                            "is_running": false,
                            "waiting_for_input": false,
                            "exit_code": last_status.2,
                        });
                        let _ = socket.send(Message::Text(frame.to_string().into())).await;
                        break;
                    }
                }
            }
            incoming = FuturesStreamExt::next(&mut socket) => {
                let Some(Ok(msg)) = incoming else { break };
                let text = match msg {
                    Message::Text(t) => t.to_string(),
                    Message::Close(_) => break,
                    _ => continue,
                };
                let Ok(val) = serde_json::from_str::<Value>(&text) else {
                    continue;
                };
                match val.get("type").and_then(Value::as_str) {
                    Some("input") => {
                        let Some(data) = val.get("data").and_then(Value::as_str) else {
                            continue;
                        };
                        if state.auth.is_panic() {
                            let err = json!({ "type": "error", "message": "Panic Lock is active" });
                            if socket.send(Message::Text(err.to_string().into())).await.is_err() {
                                break;
                            }
                            continue;
                        }
                        if let Err(reason) = check_blocked_command(data) {
                            let err = json!({ "type": "error", "message": reason });
                            if socket.send(Message::Text(err.to_string().into())).await.is_err() {
                                break;
                            }
                            continue;
                        }
                        if state.guard.mode().await == GuardMode::Guarded && needs_guarded_approval(data) {
                            let notice = json!({
                                "type": "notice",
                                "message": "Waiting for Guarded Mode approval..."
                            });
                            if socket.send(Message::Text(notice.to_string().into())).await.is_err() {
                                break;
                            }
                            let st = Arc::clone(&state);
                            let pty_id = id.clone();
                            let payload = data.to_string();
                            let fb = feedback_tx.clone();
                            tokio::spawn(async move {
                                let summary = format!("Send stdin to PTY {pty_id}: {}", payload.trim_end());
                                match st
                                    .guard
                                    .request_approval("interact_process", "dashboard", &pty_id, "", &summary)
                                    .await
                                {
                                    Ok(()) => {
                                        if st.auth.is_panic() {
                                            let _ = fb.send(
                                                json!({ "type": "error", "message": "Panic Lock is active" }).to_string(),
                                            );
                                            return;
                                        }
                                        if let Err(err) = st.pty.write_input(&pty_id, &payload) {
                                            let _ = fb.send(
                                                json!({ "type": "error", "message": err }).to_string(),
                                            );
                                        }
                                    }
                                    Err(err) => {
                                        let _ = fb.send(
                                            json!({ "type": "error", "message": err }).to_string(),
                                        );
                                    }
                                }
                            });
                        } else if let Err(err) = state.pty.write_input(&id, data) {
                            let frame = json!({ "type": "error", "message": err });
                            if socket.send(Message::Text(frame.to_string().into())).await.is_err() {
                                break;
                            }
                        }
                    }
                    Some("signal") => {
                        if state.auth.is_panic() {
                            let err = json!({ "type": "error", "message": "Panic Lock is active" });
                            if socket.send(Message::Text(err.to_string().into())).await.is_err() {
                                break;
                            }
                            continue;
                        }
                        if val
                            .get("signal")
                            .and_then(Value::as_str)
                            .is_some_and(|s| s.eq_ignore_ascii_case("sigint"))
                        {
                            if let Err(err) = state.pty.write_input(&id, "\x03") {
                                let frame = json!({ "type": "error", "message": err });
                                if socket.send(Message::Text(frame.to_string().into())).await.is_err() {
                                    break;
                                }
                            }
                        }
                    }
                    Some("resize") => {
                        let cols = val
                            .get("cols")
                            .and_then(Value::as_u64)
                            .map(|v| v.clamp(20, 400) as u16)
                            .unwrap_or(120);
                        let rows = val
                            .get("rows")
                            .and_then(Value::as_u64)
                            .map(|v| v.clamp(5, 200) as u16)
                            .unwrap_or(32);
                        let _ = state.pty.resize(&id, cols, rows);
                    }
                    _ => {}
                }
            }
        }
    }
}

#[derive(Deserialize)]
struct EditBatchReq {
    edits: Vec<EditHunk>,
    #[serde(default)]
    dry_run: bool,
    #[serde(default)]
    route: Option<String>,
}

async fn files_edit_batch_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<EditBatchReq>,
) -> Response {
    let cfg = state.config.read().await.clone();
    if let Some(resp) = check_same_origin(&headers, cfg.admin_port) {
        return resp;
    }
    if state.auth.is_panic() {
        return (
            StatusCode::LOCKED,
            Json(json!({ "error": "panic lock is active" })),
        )
            .into_response();
    }

    let (scope, route_label, sensitive_mode, read_only) = match body.route.as_deref() {
        Some(slug) if !slug.trim().is_empty() => {
            if !is_valid_slug(slug) {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": "invalid route slug" })),
                )
                    .into_response();
            }
            let Some(route) = cfg.routes.get(slug) else {
                return (
                    StatusCode::NOT_FOUND,
                    Json(json!({ "error": format!("route '{slug}' not found") })),
                )
                    .into_response();
            };
            (
                AccessScope::Jailed {
                    slug: slug.to_string(),
                    root: route.path.clone(),
                },
                format!("d/{slug}"),
                route.sensitive_mode.unwrap_or(cfg.sensitive_mode),
                route.read_only,
            )
        }
        _ => (
            AccessScope::Global {
                root: cfg.default_root.clone(),
                allow_all_partitions: cfg.allow_all_partitions,
            },
            "global".to_string(),
            cfg.sensitive_mode,
            false,
        ),
    };

    let env = BatchEditEnv {
        scope: &scope,
        sensitive_mode,
        read_only,
        route_label: &route_label,
        undo: Some(&state.undo),
        guard: Some(&state.guard),
        delta: Some(&state.delta),
        index: Some(&state.index),
    };

    match execute_batch_edit(&env, &body.edits, body.dry_run, "edit_batch").await {
        Ok(report) => (StatusCode::OK, Json(report)).into_response(),
        Err(err) => {
            let status = match &err {
                EditError::InvalidInput(_) => StatusCode::BAD_REQUEST,
                EditError::MatchMismatch { .. } => StatusCode::CONFLICT,
                EditError::Binary(_) => StatusCode::UNPROCESSABLE_ENTITY,
                EditError::Denied(_) | EditError::Blocked(_) => StatusCode::FORBIDDEN,
                EditError::Io(_) => StatusCode::INTERNAL_SERVER_ERROR,
            };
            let msg = err.to_structured_message();
            let body_json = serde_json::from_str::<Value>(&msg)
                .unwrap_or_else(|_| json!({ "error": msg }));
            (status, Json(body_json)).into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};
    use wire_auth::AuthStore;
    use wire_core::{UndoStore, WireConfig};

    #[tokio::test]
    async fn metrics_history_endpoint_returns_bounded_buckets_json() {
        let dir = tempdir().unwrap();
        let cfg = WireConfig::default();
        let auth = Arc::new(
            AuthStore::open(
                &dir.path().join("master.key"),
                &dir.path().join("vault.enc"),
            )
            .unwrap(),
        );
        let undo = Arc::new(UndoStore::new(dir.path().join("history")));
        let state = Arc::new(AppState::new(
            cfg,
            dir.path().join("config.json"),
            auth,
            undo,
        ));
        state
            .metrics
            .record_sample(12, 2, 2.3, 14.5, 4096.0, 4.9, 1);

        let app = build_admin_router(Arc::clone(&state));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let mut stream = TcpStream::connect(addr).await.unwrap();
        let req = format!(
            "GET /api/metrics/history HTTP/1.0\r\nHost: {addr}\r\nConnection: close\r\n\r\n"
        );
        stream.write_all(req.as_bytes()).await.unwrap();
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).await.unwrap();
        server.abort();

        let text = String::from_utf8(raw).unwrap();
        assert!(text.starts_with("HTTP/1.0 200") || text.starts_with("HTTP/1.1 200"));
        let (_, body) = text.split_once("\r\n\r\n").unwrap();
        let parsed: Value = serde_json::from_str(body).unwrap();
        let buckets = parsed.get("buckets").and_then(Value::as_array).unwrap();
        assert_eq!(buckets.len(), 1);
        assert_eq!(buckets[0]["requests_count"], 12);
        assert_eq!(buckets[0]["error_count"], 2);
        assert_eq!(buckets[0]["active_tasks"], 1);
        assert_eq!(parsed["max_buckets"], MAX_METRICS_BUCKETS);
    }
}
