mod diff;
mod fs_ops;
pub mod git;
mod search;
pub mod shell;
pub mod system;
pub mod tasks;
pub mod trim;

use serde_json::{json, Value};
use std::sync::{Arc, OnceLock};
use thiserror::Error;
use wire_core::{
    check_path_access, redact_secrets, relative_display, AccessScope, DeltaCache, GuardController,
    JailError, SecretError, SensitiveMode, UndoStore,
};
use wire_index::{
    extract_symbols, format_ast_map, read_symbol_span, replace_symbol_body, HybridIndex,
    IndexManager,
};

pub use diff::unified_diff;
pub use fs_ops::{
    atomic_write, edit_file, edit_file_detailed, list_dir, read_file, read_file_with_delta,
    write_file, write_file_detailed,
};
pub use git::{git_branch, git_commit, git_diff, git_status, validate_commit_args};
pub use search::{glob_files, search_files, SearchParams};
pub use shell::{parse_sentinel_line, ShellOutput, WarmShellPool};
pub use system::{
    clipboard_read, clipboard_write, ProcessSnapshot, SystemMonitor, SystemStatsSnapshot,
};
pub use tasks::{TaskManager, TaskStatus, TaskView};
pub use trim::trim_output;

#[derive(Debug, Error)]
pub enum ToolError {
    #[error("{0}")]
    Jail(#[from] JailError),
    #[error("{0}")]
    Secret(#[from] SecretError),
    #[error("route is read-only; write operations are disabled")]
    ReadOnly,
    #[error("action denied: {0}")]
    Denied(String),
    #[error("unknown tool: {0}")]
    UnknownTool(String),
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Internal(String),
}

#[derive(Debug, Clone)]
pub struct ToolOutcome {
    pub text: String,
    pub path: Option<String>,
    pub snapshot_id: Option<String>,
    pub diff: Option<String>,
    pub cache_hit: bool,
}

#[derive(Clone)]
pub struct ToolContext {
    pub scope: AccessScope,
    pub sensitive_mode: SensitiveMode,
    pub read_only: bool,
    pub sandbox: bool,
    pub route_label: String,
    pub undo: Option<Arc<UndoStore>>,
    pub guard: Option<Arc<GuardController>>,
    pub shells: Option<Arc<WarmShellPool>>,
    pub tasks: Option<Arc<TaskManager>>,
    pub system: Option<SystemMonitor>,
    pub index: Option<Arc<IndexManager>>,
    pub delta: Option<Arc<DeltaCache>>,
}

impl ToolContext {
    pub fn basic(scope: AccessScope, sensitive_mode: SensitiveMode, read_only: bool) -> Self {
        let route_label = scope
            .slug()
            .map(|s| format!("d/{s}"))
            .unwrap_or_else(|| "global".to_string());
        Self {
            scope,
            sensitive_mode,
            read_only,
            sandbox: false,
            route_label,
            undo: None,
            guard: None,
            shells: None,
            tasks: None,
            system: None,
            index: None,
            delta: None,
        }
    }
}

fn tool_def(name: &str, description: &str, input_schema: Value) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": input_schema,
    })
}

