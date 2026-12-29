use crate::context_caps::{
    check_write_line_limit, list_dir_capped, paginate_read, sniff_binary, ContextCaps,
};
use crate::fuzzy_edit::{execute_batch_edit, BatchEditEnv, EditError, EditHunk};
use crate::oauth::{
    authorization_server_metadata_handler, authorize_get_handler, authorize_post_handler,
    protected_resource_metadata_handler, token_post_handler, www_authenticate_header,
};
use crate::pty_manager::{check_blocked_command, DEFAULT_OUTPUT_LINES};
use crate::state::AppState;
use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use wire_core::{
    check_path_access, redact_secrets, relative_display, AccessScope, AuditEvent, DeltaResult,
};
use wire_mesh::{forward_https_mcp, parse_target_arg};
use wire_tools::{call_tool_detailed, ToolContext, ToolError};
use wire_trace::TraceSpan;

const MCP_PROTOCOL_VERSION: &str = "2025-03-26";

pub fn build_mcp_router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/health", get(health_handler))
        .route("/mcp", post(mcp_global_handler))
        .route("/mcp/d/{slug}", post(mcp_route_handler))
        .route("/mcp/n/{node}", post(mcp_node_handler))
        .route(
            "/.well-known/oauth-protected-resource",
            get(protected_resource_metadata_handler),
        )
        .route(
            "/.well-known/oauth-protected-resource/mcp",
            get(protected_resource_metadata_handler),
        )
        .route(
            "/.well-known/oauth-authorization-server",
            get(authorization_server_metadata_handler),
        )
        .route("/oauth/authorize", get(authorize_get_handler))
        .route("/oauth/authorize/decision", post(authorize_post_handler))
        .route("/oauth/token", post(token_post_handler))
        .with_state(state)
}

async fn health_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let cfg = state.config.read().await;
    Json(json!({
        "status": if state.auth.is_panic() { "panic_locked" } else { "ok" },
        "name": "wire",
        "version": env!("CARGO_PKG_VERSION"),
        "uptime_secs": state.started_at.elapsed().as_secs(),
        "routes": cfg.routes.len(),
        "sensitive_mode": cfg.sensitive_mode,
        "guard_mode": state.guard.mode().await,
        "panic": state.auth.is_panic(),
    }))
}

async fn mcp_global_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Response {
    let auth_start = Instant::now();
    if let Some(resp) = authorize_request(&state, &headers, &query, None, "global").await {
        return resp;
    }
    let auth_us = auth_start.elapsed().as_micros() as u64;
    let bearer = extract_token(&headers, &query);

    let cfg = state.config.read().await.clone();
    let ctx = ToolContext {
        scope: AccessScope::Global {
            root: cfg.default_root,
            allow_all_partitions: cfg.allow_all_partitions,
        },
        sensitive_mode: cfg.sensitive_mode,
        read_only: false,
        sandbox: true,
        route_label: "global".to_string(),
        undo: Some(Arc::clone(&state.undo)),
        guard: Some(Arc::clone(&state.guard)),
        shells: Some(Arc::clone(&state.shells)),
        tasks: Some(Arc::clone(&state.tasks)),
        system: Some(state.system.clone()),
        index: Some(Arc::clone(&state.index)),
        delta: Some(Arc::clone(&state.delta)),
    };
    handle_mcp_rpc(&state, &body, "global", ctx, auth_us, bearer.as_deref()).await
}

async fn mcp_route_handler(
    State(state): State<Arc<AppState>>,
    Path(slug): Path<String>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Response {
    let required_scope = format!("d/{slug}");
    let auth_start = Instant::now();
    if let Some(resp) = authorize_request(
        &state,
        &headers,
        &query,
        Some(&required_scope),
        &required_scope,
    )
    .await
    {
        return resp;
    }
    let auth_us = auth_start.elapsed().as_micros() as u64;
    let bearer = extract_token(&headers, &query);

    let cfg = state.config.read().await.clone();
    let Some(route) = cfg.routes.get(&slug).cloned() else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({
                "jsonrpc": "2.0",
                "id": body.get("id").cloned().unwrap_or(Value::Null),
                "error": {
                    "code": -32004,
                    "message": format!("unknown route '/mcp/d/{slug}'"),
                }
            })),
        )
            .into_response();
    };

    let ctx = ToolContext {
        scope: AccessScope::Jailed {
            slug: slug.clone(),
            root: route.path,
        },
        sensitive_mode: route.sensitive_mode.unwrap_or(cfg.sensitive_mode),
        read_only: route.read_only,
        sandbox: route.sandbox,
        route_label: required_scope.clone(),
        undo: Some(Arc::clone(&state.undo)),
        guard: Some(Arc::clone(&state.guard)),
        shells: Some(Arc::clone(&state.shells)),
        tasks: Some(Arc::clone(&state.tasks)),
        system: Some(state.system.clone()),
        index: Some(Arc::clone(&state.index)),
        delta: Some(Arc::clone(&state.delta)),
    };
    handle_mcp_rpc(
        &state,
        &body,
        &required_scope,
        ctx,
        auth_us,
        bearer.as_deref(),
    )
    .await
}

