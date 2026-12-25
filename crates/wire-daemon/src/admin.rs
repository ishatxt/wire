use crate::state::AppState;
use axum::{
    extract::{Path, State},
    http::{header, HeaderMap, StatusCode},
    response::{
        sse::{Event, KeepAlive, Sse},
        Html, IntoResponse, Response,
    },
    routing::{delete, get, patch, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::convert::Infallible;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::{Stream, StreamExt};
use wire_core::{
    is_valid_slug, save_config, GuardMode, RouteConfig, SensitiveMode, WireEvent,
};

const DASHBOARD_HTML: &str = include_str!("../assets/dashboard.html");

pub fn build_admin_router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/", get(dashboard_handler))
        .route("/api/stats", get(stats_handler))
        .route("/api/events", get(events_sse_handler))
        .route("/api/events/recent", get(events_recent_handler))
        .route("/api/routes", get(routes_list_handler).post(routes_add_handler))
        .route(
            "/api/routes/{slug}",
            patch(routes_update_handler).delete(routes_delete_handler),
        )
        .route("/api/keys", get(keys_list_handler).post(keys_create_handler))
        .route("/api/keys/{id}", delete(keys_revoke_handler))
        .route("/api/undo", get(undo_list_handler))
        .route("/api/undo/{id}/restore", post(undo_restore_handler))
        .route("/api/approvals", get(approvals_list_handler))
        .route("/api/approvals/{id}/approve", post(approvals_approve_handler))
        .route("/api/approvals/{id}/deny", post(approvals_deny_handler))
        .route("/api/mode", post(mode_handler))
        .route("/api/panic", post(panic_handler))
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
    (
        [(header::CACHE_CONTROL, "no-store")],
        Html(DASHBOARD_HTML),
    )
}

async fn stats_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let cfg = state.config.read().await;
    let guard_mode = state.guard.mode().await;
    let pending_count = state.guard.list_pending().len();
    Json(json!({
        "name": "wire",
        "version": env!("CARGO_PKG_VERSION"),
        "uptime_secs": state.started_at.elapsed().as_secs(),
        "bind": cfg.bind,
        "mcp_port": cfg.mcp_port,
        "admin_port": cfg.admin_port,
        "routes_count": cfg.routes.len(),
        "keys_count": state.auth.active_key_count(),
        "snapshots_count": state.undo.count_snapshots(),
        "pending_approvals": pending_count,
        "total_requests": state.events.total_requests(),
        "avg_latency_ms": state.events.avg_latency_ms(),
        "sensitive_mode": cfg.sensitive_mode,
        "guard_mode": guard_mode,
        "panic": state.auth.is_panic(),
    }))
}

async fn events_recent_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    Json(json!({ "events": state.events.recent_events() }))
}

async fn events_sse_handler(
    State(state): State<Arc<AppState>>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let rx = state.events.subscribe();
    let stream = BroadcastStream::new(rx).filter_map(|res| match res {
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
    #[serde(default)]
    sensitive_mode: Option<SensitiveMode>,
    #[serde(default)]
    description: Option<String>,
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

    (
        StatusCode::CREATED,
        Json(json!({
            "slug": slug,
            "path": canonical,
            "read_only": route.read_only,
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
    }
    state.events.publish(WireEvent::PanicChanged { panic: next });
    Json(json!({ "panic": next })).into_response()
}