fn build_all_tools() -> Vec<Value> {
    vec![
        tool_def(
            "read_file",
            "Read a UTF-8 file inside the workspace with optional 1-based line range and automatic truncation.",
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "File path (relative to root or absolute within jail)." },
                    "start_line": { "type": "integer", "minimum": 1, "description": "Optional 1-based starting line." },
                    "end_line": { "type": "integer", "minimum": 1, "description": "Optional 1-based inclusive ending line." },
                    "session_id": { "type": "string", "description": "Optional session key enabling BLAKE3 delta context caching." },
                    "delta_only": { "type": "boolean", "default": false, "description": "Return only a unified diff or unchanged marker if previously read in this session." }
                },
                "required": ["path"]
            }),
        ),
        tool_def(
            "edit_file",
            "Exact-match search-and-replace returning a compact unified diff (atomic write).",
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Target file path." },
                    "old_str": { "type": "string", "description": "Exact text to replace." },
                    "new_str": { "type": "string", "description": "Replacement text." },
                    "replace_all": { "type": "boolean", "default": false, "description": "Replace all occurrences instead of requiring a unique match." }
                },
                "required": ["path", "old_str", "new_str"]
            }),
        ),
        tool_def(
            "write_file",
            "Atomically write a file (temp file + rename), creating parent directories if needed.",
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Target file path." },
                    "content": { "type": "string", "description": "Full UTF-8 file contents." }
                },
                "required": ["path", "content"]
            }),
        ),
        tool_def(
            "list_dir",
            "List directory entries respecting .gitignore.",
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "default": ".", "description": "Directory path." },
                    "max_entries": { "type": "integer", "default": 200, "minimum": 1, "maximum": 2000 },
                    "show_hidden": { "type": "boolean", "default": false }
                }
            }),
        ),
        tool_def(
            "search_files",
            "Parallel ripgrep-speed text search respecting .gitignore and skipping binary/sensitive files.",
            json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Literal text or regex pattern to find." },
                    "path": { "type": "string", "default": ".", "description": "Directory or file to search." },
                    "case_sensitive": { "type": "boolean", "default": false },
                    "regex": { "type": "boolean", "default": false, "description": "Interpret query as a regular expression." },
                    "glob": { "type": "string", "description": "Optional glob filter (e.g. '*.rs')." },
                    "max_results": { "type": "integer", "default": 100, "minimum": 1, "maximum": 500 }
                },
                "required": ["query"]
            }),
        ),
        tool_def(
            "glob_files",
            "Fast file path pattern matching respecting .gitignore and skipping sensitive files.",
            json!({
                "type": "object",
                "properties": {
                    "pattern": { "type": "string", "description": "Glob pattern (e.g. '**/*.rs', 'Cargo.toml')." },
                    "path": { "type": "string", "default": ".", "description": "Base directory to scan." },
                    "max_results": { "type": "integer", "default": 200, "minimum": 1, "maximum": 2000 }
                },
                "required": ["pattern"]
            }),
        ),
        tool_def(
            "run_shell",
            "Execute a fast command inside a persistent warm shell scoped to this route (output capped to 16 KiB).",
            json!({
                "type": "object",
                "properties": {
                    "command": { "type": "string", "description": "Shell command to run." },
                    "timeout_secs": { "type": "integer", "minimum": 1, "maximum": 300, "default": 30 }
                },
                "required": ["command"]
            }),
        ),
        tool_def(
            "run_task",
            "Spawn a long-running background command immediately without blocking HTTP requests.",
            json!({
                "type": "object",
                "properties": {
                    "command": { "type": "string", "description": "Command to execute asynchronously." }
                },
                "required": ["command"]
            }),
        ),
        tool_def(
            "task_status",
            "Check status, elapsed time, exit code, and recent output for a background task.",
            json!({
                "type": "object",
                "properties": {
                    "task_id": { "type": "string", "description": "Task identifier returned by run_task." },
                    "tail_lines": { "type": "integer", "minimum": 1, "maximum": 500, "default": 100 }
                },
                "required": ["task_id"]
            }),
        ),
        tool_def(
            "task_cancel",
            "Kill a running background task and mark it cancelled.",
            json!({
                "type": "object",
                "properties": {
                    "task_id": { "type": "string", "description": "Task identifier to cancel." }
                },
                "required": ["task_id"]
            }),
        ),
        tool_def(
            "list_tasks",
            "List active and recent background tasks.",
            json!({
                "type": "object",
                "properties": {}
            }),
        ),
        tool_def(
            "system_stats",
            "Return live OS info, CPU %, core count, RAM usage, uptime, and top 8 processes.",
            json!({
                "type": "object",
                "properties": {}
            }),
        ),
        tool_def(
            "clipboard_read",
            "Read plain text from the host clipboard (gracefully fails on headless hosts).",
            json!({
                "type": "object",
                "properties": {}
            }),
        ),
        tool_def(
            "clipboard_write",
            "Write plain text to the host clipboard (respects read-only and guarded mode).",
            json!({
                "type": "object",
                "properties": {
                    "text": { "type": "string", "description": "Plain text to copy to clipboard." }
                },
                "required": ["text"]
            }),
        ),
        tool_def(
            "git_status",
            "Return compact git branch, ahead/behind, staged, unstaged, and untracked summary.",
            json!({
                "type": "object",
                "properties": {}
            }),
        ),
        tool_def(
            "git_diff",
            "Return trimmed git diff for the repo or a specific path (staged optional).",
            json!({
                "type": "object",
                "properties": {
                    "staged": { "type": "boolean", "default": false, "description": "Inspect staged changes (--cached)." },
                    "path": { "type": "string", "description": "Optional file or folder path." }
                }
            }),
        ),
        tool_def(
            "git_branch",
            "List branches, or create/switch branch (write gated on read-only/guarded routes).",
            json!({
                "type": "object",
                "properties": {
                    "name": { "type": "string", "description": "Branch name to switch to or create." },
                    "create": { "type": "boolean", "default": false, "description": "Create branch (-b) if true." }
                }
            }),
        ),
        tool_def(
            "git_commit",
            "Stage specified paths (or '.') and commit. Strictly blocks --amend and --force.",
            json!({
                "type": "object",
                "properties": {
                    "message": { "type": "string", "description": "Commit message." },
                    "paths": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Optional list of paths to stage (defaults to '.')."
                    }
                },
                "required": ["message"]
            }),
        ),
        tool_def(
            "search_hybrid",
            "Pure-Rust hybrid search combining BM25 lexical ranking with 256-dim i8 vector similarity.",
            json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Natural language or symbol query." },
                    "top_k": { "type": "integer", "default": 8, "minimum": 1, "maximum": 30 }
                },
                "required": ["query"]
            }),
        ),
        tool_def(
            "ast_map",
            "Return a token-compressed structural symbol skeleton (~85% smaller) for a source file.",
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Source file path." }
                },
                "required": ["path"]
            }),
        ),
        tool_def(
            "read_symbol",
            "Extract the exact line span for a named function, struct, class, enum, trait, or method.",
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Source file path." },
                    "symbol": { "type": "string", "description": "Symbol name to read." }
                },
                "required": ["path", "symbol"]
            }),
        ),
        tool_def(
            "edit_symbol",
            "Replace a named symbol's exact line span atomically with Guard approval, Undo snapshot, and unified diff.",
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Source file path." },
                    "symbol": { "type": "string", "description": "Symbol name to replace." },
                    "new_body": { "type": "string", "description": "Complete replacement text for the symbol span." }
                },
                "required": ["path", "symbol", "new_body"]
            }),
        ),
    ]
}