async fn mcp_node_handler(
    State(state): State<Arc<AppState>>,
    Path(node): Path<String>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Response {
    if let Some(resp) =
        authorize_request(&state, &headers, &query, None, &format!("n/{node}")).await
    {
        return resp;
    }
    let Some(peer) = state.fleet.resolve_node(&node).await else {
        return (
            StatusCode::NOT_FOUND,
            Json(rpc_error(
                body.get("id").cloned().unwrap_or(Value::Null),
                -32004,
                &format!("fleet node '@{node}' not found"),
            )),
        )
            .into_response();
    };
    let bearer = extract_token(&headers, &query);
    match forward_https_mcp(&peer.addr, bearer.as_deref(), &body).await {
        Ok(resp) => (StatusCode::OK, Json(resp)).into_response(),
        Err(err) => (
            StatusCode::BAD_GATEWAY,
            Json(rpc_error(
                body.get("id").cloned().unwrap_or(Value::Null),
                -32005,
                &format!("failed to reach fleet node '@{node}': {err}"),
            )),
        )
            .into_response(),
    }
}

async fn authorize_request(
    state: &AppState,
    headers: &HeaderMap,
    query: &HashMap<String, String>,
    required_scope: Option<&str>,
    route_label: &str,
) -> Option<Response> {
    if state.auth.is_panic() {
        state.events.record_audit(AuditEvent::new(
            "auth",
            route_label,
            None,
            0,
            "blocked",
            Some("panic lock active".to_string()),
            None,
            None,
        ));
        return Some(
            (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({
                    "error": "panic lock active; unlock in wire dashboard"
                })),
            )
                .into_response(),
        );
    }

    let mcp_port = state.config.read().await.mcp_port;
    let token = extract_token(headers, query);
    let Some(token) = token else {
        return Some(unauthorized_response(
            headers,
            mcp_port,
            "missing API key; pass Authorization: Bearer wire_... or ?access_token=wire_...",
        ));
    };

    if state.auth.validate_token(&token, required_scope).is_none() {
        state.events.record_audit(AuditEvent::new(
            "auth",
            route_label,
            None,
            0,
            "unauthorized",
            Some("invalid, expired, revoked, or out-of-scope API key".to_string()),
            None,
            None,
        ));
        return Some(unauthorized_response(
            headers,
            mcp_port,
            "invalid, expired, revoked, or out-of-scope API key",
        ));
    }

    None
}

fn extract_token(headers: &HeaderMap, query: &HashMap<String, String>) -> Option<String> {
    if let Some(auth_val) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    {
        if let Some(bearer) = auth_val
            .strip_prefix("Bearer ")
            .or_else(|| auth_val.strip_prefix("bearer "))
        {
            let trimmed = bearer.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    query
        .get("access_token")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn unauthorized_response(headers: &HeaderMap, mcp_port: u16, message: &str) -> Response {
    let challenge = www_authenticate_header(headers, mcp_port);
    (
        StatusCode::UNAUTHORIZED,
        [(header::WWW_AUTHENTICATE, challenge)],
        Json(json!({ "error": message })),
    )
        .into_response()
}

async fn handle_mcp_rpc(
    state: &AppState,
    body: &Value,
    route_label: &str,
    ctx: ToolContext,
    auth_us: u64,
    bearer: Option<&str>,
) -> Response {
    if !body.is_object() {
        return (
            StatusCode::BAD_REQUEST,
            Json(rpc_error(Value::Null, -32600, "invalid JSON-RPC request")),
        )
            .into_response();
    }

    if let Some(version) = body.get("jsonrpc").and_then(Value::as_str) {
        if version != "2.0" {
            let id = body.get("id").cloned().unwrap_or(Value::Null);
            return (
                StatusCode::BAD_REQUEST,
                Json(rpc_error(id, -32600, "unsupported jsonrpc version")),
            )
                .into_response();
        }
    }

    let Some(method) = body.get("method").and_then(Value::as_str) else {
        let id = body.get("id").cloned().unwrap_or(Value::Null);
        return (
            StatusCode::BAD_REQUEST,
            Json(rpc_error(id, -32600, "missing method field")),
        )
            .into_response();
    };

    let id_opt = body.get("id").cloned();
    if method.starts_with("notifications/") || (id_opt.is_none() && method == "initialized") {
        return StatusCode::ACCEPTED.into_response();
    }

    let id = id_opt.unwrap_or(Value::Null);
    let params = body.get("params").unwrap_or(&Value::Null);

    if method == "tools/list" {
        let id_bytes = serde_json::to_vec(&id).unwrap_or_else(|_| b"null".to_vec());
        let result_bytes = state.cached_tools_bytes(ctx.read_only).await;
        let mut buf = Vec::with_capacity(32 + id_bytes.len() + result_bytes.len());
        buf.extend_from_slice(br#"{"jsonrpc":"2.0","id":"#);
        buf.extend_from_slice(&id_bytes);
        buf.extend_from_slice(br#","result":"#);
        buf.extend_from_slice(&result_bytes);
        buf.push(b'}');
        return (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/json")],
            axum::body::Bytes::from(buf),
        )
            .into_response();
    }

    let payload = match method {
        "initialize" => {
            let guard_mode = state.guard.mode().await;
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": MCP_PROTOCOL_VERSION,
                    "capabilities": {
                        "tools": { "listChanged": false }
                    },
                    "serverInfo": {
                        "name": "wire",
                        "version": env!("CARGO_PKG_VERSION"),
                    },
                    "instructions": format!(
                        "wire stateless MCP controller. Route: {route_label}. Read-only: {}. Guard: {:?}. Sensitive mode: {:?}.",
                        ctx.read_only,
                        guard_mode,
                        ctx.sensitive_mode
                    ),
                }
            })
        }
        "ping" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {}
        }),
        "tools/call" => {
            dispatch_tool_call(state, id, params, route_label, &ctx, auth_us, bearer).await
        }
        other => rpc_error(id, -32601, &format!("method not found: {other}")),
    };

    (StatusCode::OK, Json(payload)).into_response()
}

