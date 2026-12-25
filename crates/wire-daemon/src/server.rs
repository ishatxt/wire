use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Instant;
use wire_core::{AccessScope, WireConfig};
use wire_tools::{cached_tools_value, call_tool, ToolContext, ToolError};

const MCP_PROTOCOL_VERSION: &str = "2025-03-26";

pub struct AppState {
    pub config: WireConfig,
    pub started_at: Instant,
    tools_rw: &'static Value,
    tools_ro: &'static Value,
}

impl AppState {
    pub fn new(config: WireConfig) -> Self {
        Self {
            config,
            started_at: Instant::now(),
            // Pre-warm cached tool schemas so `tools/list` responds instantaneously.
            tools_rw: cached_tools_value(false),
            tools_ro: cached_tools_value(true),
        }
    }

    pub fn cached_tools(&self, read_only: bool) -> &'static Value {
        if read_only {
            self.tools_ro
        } else {
            self.tools_rw
        }
    }
}

pub fn build_router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/health", get(health_handler))
        .route("/mcp", post(mcp_global_handler))
        .route("/mcp/d/{slug}", post(mcp_route_handler))
        .with_state(state)
}

async fn health_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    Json(json!({
        "status": "ok",
        "name": "wire",
        "version": env!("CARGO_PKG_VERSION"),
        "uptime_secs": state.started_at.elapsed().as_secs(),
        "routes": state.config.routes.len(),
        "sensitive_mode": state.config.sensitive_mode,
    }))
}

async fn mcp_global_handler(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Response {
    let ctx = ToolContext {
        scope: AccessScope::Global {
            root: state.config.default_root.clone(),
            allow_all_partitions: state.config.allow_all_partitions,
        },
        sensitive_mode: state.config.sensitive_mode,
        read_only: false,
    };
    handle_mcp_rpc(&state, &body, "global", ctx).await
}

async fn mcp_route_handler(
    State(state): State<Arc<AppState>>,
    Path(slug): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    let Some(route) = state.config.routes.get(&slug) else {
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
            root: route.path.clone(),
        },
        sensitive_mode: route.sensitive_mode.unwrap_or(state.config.sensitive_mode),
        read_only: route.read_only,
    };
    let label = format!("d/{slug}");
    handle_mcp_rpc(&state, &body, &label, ctx).await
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

    let payload = match method {
        "initialize" => json!({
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
                    "wire stateless MCP controller. Route: {route_label}. Read-only: {}. Sensitive mode: {:?}.",
                    ctx.read_only,
                    ctx.sensitive_mode
                ),
            }
        }),
        "ping" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {}
        }),
        "tools/list" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": state.cached_tools(ctx.read_only),
        }),
        "tools/call" => dispatch_tool_call(id, params, &ctx).await,
        other => rpc_error(id, -32601, &format!("method not found: {other}")),
    };

    (StatusCode::OK, Json(payload)).into_response()
}

async fn dispatch_tool_call(id: Value, params: &Value, ctx: &ToolContext) -> Value {
    let Some(name) = params.get("name").and_then(Value::as_str) else {
        return rpc_error(id, -32602, "missing tool name in params.name");
    };
    let empty_args = json!({});
    let args = params.get("arguments").unwrap_or(&empty_args);

    match call_tool(ctx, name, args).await {
        Ok(text) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "content": [{ "type": "text", "text": text }],
                "isError": false,
            }
        }),
        Err(ToolError::UnknownTool(tool)) => {
            rpc_error(id, -32602, &format!("unknown tool: {tool}"))
        }
        Err(err) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "content": [{ "type": "text", "text": err.to_string() }],
                "isError": true,
            }
        }),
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
    use wire_core::{RouteConfig, SensitiveMode};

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
        AppState::new(config)
    }

    #[tokio::test]
    async fn initialize_and_cached_tools_list() {
        let dir = tempdir().unwrap();
        let state = test_state(dir.path());
        let ctx = ToolContext {
            scope: AccessScope::Jailed {
                slug: "ro".to_string(),
                root: dir.path().to_path_buf(),
            },
            sensitive_mode: SensitiveMode::Strict,
            read_only: true,
        };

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
        let ctx = ToolContext {
            scope: AccessScope::Global {
                root: dir.path().to_path_buf(),
                allow_all_partitions: false,
            },
            sensitive_mode: SensitiveMode::Strict,
            read_only: false,
        };

        let req = json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        });
        let resp = handle_mcp_rpc(&state, &req, "global", ctx).await;
        assert_eq!(resp.status(), StatusCode::ACCEPTED);
    }

    #[tokio::test]
    async fn tool_call_reads_file_and_blocks_escape() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("hello.txt"), "world\n").unwrap();
        let ctx = ToolContext {
            scope: AccessScope::Jailed {
                slug: "test".to_string(),
                root: dir.path().to_path_buf(),
            },
            sensitive_mode: SensitiveMode::Strict,
            read_only: true,
        };

        let ok = dispatch_tool_call(
            json!(1),
            &json!({ "name": "read_file", "arguments": { "path": "hello.txt" } }),
            &ctx,
        )
        .await;
        assert_eq!(ok["result"]["isError"], false);
        assert!(ok["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("world"));

        let escaped = dispatch_tool_call(
            json!(2),
            &json!({ "name": "read_file", "arguments": { "path": "../etc/passwd" } }),
            &ctx,
        )
        .await;
        assert_eq!(escaped["result"]["isError"], true);
    }
}