fn is_write_tool(name: &str) -> bool {
    matches!(
        name,
        "write_file"
            | "edit_file"
            | "edit_symbol"
            | "run_shell"
            | "run_task"
            | "clipboard_write"
            | "git_commit"
    )
}

/// Return the cached MCP `tools` array for instant zero-allocation `tools/list` responses.
pub fn cached_tools_value(read_only: bool) -> &'static Value {
    static RW_CACHE: OnceLock<Value> = OnceLock::new();
    static RO_CACHE: OnceLock<Value> = OnceLock::new();

    if read_only {
        RO_CACHE.get_or_init(|| {
            let filtered: Vec<Value> = build_all_tools()
                .into_iter()
                .filter(|t| {
                    !t.get("name")
                        .and_then(Value::as_str)
                        .is_some_and(is_write_tool)
                })
                .collect();
            json!({ "tools": filtered })
        })
    } else {
        RW_CACHE.get_or_init(|| json!({ "tools": build_all_tools() }))
    }
}

pub fn list_tools(read_only: bool) -> Vec<Value> {
    cached_tools_value(read_only)
        .get("tools")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

pub async fn call_tool(ctx: &ToolContext, name: &str, args: &Value) -> Result<String, ToolError> {
    Ok(call_tool_detailed(ctx, name, args).await?.text)
}

pub async fn call_tool_detailed(
    ctx: &ToolContext,
    name: &str,
    args: &Value,
) -> Result<ToolOutcome, ToolError> {
    match name {
        "read_file" => {
            let path = req_str(args, "path")?;
            let start_line = opt_usize(args, "start_line");
            let end_line = opt_usize(args, "end_line");
            let session_id = opt_str(args, "session_id");
            let delta_only = opt_bool(args, "delta_only", false);
            let (text, cache_hit) =
                read_file_with_delta(ctx, path, start_line, end_line, session_id, delta_only)
                    .await?;
            Ok(ToolOutcome {
                text,
                path: Some(path.to_string()),
                snapshot_id: None,
                diff: None,
                cache_hit,
            })
        }
        "edit_file" => {
            let path = req_str(args, "path")?;
            let old_str = req_str(args, "old_str")?;
            let new_str = req_str_allow_empty(args, "new_str")?;
            let replace_all = opt_bool(args, "replace_all", false);
            edit_file_detailed(ctx, path, old_str, new_str, replace_all).await
        }
        "write_file" => {
            let path = req_str(args, "path")?;
            let content = req_str_allow_empty(args, "content")?;
            write_file_detailed(ctx, path, content).await
        }
        "list_dir" => {
            let path = opt_str(args, "path").unwrap_or(".");
            let max_entries = opt_usize(args, "max_entries");
            let show_hidden = opt_bool(args, "show_hidden", false);
            let text = list_dir(ctx, path, max_entries, show_hidden).await?;
            Ok(ToolOutcome {
                text,
                path: Some(path.to_string()),
                snapshot_id: None,
                diff: None,
                cache_hit: false,
            })
        }
        "search_files" => {
            let query = req_str(args, "query")?;
            let path = opt_str(args, "path").unwrap_or(".");
            let params = SearchParams {
                query,
                path,
                case_sensitive: opt_bool(args, "case_sensitive", false),
                use_regex: opt_bool(args, "regex", false),
                max_results: opt_usize(args, "max_results"),
                glob: opt_str(args, "glob"),
            };
            let text = search_files(ctx, params).await?;
            Ok(ToolOutcome {
                text,
                path: Some(path.to_string()),
                snapshot_id: None,
                diff: None,
                cache_hit: false,
            })
        }
        "glob_files" => {
            let pattern = req_str(args, "pattern")?;
            let path = opt_str(args, "path").unwrap_or(".");
            let max_results = opt_usize(args, "max_results");
            let text = glob_files(ctx, pattern, path, max_results).await?;
            Ok(ToolOutcome {
                text,
                path: Some(path.to_string()),
                snapshot_id: None,
                diff: None,
                cache_hit: false,
            })
        }
        "run_shell" => {
            if ctx.read_only {
                return Err(ToolError::ReadOnly);
            }
            let command = req_str(args, "command")?;
            let timeout_secs = opt_usize(args, "timeout_secs").map(|v| v as u64);
            if let Some(guard) = &ctx.guard {
                guard
                    .request_approval(
                        "run_shell",
                        &ctx.route_label,
                        command,
                        "",
                        &format!("Run shell command: {command}"),
                    )
                    .await
                    .map_err(ToolError::Denied)?;
            }
            let pool = ctx
                .shells
                .as_ref()
                .ok_or_else(|| ToolError::Internal("warm shell pool unavailable".to_string()))?;
            let cwd = ctx.scope.resolve(".")?;
            let out = pool
                .run_with_sandbox(
                    &ctx.route_label,
                    &cwd,
                    command,
                    timeout_secs,
                    ctx.sensitive_mode,
                    ctx.sandbox,
                )
                .await
                .map_err(ToolError::Internal)?;
            Ok(ToolOutcome {
                text: out.format_text(),
                path: Some(command.to_string()),
                snapshot_id: None,
                diff: None,
                cache_hit: false,
            })
        }
        "run_task" => {
            if ctx.read_only {
                return Err(ToolError::ReadOnly);
            }
            let command = req_str(args, "command")?;
            if let Some(guard) = &ctx.guard {
                guard
                    .request_approval(
                        "run_task",
                        &ctx.route_label,
                        command,
                        "",
                        &format!("Spawn background task: {command}"),
                    )
                    .await
                    .map_err(ToolError::Denied)?;
            }
            let mgr = ctx
                .tasks
                .as_ref()
                .ok_or_else(|| ToolError::Internal("task manager unavailable".to_string()))?;
            let cwd = ctx.scope.resolve(".")?;
            let task_id = mgr
                .spawn_task_with_sandbox(
                    &ctx.route_label,
                    &cwd,
                    command,
                    ctx.sensitive_mode,
                    ctx.sandbox,
                )
                .await
                .map_err(ToolError::Internal)?;
            let body = json!({ "task_id": task_id, "status": "running" });
            Ok(ToolOutcome {
                text: body.to_string(),
                path: Some(command.to_string()),
                snapshot_id: None,
                diff: None,
                cache_hit: false,
            })
        }
        "task_status" => {
            let task_id = req_str(args, "task_id")?;
            let tail_lines = opt_usize(args, "tail_lines");
            let mgr = ctx
                .tasks
                .as_ref()
                .ok_or_else(|| ToolError::Internal("task manager unavailable".to_string()))?;
            let view = mgr
                .status(task_id, tail_lines)
                .await
                .ok_or_else(|| ToolError::InvalidInput(format!("task not found: {task_id}")))?;
            Ok(ToolOutcome {
                text: serde_json::to_string_pretty(&view)
                    .map_err(|e| ToolError::Internal(e.to_string()))?,
                path: Some(task_id.to_string()),
                snapshot_id: None,
                diff: None,
                cache_hit: false,
            })
        }
        "task_cancel" => {
            let task_id = req_str(args, "task_id")?;
            let mgr = ctx
                .tasks
                .as_ref()
                .ok_or_else(|| ToolError::Internal("task manager unavailable".to_string()))?;
            let status = mgr.cancel(task_id).await.map_err(ToolError::InvalidInput)?;
            Ok(ToolOutcome {
                text: json!({ "task_id": task_id, "status": status }).to_string(),
                path: Some(task_id.to_string()),
                snapshot_id: None,
                diff: None,
                cache_hit: false,
            })
        }
        "list_tasks" => {
            let mgr = ctx
                .tasks
                .as_ref()
                .ok_or_else(|| ToolError::Internal("task manager unavailable".to_string()))?;
            let views = mgr.list_tasks().await;
            Ok(ToolOutcome {
                text: serde_json::to_string_pretty(&json!({ "tasks": views }))
                    .map_err(|e| ToolError::Internal(e.to_string()))?,
                path: None,
                snapshot_id: None,
                diff: None,
                cache_hit: false,
            })
        }
        "system_stats" => {
            let monitor = ctx
                .system
                .as_ref()
                .ok_or_else(|| ToolError::Internal("system monitor unavailable".to_string()))?;
            let active_shells = ctx.shells.as_ref().map(|p| p.active_count()).unwrap_or(0);
            let snap = monitor.snapshot(active_shells);
            Ok(ToolOutcome {
                text: serde_json::to_string_pretty(&snap)
                    .map_err(|e| ToolError::Internal(e.to_string()))?,
                path: None,
                snapshot_id: None,
                diff: None,
                cache_hit: false,
            })
        }
        "clipboard_read" => {
            let text = clipboard_read().await.map_err(ToolError::Internal)?;
            Ok(ToolOutcome {
                text,
                path: None,
                snapshot_id: None,
                diff: None,
                cache_hit: false,
            })
        }
        "clipboard_write" => {
            if ctx.read_only {
                return Err(ToolError::ReadOnly);
            }
            let text = req_str_allow_empty(args, "text")?;
            if let Some(guard) = &ctx.guard {
                guard
                    .request_approval(
                        "clipboard_write",
                        &ctx.route_label,
                        "clipboard",
                        "",
                        &format!("Write {} bytes to host clipboard", text.len()),
                    )
                    .await
                    .map_err(ToolError::Denied)?;
            }
            clipboard_write(text.to_string())
                .await
                .map_err(ToolError::Internal)?;
            Ok(ToolOutcome {
                text: format!("copied {} bytes to clipboard", text.len()),
                path: Some("clipboard".to_string()),
                snapshot_id: None,
                diff: None,
                cache_hit: false,
            })
        }
        "git_status" => git_status(ctx).await,
        "git_diff" => {
            let staged = opt_bool(args, "staged", false);
            let path = opt_str(args, "path");
            git_diff(ctx, staged, path).await
        }
        "git_branch" => {
            let name = opt_str(args, "name");
            let create = opt_bool(args, "create", false);
            git_branch(ctx, name, create).await
        }
        "git_commit" => {
            let message = req_str(args, "message")?;
            let paths = args
                .get("paths")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            git_commit(ctx, message, &paths).await
        }
        "search_hybrid" => {
            let query = req_str(args, "query")?;
            let top_k = opt_usize(args, "top_k").unwrap_or(8).clamp(1, 30);
            let docs = collect_route_docs(ctx).await;
            let idx = HybridIndex::from_documents(&docs);
            let hits = idx.search(query, top_k);
            if hits.is_empty() {
                return Ok(ToolOutcome {
                    text: "no hybrid matches found".to_string(),
                    path: None,
                    snapshot_id: None,
                    diff: None,
                    cache_hit: false,
                });
            }
            let mut out = String::new();
            for h in hits {
                let snippet = redact_secrets(&h.snippet, ctx.sensitive_mode);
                out.push_str(&format!(
                    "### {}:{}..{} (score {:.3}, bm25 {:.3}, vec {:.3})\n{}\n\n",
                    h.path,
                    h.start_line,
                    h.end_line,
                    h.score,
                    h.bm25_score,
                    h.vector_score,
                    snippet
                ));
            }
            Ok(ToolOutcome {
                text: out.trim_end().to_string(),
                path: None,
                snapshot_id: None,
                diff: None,
                cache_hit: ctx.index.is_some(),
            })
        }
        "ast_map" => {
            let path = req_str(args, "path")?;
            let resolved = ctx.scope.resolve(path)?;
            let rel = relative_display(ctx.scope.base_dir(), &resolved);
            check_path_access(&rel, ctx.sensitive_mode)?;
            let raw = tokio::fs::read_to_string(&resolved).await?;
            let symbols = extract_symbols(&resolved, &raw);
            Ok(ToolOutcome {
                text: format_ast_map(&rel, &symbols),
                path: Some(rel),
                snapshot_id: None,
                diff: None,
                cache_hit: false,
            })
        }
        "read_symbol" => {
            let path = req_str(args, "path")?;
            let symbol = req_str(args, "symbol")?;
            let resolved = ctx.scope.resolve(path)?;
            let rel = relative_display(ctx.scope.base_dir(), &resolved);
            check_path_access(&rel, ctx.sensitive_mode)?;
            let raw = tokio::fs::read_to_string(&resolved).await?;
            let Some((sym, snippet)) = read_symbol_span(&resolved, &raw, symbol) else {
                return Err(ToolError::InvalidInput(format!(
                    "symbol '{symbol}' not found in {rel}"
                )));
            };
            let safe = redact_secrets(&snippet, ctx.sensitive_mode);
            Ok(ToolOutcome {
                text: format!(
                    "# {rel} :: {} {} [L{}-L{}]\n{safe}",
                    sym.kind.as_str(),
                    sym.name,
                    sym.start_line,
                    sym.end_line
                ),
                path: Some(rel),
                snapshot_id: None,
                diff: None,
                cache_hit: false,
            })
        }
        "edit_symbol" => {
            if ctx.read_only {
                return Err(ToolError::ReadOnly);
            }
            let path = req_str(args, "path")?;
            let symbol = req_str(args, "symbol")?;
            let new_body = req_str_allow_empty(args, "new_body")?;
            let resolved = ctx.scope.resolve(path)?;
            let rel = relative_display(ctx.scope.base_dir(), &resolved);
            check_path_access(&rel, ctx.sensitive_mode)?;
            let original = tokio::fs::read_to_string(&resolved).await?;
            let (sym, updated) = replace_symbol_body(&resolved, &original, symbol, new_body)
                .map_err(ToolError::InvalidInput)?;
            let diff = unified_diff(&rel, &original, &updated);
            let safe_diff = redact_secrets(&diff, ctx.sensitive_mode);
            if let Some(guard) = &ctx.guard {
                guard
                    .request_approval(
                        "edit_symbol",
                        &ctx.route_label,
                        &rel,
                        &safe_diff,
                        &format!("Replace symbol `{}` in {rel}", sym.name),
                    )
                    .await
                    .map_err(ToolError::Denied)?;
            }
            let snapshot_id = if let Some(undo) = &ctx.undo {
                let snap = undo
                    .record_snapshot(
                        &ctx.route_label,
                        &resolved,
                        &rel,
                        "edit_symbol",
                        Some(&original),
                        &safe_diff,
                    )
                    .map_err(|e| ToolError::Internal(format!("undo snapshot failed: {e}")))?;
                Some(snap.id)
            } else {
                None
            };
            atomic_write(&resolved, updated.as_bytes()).await?;
            if let Some(delta) = &ctx.delta {
                delta.invalidate_path(&resolved);
            }
            if let Some(index) = &ctx.index {
                if let Some(slug) = ctx.scope.slug() {
                    index.reindex_file(slug, &resolved);
                }
            }
            Ok(ToolOutcome {
                text: format!(
                    "replaced symbol {} [L{}-L{}] in {rel}\n{safe_diff}",
                    sym.name, sym.start_line, sym.end_line
                ),
                path: Some(rel),
                snapshot_id,
                diff: Some(safe_diff),
                cache_hit: false,
            })
        }
        other => Err(ToolError::UnknownTool(other.to_string())),
    }
}

async fn collect_route_docs(ctx: &ToolContext) -> Vec<(String, String)> {
    if let (Some(index), Some(slug)) = (&ctx.index, ctx.scope.slug()) {
        let cached = index.documents_for(slug);
        if !cached.is_empty() {
            return cached;
        }
    }
    let root = ctx.scope.base_dir().to_path_buf();
    let mode = ctx.sensitive_mode;
    tokio::task::spawn_blocking(move || {
        let mut docs = Vec::new();
        let walker = ignore::WalkBuilder::new(&root)
            .hidden(false)
            .git_ignore(true)
            .follow_links(false)
            .build();
        for res in walker {
            let Ok(entry) = res else { continue };
            if !entry.file_type().is_some_and(|ft| ft.is_file()) {
                continue;
            }
            let p = entry.path();
            let rel = relative_display(&root, p);
            if wire_core::is_sensitive_path(&rel, mode) {
                continue;
            }
            let Ok(meta) = entry.metadata() else { continue };
            if meta.len() > 256 * 1024 {
                continue;
            }
            let Ok(bytes) = std::fs::read(p) else {
                continue;
            };
            if fs_ops::is_likely_binary(&bytes) {
                continue;
            }
            if let Ok(text) = String::from_utf8(bytes) {
                docs.push((rel, text));
                if docs.len() >= 500 {
                    break;
                }
            }
        }
        docs
    })
    .await
    .unwrap_or_default()
}

fn req_str<'a>(args: &'a Value, key: &str) -> Result<&'a str, ToolError> {
    let val = req_str_allow_empty(args, key)?;
    if val.is_empty() {
        return Err(ToolError::InvalidInput(format!(
            "parameter '{key}' must not be empty"
        )));
    }
    Ok(val)
}

