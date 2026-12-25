# wire

**wire** is an ultra-fast, lightweight, always-on Rust MCP (Model Context Protocol) device controller designed to let AI assistants safely read, search, edit, and manage workspaces with minimal RAM and sub-10ms latency.

This repository currently implements **Milestone 1: Speed Core + CI**.

## Architecture

- **`crates/wire-core`** — Configuration (`~/.wire/config.json`, plus TOML support), canonicalizing path-traversal/symlink jails, and strict secret blocking & redaction (`.env*`, `*.pem`, `*.key`, `id_rsa`, `.ssh/`, and secret environment variables).
- **`crates/wire-tools`** — Fast, structured MCP tools enforcing jail and redaction policies:
  - `read_file` — UTF-8 reads with optional `start_line` / `end_line` and automatic truncation guard.
  - `edit_file` — Exact-match search-and-replace with atomic writes returning compact unified diffs.
  - `write_file` — Atomic write (temp file + rename) with automatic parent directory creation.
  - `list_dir` — `.gitignore`-aware directory listing.
  - `search_files` — Parallel `ripgrep`-speed search via `ignore` (respects `.gitignore`, skips binaries and secrets, caps output cleanly).
  - `glob_files` — Fast `.gitignore`-aware file pattern matching.
- **`crates/wire-daemon`** (`wire` binary) — Stateless `axum` MCP HTTP server with `mimalloc` global allocator, in-memory cached `tools/list`, graceful shutdown, and a crisp `clap` CLI.

## Quickstart

```bash
# Build optimized release binary
cargo build --release

# Initialize ~/.wire/config.json (default MCP port 55555, admin port 5555)
./target/release/wire init

# Register a hard-jailed repository route (add --read-only to disable writes)
./target/release/wire route add my-repo /path/to/repo

# Start the stateless MCP HTTP server
./target/release/wire start

# Check daemon health, version, uptime, and routes
./target/release/wire status
```

## HTTP Endpoints

- `GET /health` — Returns `{ "status": "ok", "name": "wire", "version": "0.1.0", ... }`
- `POST /mcp` — Stateless global MCP JSON-RPC 2.0 endpoint (`initialize`, `tools/list`, `tools/call`, `ping`)
- `POST /mcp/d/:slug` — Hard-jailed single-repo MCP endpoint locked to that route's directory and `read_only` flag

## CLI Reference

| Command | Description |
| --- | --- |
| `wire init [--mcp-port 55555] [--admin-port 5555] [--force]` | Create default `~/.wire/config.json` |
| `wire route add <slug> <path> [--read-only]` | Register a hard-jailed repo route |
| `wire route remove <slug>` | Remove a registered route |
| `wire route list` | List registered routes |
| `wire start` | Start the MCP server (`Ctrl+C` / `SIGTERM` graceful shutdown) |
| `wire status` | Ping `/health` and print uptime, version, and routes |

## Security Defaults (`strict` mode)

- Every path is canonicalized (including existing ancestors and dangling symlink checks) before access so `../` and symlink escapes are rejected.
- `.env`, `.env.*`, `*.pem`, `*.key`, `id_rsa`, `id_ed25519`, `.ssh/`, and common credential files are blocked from reads, edits, searches, and globs by default.
- Private key blocks, secret env assignments, and common token formats are redacted from tool output.

## Tests

```bash
cargo test --workspace
```

## Attribution & License

`wire` is an independent rebuild inspired by [`N1N4U/dcp`](https://github.com/N1N4U/dcp), built with permission from the original author. Licensed under the [MIT License](LICENSE).