async fn dispatch_tool_call(
    state: &AppState,
    id: Value,
    params: &Value,
    route_label: &str,
    ctx: &ToolContext,
    auth_us: u64,
    bearer: Option<&str>,
) -> Value {
    let Some(name) = params.get("name").and_then(Value::as_str) else {
        return rpc_error(id, -32602, "missing tool name in params.name");
    };
    let empty_args = json!({});
    let args = params.get("arguments").unwrap_or(&empty_args);
    let req_path = args.get("path").and_then(Value::as_str).map(str::to_string);
    let session_id = args
        .get("session_id")
        .and_then(Value::as_str)
        .unwrap_or("default")
        .to_string();
    let bytes_in = serde_json::to_vec(args)
        .map(|b| b.len() as u64)
        .unwrap_or(0);

    // Optional `@node` fleet target routing
    if let Some(target_node) = parse_target_arg(args.get("target").and_then(Value::as_str)) {
        let Some(peer) = state.fleet.resolve_node(&target_node).await else {
            return rpc_error(
                id,
                -32004,
                &format!("fleet node '@{target_node}' not found"),
            );
        };
        let mut clean_args = args.clone();
        if let Some(obj) = clean_args.as_object_mut() {
            obj.remove("target");
        }
        let fwd_payload = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "tools/call",
            "params": { "name": name, "arguments": clean_args }
        });
        let start = Instant::now();
        let res = forward_https_mcp(&peer.addr, bearer, &fwd_payload).await;
        let exec_us = start.elapsed().as_micros() as u64;
        let status_label = if res.is_ok() { "ok" } else { "error" };
        let _ = state
            .tracer
            .record(TraceSpan {
                seq: 0,
                timestamp: chrono::Utc::now(),
                session_id,
                route: Some(route_label.to_string()),
                target_node: Some(target_node),
                tool: name.to_string(),
                args: args.clone(),
                status: status_label.to_string(),
                total_us: auth_us + exec_us,
                auth_us,
                guard_us: 0,
                exec_us,
                bytes_in,
                bytes_out: res
                    .as_ref()
                    .ok()
                    .and_then(|v| serde_json::to_vec(v).ok())
                    .map(|b| b.len() as u64)
                    .unwrap_or(0),
                cache_hit: false,
            })
            .await;
        return match res {
            Ok(v) => v,
            Err(err) => rpc_error(id, -32005, &format!("remote mesh call failed: {err}")),
        };
    }

    // Interactive PTY process manager tools
    if matches!(
        name,
        "start_process"
            | "interact_process"
            | "read_process_output"
            | "list_processes"
            | "kill_process"
    ) {
        return dispatch_pty_tool(
            state,
            id,
            name,
            args,
            route_label,
            ctx,
            auth_us,
            session_id,
            req_path,
            bytes_in,
        )
        .await;
    }

    // Context-cap guarded read/write/list and three-tier fuzzy/batch edit tools
    if matches!(
        name,
        "read_file" | "write_file" | "list_dir" | "edit_file" | "edit_batch"
    ) {
        if let Some(resp) = dispatch_fs_enhanced_tool(
            state,
            &id,
            name,
            args,
            route_label,
            ctx,
            auth_us,
            &session_id,
            req_path.clone(),
            bytes_in,
        )
        .await
        {
            return resp;
        }
    }

    // Dynamic sandboxed WASM plugin dispatch
    if !ctx.read_only && state.plugins.has_enabled_tool(name).await {
        let start = Instant::now();
        let res = state.plugins.call_plugin_tool(name, args).await;
        let exec_us = start.elapsed().as_micros() as u64;
        let latency_ms = exec_us / 1000;
        return match res {
            Ok(val) => {
                let text = serde_json::to_string_pretty(&val).unwrap_or_else(|_| val.to_string());
                let bytes_out = text.len() as u64;
                state.events.record_audit(AuditEvent::new(
                    name,
                    route_label,
                    req_path,
                    latency_ms,
                    "ok",
                    None,
                    None,
                    None,
                ));
                let _ = state
                    .tracer
                    .record(TraceSpan {
                        seq: 0,
                        timestamp: chrono::Utc::now(),
                        session_id,
                        route: Some(route_label.to_string()),
                        target_node: None,
                        tool: name.to_string(),
                        args: args.clone(),
                        status: "ok".to_string(),
                        total_us: auth_us + exec_us,
                        auth_us,
                        guard_us: 0,
                        exec_us,
                        bytes_in,
                        bytes_out,
                        cache_hit: false,
                    })
                    .await;
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{ "type": "text", "text": text }],
                        "isError": false,
                    }
                })
            }
            Err(err) => {
                state.events.record_audit(AuditEvent::new(
                    name,
                    route_label,
                    req_path,
                    latency_ms,
                    "error",
                    Some(err.to_string()),
                    None,
                    None,
                ));
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{ "type": "text", "text": err.to_string() }],
                        "isError": true,
                    }
                })
            }
        };
    }

    let start = Instant::now();
    let result = call_tool_detailed(ctx, name, args).await;
    let exec_us = start.elapsed().as_micros() as u64;
    let latency_ms = exec_us / 1000;

    match result {
        Ok(outcome) => {
            let bytes_out = outcome.text.len() as u64;
            let cache_hit = outcome.cache_hit;
            state.events.record_audit(AuditEvent::new(
                name,
                route_label,
                outcome.path.or(req_path),
                latency_ms,
                "ok",
                None,
                outcome.snapshot_id,
                outcome.diff,
            ));
            let _ = state
                .tracer
                .record(TraceSpan {
                    seq: 0,
                    timestamp: chrono::Utc::now(),
                    session_id,
                    route: Some(route_label.to_string()),
                    target_node: None,
                    tool: name.to_string(),
                    args: args.clone(),
                    status: "ok".to_string(),
                    total_us: auth_us + exec_us,
                    auth_us,
                    guard_us: 0,
                    exec_us,
                    bytes_in,
                    bytes_out,
                    cache_hit,
                })
                .await;
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "content": [{ "type": "text", "text": outcome.text }],
                    "isError": false,
                }
            })
        }
        Err(ToolError::UnknownTool(tool)) => {
            state.events.record_audit(AuditEvent::new(
                name,
                route_label,
                req_path,
                latency_ms,
                "error",
                Some(format!("unknown tool: {tool}")),
                None,
                None,
            ));
            rpc_error(id, -32602, &format!("unknown tool: {tool}"))
        }
        Err(err) => {
            let status = match &err {
                ToolError::Denied(_) => "denied",
                ToolError::Secret(_) | ToolError::Jail(_) | ToolError::ReadOnly => "blocked",
                _ => "error",
            };
            state.events.record_audit(AuditEvent::new(
                name,
                route_label,
                req_path,
                latency_ms,
                status,
                Some(err.to_string()),
                None,
                None,
            ));
            let _ = state
                .tracer
                .record(TraceSpan {
                    seq: 0,
                    timestamp: chrono::Utc::now(),
                    session_id,
                    route: Some(route_label.to_string()),
                    target_node: None,
                    tool: name.to_string(),
                    args: args.clone(),
                    status: status.to_string(),
                    total_us: auth_us + exec_us,
                    auth_us,
                    guard_us: 0,
                    exec_us,
                    bytes_in,
                    bytes_out: 0,
                    cache_hit: false,
                })
                .await;
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "content": [{ "type": "text", "text": err.to_string() }],
                    "isError": true,
                }
            })
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn dispatch_pty_tool(
    state: &AppState,
    id: Value,
    name: &str,
    args: &Value,
    route_label: &str,
    ctx: &ToolContext,
    auth_us: u64,
    session_id: String,
    req_path: Option<String>,
    bytes_in: u64,
) -> Value {
    let start = Instant::now();
    let mut guard_us: u64 = 0;

    let outcome: Result<Value, (&'static str, String)> = match name {
        "list_processes" => Ok(json!({ "processes": state.pty.list() })),
        "read_process_output" => {
            let Some(pty_id) = args.get("session_id").and_then(Value::as_str) else {
                return rpc_error(id, -32602, "missing required string argument: session_id");
            };
            let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
            let length = args
                .get("length")
                .and_then(Value::as_u64)
                .map(|v| v as usize)
                .unwrap_or(DEFAULT_OUTPUT_LINES);
            let compress = args
                .get("compress")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            state
                .pty
                .read_output(pty_id, offset, length, compress)
                .and_then(|resp| serde_json::to_value(resp).map_err(|e| e.to_string()))
                .map_err(|e| ("error", e))
        }
        "start_process" => {
            if ctx.read_only {
                Err(("blocked", "read-only route: start_process is disabled".to_string()))
            } else {
                let Some(command) = args.get("command").and_then(Value::as_str) else {
                    return rpc_error(id, -32602, "missing required string argument: command");
                };
                if let Err(reason) = check_blocked_command(command) {
                    Err(("blocked", reason))
                } else {
                    let raw_cwd = args.get("cwd").and_then(Value::as_str).unwrap_or(".");
                    match ctx.scope.resolve(raw_cwd) {
                        Err(err) => Err(("blocked", err.to_string())),
                        Ok(resolved_cwd) => {
                            let cwd_display = resolved_cwd.display().to_string();
                            let guard_start = Instant::now();
                            let approval = state
                                .guard
                                .request_approval(
                                    "start_process",
                                    route_label,
                                    &cwd_display,
                                    "",
                                    &format!(
                                        "Start interactive PTY process: {}",
                                        if command.trim().is_empty() {
                                            "(default shell)"
                                        } else {
                                            command.trim()
                                        }
                                    ),
                                )
                                .await;
                            guard_us = guard_start.elapsed().as_micros() as u64;
                            match approval {
                                Err(err) => Err(("denied", err)),
                                Ok(()) => {
                                    let cols = args
                                        .get("cols")
                                        .and_then(Value::as_u64)
                                        .map(|v| v.clamp(20, 400) as u16);
                                    let rows = args
                                        .get("rows")
                                        .and_then(Value::as_u64)
                                        .map(|v| v.clamp(5, 200) as u16);
                                    match state.pty.start(command, &resolved_cwd, cols, rows) {
                                        Err(err) => Err(("error", err)),
                                        Ok(pty_id) => {
                                            tokio::time::sleep(Duration::from_millis(120)).await;
                                            state
                                                .pty
                                                .initial_snapshot(&pty_id)
                                                .and_then(|resp| {
                                                    serde_json::to_value(resp)
                                                        .map_err(|e| e.to_string())
                                                })
                                                .map_err(|e| ("error", e))
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        "interact_process" => {
            if ctx.read_only {
                Err(("blocked", "read-only route: interact_process is disabled".to_string()))
            } else {
                let Some(pty_id) = args.get("session_id").and_then(Value::as_str) else {
                    return rpc_error(id, -32602, "missing required string argument: session_id");
                };
                let Some(input) = args.get("input").and_then(Value::as_str) else {
                    return rpc_error(id, -32602, "missing required string argument: input");
                };
                if let Err(reason) = check_blocked_command(input) {
                    Err(("blocked", reason))
                } else {
                    let wait_ms = args
                        .get("wait_ms")
                        .and_then(Value::as_u64)
                        .unwrap_or(200)
                        .min(5_000);
                    let compress = args
                        .get("compress")
                        .and_then(Value::as_bool)
                        .unwrap_or(true);
                    let guard_start = Instant::now();
                    let approval = state
                        .guard
                        .request_approval(
                            "interact_process",
                            route_label,
                            pty_id,
                            "",
                            &format!("Send stdin to PTY {pty_id}: {}", input.trim_end()),
                        )
                        .await;
                    guard_us = guard_start.elapsed().as_micros() as u64;
                    match approval {
                        Err(err) => Err(("denied", err)),
                        Ok(()) => match state.pty.write_input(pty_id, input) {
                            Err(err) => Err(("error", err)),
                            Ok(offset) => {
                                if wait_ms > 0 {
                                    tokio::time::sleep(Duration::from_millis(wait_ms)).await;
                                }
                                state
                                    .pty
                                    .read_after_interact(pty_id, offset, compress)
                                    .and_then(|resp| {
                                        serde_json::to_value(resp).map_err(|e| e.to_string())
                                    })
                                    .map_err(|e| ("error", e))
                            }
                        },
                    }
                }
            }
        }
        "kill_process" => {
            if ctx.read_only {
                Err(("blocked", "read-only route: kill_process is disabled".to_string()))
            } else {
                let Some(pty_id) = args.get("session_id").and_then(Value::as_str) else {
                    return rpc_error(id, -32602, "missing required string argument: session_id");
                };
                let pty = Arc::clone(&state.pty);
                let target_id = pty_id.to_string();
                let res = tokio::task::spawn_blocking(move || pty.kill(&target_id))
                    .await
                    .map_err(|e| format!("kill task panicked: {e}"))
                    .and_then(|inner| inner);
                res.and_then(|resp| serde_json::to_value(resp).map_err(|e| e.to_string()))
                    .map_err(|e| ("error", e))
            }
        }
        _ => Err(("error", format!("unknown PTY tool: {name}"))),
    };

    let total_exec_us = start.elapsed().as_micros() as u64;
    let exec_us = total_exec_us.saturating_sub(guard_us);
    let latency_ms = total_exec_us / 1000;

    match outcome {
        Ok(val) => {
            let text = serde_json::to_string_pretty(&val).unwrap_or_else(|_| val.to_string());
            let bytes_out = text.len() as u64;
            state.events.record_audit(AuditEvent::new(
                name,
                route_label,
                req_path,
                latency_ms,
                "ok",
                None,
                None,
                None,
            ));
            let _ = state
                .tracer
                .record(TraceSpan {
                    seq: 0,
                    timestamp: chrono::Utc::now(),
                    session_id,
                    route: Some(route_label.to_string()),
                    target_node: None,
                    tool: name.to_string(),
                    args: args.clone(),
                    status: "ok".to_string(),
                    total_us: auth_us + total_exec_us,
                    auth_us,
                    guard_us,
                    exec_us,
                    bytes_in,
                    bytes_out,
                    cache_hit: false,
                })
                .await;
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "content": [{ "type": "text", "text": text }],
                    "isError": false,
                }
            })
        }
        Err((status, message)) => {
            state.events.record_audit(AuditEvent::new(
                name,
                route_label,
                req_path,
                latency_ms,
                status,
                Some(message.clone()),
                None,
                None,
            ));
            let _ = state
                .tracer
                .record(TraceSpan {
                    seq: 0,
                    timestamp: chrono::Utc::now(),
                    session_id,
                    route: Some(route_label.to_string()),
                    target_node: None,
                    tool: name.to_string(),
                    args: args.clone(),
                    status: status.to_string(),
                    total_us: auth_us + total_exec_us,
                    auth_us,
                    guard_us,
                    exec_us,
                    bytes_in,
                    bytes_out: 0,
                    cache_hit: false,
                })
                .await;
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "content": [{ "type": "text", "text": message }],
                    "isError": true,
                }
            })
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn dispatch_fs_enhanced_tool(
    state: &AppState,
    id: &Value,
    name: &str,
    args: &Value,
    route_label: &str,
    ctx: &ToolContext,
    auth_us: u64,
    session_id: &str,
    req_path: Option<String>,
    bytes_in: u64,
) -> Option<Value> {
    let start = Instant::now();
    let caps = {
        let cfg = state.config.read().await;
        ContextCaps::from_config(&cfg)
    };

    let outcome: Result<(String, Option<String>, Option<String>, bool, Option<String>), (&'static str, String)> =
        match name {
            "read_file" => {
                let Some(path) = args.get("path").and_then(Value::as_str) else {
                    return Some(rpc_error(id.clone(), -32602, "missing string parameter 'path'"));
                };
                if path.is_empty() {
                    return Some(rpc_error(id.clone(), -32602, "parameter 'path' must not be empty"));
                }
                let start_line = args
                    .get("offset")
                    .or_else(|| args.get("start_line"))
                    .and_then(Value::as_u64)
                    .and_then(|v| usize::try_from(v).ok());
                let limit = args
                    .get("limit")
                    .and_then(Value::as_u64)
                    .and_then(|v| usize::try_from(v).ok());
                let end_line = args
                    .get("end_line")
                    .and_then(Value::as_u64)
                    .and_then(|v| usize::try_from(v).ok());
                let delta_sess = args
                    .get("session_id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty());
                let delta_only = args
                    .get("delta_only")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);

                let resolved = match ctx.scope.resolve(path) {
                    Ok(p) => p,
                    Err(e) => return Some(record_and_reply_err(state, id, name, route_label, req_path, auth_us, start, session_id, args, bytes_in, "blocked", &e.to_string()).await),
                };
                let rel = relative_display(ctx.scope.base_dir(), &resolved);
                if let Err(e) = check_path_access(&rel, ctx.sensitive_mode)
                    .and_then(|_| check_path_access(&resolved.to_string_lossy(), ctx.sensitive_mode))
                {
                    return Some(record_and_reply_err(state, id, name, route_label, Some(rel), auth_us, start, session_id, args, bytes_in, "blocked", &e.to_string()).await);
                }

                let meta = match tokio::fs::metadata(&resolved).await {
                    Ok(m) => m,
                    Err(e) => return Some(record_and_reply_err(state, id, name, route_label, Some(rel), auth_us, start, session_id, args, bytes_in, "error", &e.to_string()).await),
                };
                if !meta.is_file() {
                    return Some(record_and_reply_err(state, id, name, route_label, Some(rel.clone()), auth_us, start, session_id, args, bytes_in, "error", &format!("path is not a regular file: {rel}")).await);
                }

                let bytes = match tokio::fs::read(&resolved).await {
                    Ok(b) => b,
                    Err(e) => return Some(record_and_reply_err(state, id, name, route_label, Some(rel), auth_us, start, session_id, args, bytes_in, "error", &e.to_string()).await),
                };
                if let Some(bin) = sniff_binary(&bytes, &resolved, &rel) {
                    let meta_json = serde_json::to_string_pretty(&bin).unwrap_or_else(|_| bin.message.clone());
                    Ok((meta_json, Some(rel), None, false, None))
                } else {
                    match String::from_utf8(bytes) {
                        Err(_) => Err(("error", format!("file is not valid UTF-8: {rel}"))),
                        Ok(raw) => {
                            let is_full_read = start_line.is_none() && end_line.is_none() && limit.is_none();
                            let redacted_full = redact_secrets(&raw, ctx.sensitive_mode);
                            if delta_only && is_full_read {
                                if let (Some(delta), Some(sess)) = (&ctx.delta, delta_sess) {
                                    match delta.check_and_update(sess, resolved.clone(), &rel, &redacted_full, true) {
                                        DeltaResult::Unchanged { hash, .. } => {
                                            return Some(record_and_reply_ok(
                                                state,
                                                id,
                                                name,
                                                route_label,
                                                Some(rel.clone()),
                                                auth_us,
                                                start,
                                                session_id,
                                                args,
                                                bytes_in,
                                                format!("# {rel} [UNCHANGED blake3:{}]", &hash[..12.min(hash.len())]),
                                                None,
                                                None,
                                                true,
                                            ).await);
                                        }
                                        DeltaResult::Diff { diff, bytes_saved, .. } => {
                                            return Some(record_and_reply_ok(
                                                state,
                                                id,
                                                name,
                                                route_label,
                                                Some(rel.clone()),
                                                auth_us,
                                                start,
                                                session_id,
                                                args,
                                                bytes_in,
                                                format!("# {rel} [DELTA saved {bytes_saved} bytes]\n{diff}"),
                                                None,
                                                None,
                                                true,
                                            ).await);
                                        }
                                        DeltaResult::Full { .. } => {}
                                    }
                                }
                            } else if is_full_read {
                                if let (Some(delta), Some(sess)) = (&ctx.delta, delta_sess) {
                                    let _ = delta.check_and_update(sess, resolved.clone(), &rel, &redacted_full, false);
                                }
                            }

                            let numbered = start_line.is_some() || end_line.is_some() || limit.is_some();
                            match paginate_read(&redacted_full, &rel, start_line, limit, end_line, &caps, numbered) {
                                Ok(page) => Ok((page.text, Some(rel), None, false, None)),
                                Err(err) => Err(("error", err)),
                            }
                        }
                    }
                }
            }
            "write_file" => {
                if ctx.read_only {
                    return None;
                }
                if let Some(content) = args.get("content").and_then(Value::as_str) {
                    let allow_large = args
                        .get("allow_large_write")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let display = req_path.as_deref().unwrap_or("file");
                    if let Err(err) = check_write_line_limit(content, display, &caps, allow_large) {
                        Err(("error", err))
                    } else {
                        // Delegate valid writes to wire_tools to reuse Guard/Undo/Delta/Index logic.
                        return None;
                    }
                } else {
                    return None;
                }
            }
            "list_dir" => {
                let path = args.get("path").and_then(Value::as_str).unwrap_or(".");
                let max_entries = args
                    .get("max_entries")
                    .and_then(Value::as_u64)
                    .and_then(|v| usize::try_from(v).ok());
                let max_depth = args
                    .get("max_depth")
                    .and_then(Value::as_u64)
                    .and_then(|v| usize::try_from(v).ok());
                let show_hidden = args
                    .get("show_hidden")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let resolved = match ctx.scope.resolve(path) {
                    Ok(p) => p,
                    Err(e) => return Some(record_and_reply_err(state, id, name, route_label, req_path, auth_us, start, session_id, args, bytes_in, "blocked", &e.to_string()).await),
                };
                let rel = relative_display(ctx.scope.base_dir(), &resolved);
                let meta = match tokio::fs::metadata(&resolved).await {
                    Ok(m) => m,
                    Err(e) => return Some(record_and_reply_err(state, id, name, route_label, Some(rel), auth_us, start, session_id, args, bytes_in, "error", &e.to_string()).await),
                };
                if !meta.is_dir() {
                    return Some(record_and_reply_err(state, id, name, route_label, Some(rel.clone()), auth_us, start, session_id, args, bytes_in, "error", &format!("path is not a directory: {rel}")).await);
                }
                let base_dir = ctx.scope.base_dir().to_path_buf();
                let rel_clone = rel.clone();
                let mode = ctx.sensitive_mode;
                let res = tokio::task::spawn_blocking(move || {
                    list_dir_capped(
                        &resolved,
                        &base_dir,
                        &rel_clone,
                        max_depth,
                        max_entries,
                        show_hidden,
                        mode,
                        &caps,
                    )
                })
                .await;
                match res {
                    Ok(Ok(listing)) => {
                        let text = serde_json::to_string_pretty(&listing).unwrap_or_else(|_| "{}".to_string());
                        Ok((text, Some(rel), None, false, None))
                    }
                    Ok(Err(e)) => Err(("error", e.to_string())),
                    Err(e) => Err(("error", format!("list_dir task failed: {e}"))),
                }
            }
            "edit_file" => {
                let Some(path) = args.get("path").and_then(Value::as_str) else {
                    return Some(rpc_error(id.clone(), -32602, "missing string parameter 'path'"));
                };
                let Some(old_text) = args
                    .get("old_text")
                    .or_else(|| args.get("old_str"))
                    .and_then(Value::as_str)
                else {
                    return Some(rpc_error(id.clone(), -32602, "missing string parameter 'old_str' / 'old_text'"));
                };
                let Some(new_text) = args
                    .get("new_text")
                    .or_else(|| args.get("new_str"))
                    .and_then(Value::as_str)
                else {
                    return Some(rpc_error(id.clone(), -32602, "missing string parameter 'new_str' / 'new_text'"));
                };
                let replace_all = args.get("replace_all").and_then(Value::as_bool);
                let expected_replacements = args
                    .get("expected_replacements")
                    .and_then(Value::as_u64)
                    .and_then(|v| usize::try_from(v).ok());
                let similarity_threshold = args
                    .get("similarity_threshold")
                    .and_then(Value::as_f64)
                    .map(|v| v as f32);
                let dry_run = args
                    .get("dry_run")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);

                let hunk = EditHunk {
                    path: path.to_string(),
                    old_text: old_text.to_string(),
                    new_text: new_text.to_string(),
                    expected_replacements,
                    similarity_threshold,
                    replace_all,
                };
                let env = BatchEditEnv {
                    scope: &ctx.scope,
                    sensitive_mode: ctx.sensitive_mode,
                    read_only: ctx.read_only,
                    route_label,
                    undo: ctx.undo.as_ref(),
                    guard: ctx.guard.as_ref(),
                    delta: ctx.delta.as_ref(),
                    index: ctx.index.as_ref(),
                };
                match execute_batch_edit(&env, &[hunk], dry_run, "edit_file").await {
                    Ok(report) => {
                        let first = report.files.first();
                        let undo_id = report.batch_undo_id.clone();
                        let udiff = first.map(|f| f.unified_diff.clone());
                        let text = serde_json::to_string_pretty(&report)
                            .unwrap_or_else(|_| "{}".to_string());
                        Ok((text, Some(path.to_string()), undo_id, false, udiff))
                    }
                    Err(err) => Err((edit_err_status(&err), err.to_structured_message())),
                }
            }
            "edit_batch" => {
                let Some(edits_val) = args.get("edits") else {
                    return Some(rpc_error(id.clone(), -32602, "missing required array parameter 'edits'"));
                };
                let edits: Vec<EditHunk> = match serde_json::from_value(edits_val.clone()) {
                    Ok(v) => v,
                    Err(err) => {
                        return Some(rpc_error(id.clone(), -32602, &format!("invalid 'edits' array: {err}")));
                    }
                };
                let dry_run = args
                    .get("dry_run")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let env = BatchEditEnv {
                    scope: &ctx.scope,
                    sensitive_mode: ctx.sensitive_mode,
                    read_only: ctx.read_only,
                    route_label,
                    undo: ctx.undo.as_ref(),
                    guard: ctx.guard.as_ref(),
                    delta: ctx.delta.as_ref(),
                    index: ctx.index.as_ref(),
                };
                match execute_batch_edit(&env, &edits, dry_run, "edit_batch").await {
                    Ok(report) => {
                        let undo_id = report.batch_undo_id.clone();
                        let text = serde_json::to_string_pretty(&report)
                            .unwrap_or_else(|_| "{}".to_string());
                        Ok((text, None, undo_id, false, None))
                    }
                    Err(err) => Err((edit_err_status(&err), err.to_structured_message())),
                }
            }
            _ => return None,
        };

    Some(match outcome {
        Ok((text, path, snapshot_id, cache_hit, diff)) => {
            record_and_reply_ok(
                state,
                id,
                name,
                route_label,
                path.or(req_path),
                auth_us,
                start,
                session_id,
                args,
                bytes_in,
                text,
                snapshot_id,
                diff,
                cache_hit,
            )
            .await
        }
        Err((status, msg)) => {
            record_and_reply_err(
                state,
                id,
                name,
                route_label,
                req_path,
                auth_us,
                start,
                session_id,
                args,
                bytes_in,
                status,
                &msg,
            )
            .await
        }
    })
}

fn edit_err_status(err: &EditError) -> &'static str {
    err.audit_status()
}

#[allow(clippy::too_many_arguments)]
async fn record_and_reply_ok(
    state: &AppState,
    id: &Value,
    name: &str,
    route_label: &str,
    path: Option<String>,
    auth_us: u64,
    start: Instant,
    session_id: &str,
    args: &Value,
    bytes_in: u64,
    text: String,
    snapshot_id: Option<String>,
    diff: Option<String>,
    cache_hit: bool,
) -> Value {
    let exec_us = start.elapsed().as_micros() as u64;
    let bytes_out = text.len() as u64;
    state.events.record_audit(AuditEvent::new(
        name,
        route_label,
        path,
        exec_us / 1000,
        "ok",
        None,
        snapshot_id,
        diff,
    ));
    let _ = state
        .tracer
        .record(TraceSpan {
            seq: 0,
            timestamp: chrono::Utc::now(),
            session_id: session_id.to_string(),
            route: Some(route_label.to_string()),
            target_node: None,
            tool: name.to_string(),
            args: args.clone(),
            status: "ok".to_string(),
            total_us: auth_us + exec_us,
            auth_us,
            guard_us: 0,
            exec_us,
            bytes_in,
            bytes_out,
            cache_hit,
        })
        .await;
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": {
            "content": [{ "type": "text", "text": text }],
            "isError": false,
        }
    })
}

#[allow(clippy::too_many_arguments)]
async fn record_and_reply_err(
    state: &AppState,
    id: &Value,
    name: &str,
    route_label: &str,
    path: Option<String>,
    auth_us: u64,
    start: Instant,
    session_id: &str,
    args: &Value,
    bytes_in: u64,
    status: &str,
    message: &str,
) -> Value {
    let exec_us = start.elapsed().as_micros() as u64;
    state.events.record_audit(AuditEvent::new(
        name,
        route_label,
        path,
        exec_us / 1000,
        status,
        Some(message.to_string()),
        None,
        None,
    ));
    let _ = state
        .tracer
        .record(TraceSpan {
            seq: 0,
            timestamp: chrono::Utc::now(),
            session_id: session_id.to_string(),
            route: Some(route_label.to_string()),
            target_node: None,
            tool: name.to_string(),
            args: args.clone(),
            status: status.to_string(),
            total_us: auth_us + exec_us,
            auth_us,
            guard_us: 0,
            exec_us,
            bytes_in,
            bytes_out: 0,
            cache_hit: false,
        })
        .await;
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": {
            "content": [{ "type": "text", "text": message }],
            "isError": true,
        }
    })
}

fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;
    use wire_auth::AuthStore;
    use wire_core::{RouteConfig, SensitiveMode, UndoStore, WireConfig};

    fn test_state(root: &std::path::Path) -> AppState {
        let mut config = WireConfig {
            default_root: root.to_path_buf(),
            sensitive_mode: SensitiveMode::Strict,
            ..WireConfig::default()
        };
        config.routes.insert(
            "ro".to_string(),
            RouteConfig {
                path: root.to_path_buf(),
                read_only: true,
                sandbox: true,
                sensitive_mode: None,
                description: None,
            },
        );
        let auth =
            Arc::new(AuthStore::open(&root.join("master.key"), &root.join("vault.enc")).unwrap());
        let undo = Arc::new(UndoStore::new(root.join("history")));
        AppState::new(config, root.join("config.json"), auth, undo)
    }

    #[tokio::test]
    async fn initialize_and_cached_tools_list() {
        let dir = tempdir().unwrap();
        let state = test_state(dir.path());
        let ctx = ToolContext::basic(
            AccessScope::Jailed {
                slug: "ro".to_string(),
                root: dir.path().to_path_buf(),
            },
            SensitiveMode::Strict,
            true,
        );

        let init_req = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {}
        });
        let resp = handle_mcp_rpc(&state, &init_req, "d/ro", ctx.clone(), 0, None).await;
        assert_eq!(resp.status(), StatusCode::OK);

        let list_req = json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/list",
        });
        let resp = handle_mcp_rpc(&state, &list_req, "d/ro", ctx, 0, None).await;
        assert_eq!(resp.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn notification_returns_accepted() {
        let dir = tempdir().unwrap();
        let state = test_state(dir.path());
        let ctx = ToolContext::basic(
            AccessScope::Global {
                root: dir.path().to_path_buf(),
                allow_all_partitions: false,
            },
            SensitiveMode::Strict,
            false,
        );

        let req = json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        });
        let resp = handle_mcp_rpc(&state, &req, "global", ctx, 0, None).await;
        assert_eq!(resp.status(), StatusCode::ACCEPTED);
    }

    #[tokio::test]
    async fn tool_call_reads_file_blocks_escape_and_records_audit() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("hello.txt"), "world\n").unwrap();
        let state = test_state(dir.path());
        let ctx = ToolContext::basic(
            AccessScope::Jailed {
                slug: "test".to_string(),
                root: dir.path().to_path_buf(),
            },
            SensitiveMode::Strict,
            true,
        );

        let ok = dispatch_tool_call(
            &state,
            json!(1),
            &json!({ "name": "read_file", "arguments": { "path": "hello.txt" } }),
            "d/test",
            &ctx,
            0,
            None,
        )
        .await;
        assert_eq!(ok["result"]["isError"], false);
        assert!(ok["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("world"));

        let escaped = dispatch_tool_call(
            &state,
            json!(2),
            &json!({ "name": "read_file", "arguments": { "path": "../etc/passwd" } }),
            "d/test",
            &ctx,
            0,
            None,
        )
        .await;
        assert_eq!(escaped["result"]["isError"], true);
        assert_eq!(state.events.total_requests(), 2);
    }
}