fn req_str_allow_empty<'a>(args: &'a Value, key: &str) -> Result<&'a str, ToolError> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| ToolError::InvalidInput(format!("missing string parameter '{key}'")))
}

fn opt_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str)
}

fn opt_bool(args: &Value, key: &str, default: bool) -> bool {
    args.get(key).and_then(Value::as_bool).unwrap_or(default)
}

fn opt_usize(args: &Value, key: &str) -> Option<usize> {
    args.get(key)
        .and_then(Value::as_u64)
        .and_then(|v| usize::try_from(v).ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    fn test_ctx(root: &std::path::Path, read_only: bool) -> ToolContext {
        ToolContext::basic(
            AccessScope::Jailed {
                slug: "test".to_string(),
                root: root.to_path_buf(),
            },
            SensitiveMode::Strict,
            read_only,
        )
    }

    #[tokio::test]
    async fn edit_file_returns_compact_unified_diff() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("app.rs");
        fs::write(
            &file,
            "fn main() {\n    let x = 1;\n    println!(\"{x}\");\n}\n",
        )
        .unwrap();

        let ctx = test_ctx(dir.path(), false);
        let res = edit_file(&ctx, "app.rs", "let x = 1;", "let x = 42;", false)
            .await
            .unwrap();

        assert!(res.contains("--- a/app.rs"));
        assert!(res.contains("+++ b/app.rs"));
        assert!(res.contains("-    let x = 1;"));
        assert!(res.contains("+    let x = 42;"));
        let updated = fs::read_to_string(&file).unwrap();
        assert!(updated.contains("let x = 42;"));
    }

    #[tokio::test]
    async fn edit_file_rejects_ambiguous_and_readonly() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("dup.txt");
        fs::write(&file, "foo\nfoo\n").unwrap();

        let rw = test_ctx(dir.path(), false);
        assert!(edit_file(&rw, "dup.txt", "foo", "bar", false)
            .await
            .is_err());

        let ro = test_ctx(dir.path(), true);
        assert!(matches!(
            edit_file(&ro, "dup.txt", "foo", "bar", true).await,
            Err(ToolError::ReadOnly)
        ));
    }

    #[tokio::test]
    async fn write_and_read_file_with_range_and_secret_block() {
        let dir = tempdir().unwrap();
        let ctx = test_ctx(dir.path(), false);

        write_file(&ctx, "nested/notes.txt", "l1\nl2\nl3\nl4\n")
            .await
            .unwrap();
        let ranged = read_file(&ctx, "nested/notes.txt", Some(2), Some(3))
            .await
            .unwrap();
        assert!(ranged.contains("2: l2"));
        assert!(ranged.contains("3: l3"));
        assert!(!ranged.contains("1: l1"));

        fs::write(dir.path().join(".env"), "TOP_SECRET=abc\n").unwrap();
        assert!(matches!(
            read_file(&ctx, ".env", None, None).await,
            Err(ToolError::Secret(_))
        ));
    }

    #[tokio::test]
    async fn search_files_respects_gitignore_and_skips_secrets_and_binaries() {
        let dir = tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".git")).unwrap();
        fs::write(dir.path().join(".gitignore"), "ignored.log\n").unwrap();
        fs::write(dir.path().join("main.rs"), "fn needle() {}\n").unwrap();
        fs::write(dir.path().join("ignored.log"), "needle in ignored\n").unwrap();
        fs::write(dir.path().join(".env"), "KEY=needle_secret\n").unwrap();
        fs::write(dir.path().join("bin.dat"), b"needle\0\x01\x02").unwrap();

        let ctx = test_ctx(dir.path(), true);
        let out = search_files(
            &ctx,
            SearchParams {
                query: "needle",
                path: ".",
                case_sensitive: false,
                use_regex: false,
                max_results: Some(20),
                glob: None,
            },
        )
        .await
        .unwrap();

        assert!(out.contains("main.rs:1: fn needle() {}"));
        assert!(!out.contains("ignored.log"));
        assert!(!out.contains(".env"));
        assert!(!out.contains("bin.dat"));
    }

    #[tokio::test]
    async fn glob_files_matches_extension_and_skips_env() {
        let dir = tempdir().unwrap();
        fs::create_dir_all(dir.path().join("src")).unwrap();
        fs::write(dir.path().join("src/lib.rs"), "").unwrap();
        fs::write(dir.path().join("README.md"), "").unwrap();
        fs::write(dir.path().join(".env.local"), "").unwrap();

        let ctx = test_ctx(dir.path(), true);
        let rs = glob_files(&ctx, "*.rs", ".", None).await.unwrap();
        assert_eq!(rs, "src/lib.rs");

        let env = glob_files(&ctx, ".env*", ".", None).await.unwrap();
        assert!(env.contains("no files matching"));
    }

    #[test]
    fn cached_tools_filters_write_tools_when_read_only() {
        let rw = list_tools(false);
        let ro = list_tools(true);
        assert_eq!(rw.len(), 22);
        assert_eq!(ro.len(), 15);
        assert!(ro.iter().all(|t| {
            let name = t.get("name").and_then(Value::as_str).unwrap_or("");
            !is_write_tool(name)
        }));
    }
}
