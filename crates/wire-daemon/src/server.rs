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
use std::time::Instant;
use wire_core::{AccessScope, AuditEvent};
use wire_tools::{call_tool_detailed, ToolContext, ToolError};

const MCP_PROTOCOL_VERSION: &str = "2025-03-26";

pub fn build_mcp_router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/health", get(health_handler))
        .route("/mcp", post(mcp_global_handler))
        .route("/mcp/d/{slug}", post(mcp_route_handler))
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
    if let Some(resp) = authorize_request(&state, &headers, &query, None, "global") {
        return resp;
    }

    let cfg = state.config.read().await.clone();
    let ctx = ToolContext {
        scope: AccessScope::Global {
            root: cfg.default_root,
            allow_all_partitions: cfg.allow_all_partitions,
        },
        sensitive_mode: cfg.sensitive_mode,
        read_only: false,
        route_label: "global".to_string(),
        undo: Some(Arc::clone(&state.undo)),
        guard: Some(Arc::clone(&state.guard)),
        shells: Some(Arc::clone(&state.shells)),
        tasks: Some(Arc::clone(&state.tasks)),
        system: Some(state.system.clone()),
    };
    handle_mcp_rpc(&state, &body, "global", ctx).await
}

async fn mcp_route_handler(
    State(state): State<Arc<AppState>>,
    Path(slug): Path<String>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Response {
    let required_scope = format!("d/{slug}");
    if let Some(resp) =
        authorize_request(&state, &headers, &query, Some(&required_scope), &required_scope)
    {
        return resp;
    }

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
        route_label: required_scope.clone(),
        undo: Some(Arc::clone(&state.undo)),
        guard: Some(Arc::clone(&state.guard)),
        shells: Some(Arc::clone(&state.shells)),
        tasks: Some(Arc::clone(&state.tasks)),
        system: Some(state.system.clone()),
    };
    handle_mcp_rpc(&state, &body, &required_scope, ctx).await
}

fn authorize_request(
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

    let token = extract_token(headers, query);
    let Some(token) = token else {
        return Some(unauthorized_response(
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

fn unauthorized_response(message: &str) -> Response {
    (
        StatusCode::UNAUTHORIZED,
        [(header::WWW_AUTHENTICATE, "Bearer realm=\"wire\"")],
        Json(json!({ "error": message })),
    )
        .into_response()
}

async fn handle_mcp_rpc(
    state: &AppState,
    body: &Value,
    route_label: &str,
    ctx: ToolContext,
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
        let result_bytes = state.cached_tools_bytes(ctx.read_only);
        let mut buf = Vec::with_capacity(32 + id_bytes.len() + result_bytes.len());
        buf.extend_from_slice(br#"{"jsonrpc":"2.0","id":"#);
        buf.extend_from_slice(&id_bytes);
        buf.extend_from_slice(br#","result":"#);
        buf.extend_from_slice(result_bytes);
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
        "tools/call" => dispatch_tool_call(state, id, params, route_label, &ctx).await,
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
) -> Value {
    let Some(name) = params.get("name").and_then(Value::as_str) else {
        return rpc_error(id, -32602, "missing tool name in params.name");
    };
    let empty_args = json!({});
    let args = params.get("arguments").unwrap_or(&empty_args);
    let req_path = args
        .get("path")
        .and_then(Value::as_str)
        .map(str::to_string);

    let start = Instant::now();
    let result = call_tool_detailed(ctx, name, args).await;
    let latency_ms = start.elapsed().as_millis() as u64;

    match result {
        Ok(outcome) => {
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
                sensitive_mode: None,
                description: None,
            },
        );
        let auth = Arc::new(
            AuthStore::open(&root.join("master.key"), &root.join("vault.enc")).unwrap(),
        );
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
        let resp = handle_mcp_rpc(&state, &init_req, "d/ro", ctx.clone()).await;
        assert_eq!(resp.status(), StatusCode::OK);

        let list_req = json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/list",
        });
        let resp = handle_mcp_rpc(&state, &list_req, "d/ro", ctx).await;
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
        let resp = handle_mcp_rpc(&state, &req, "global", ctx).await;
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
        )
        .await;
        assert_eq!(escaped["result"]["isError"], true);
        assert_eq!(state.events.total_requests(), 2);
    }
}
