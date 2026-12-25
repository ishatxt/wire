# wire

**wire** is an ultra-fast, lightweight, always-on Rust MCP (Model Context Protocol) device controller designed to let AI assistants safely read, search, edit, and manage workspaces with minimal RAM and sub-10ms latency.

This repository currently implements **Milestone 2: Local Security, Time-Travel Undo, Approve/Deny Guard & Mission Control Dashboard** (100% pure Rust + single-file embedded HTML dashboard).

## Architecture

- **`crates/wire-core`** — Configuration (`~/.wire/config.json`, plus TOML support), canonicalizing path-traversal/symlink jails, strict secret blocking & redaction (`.env*`, `*.pem`, `*.key`, `id_rsa`, `.ssh/`, and secret environment variables), **Time-Travel Undo** snapshot store (`~/.wire/history/`), **Approve / Deny Guard** (`turbo` vs `guarded` mode with 60s auto-deny timeout), and broadcast **EventBus** with 200-entry ring buffer.
- **`crates/wire-auth`** — Pure-Rust encrypted vault (`~/.wire/vault.enc` encrypted with **AES-256-GCM** using a `0600` local master key at `~/.wire/master.key`), `wire_<32 base62>` API keys hashed with **Argon2id**, scope enforcement (`*` vs `d/<slug>`), TTL expiration, revocation with instant cache invalidation, and a global **Panic Lock** kill-switch.
- **`crates/wire-tools`** — Fast, structured MCP tools enforcing jail, redaction, guard approval, and undo snapshots:
  - `read_file` — UTF-8 reads with optional `start_line` / `end_line` and automatic truncation guard.
  - `edit_file` — Exact-match search-and-replace with atomic writes returning compact unified diffs.
  - `write_file` — Atomic write (temp file + rename) with automatic parent directory creation.
  - `list_dir` — `.gitignore`-aware directory listing.
  - `search_files` — Parallel `ripgrep`-speed search via `ignore` (respects `.gitignore`, skips binaries and secrets, caps output cleanly).
  - `glob_files` — Fast `.gitignore`-aware file pattern matching.
- **`crates/wire-daemon`** (`wire` binary) — Runs both the authenticated stateless MCP server (`:55555`) and the loopback-only Mission Control dashboard (`http://127.0.0.1:5555`) concurrently with `mimalloc` global allocator and graceful shutdown. The entire dashboard UI (`assets/dashboard.html`) is embedded offline via `include_str!`.

## Quickstart

```bash
# Build optimized release binary
cargo build --release

# Initialize ~/.wire/config.json (default MCP port 55555, admin port 5555)
./target/release/wire init

# Register a hard-jailed repository route (add --read-only to disable writes)
./target/release/wire route add my-repo /path/to/repo

# Create a scoped API key (plaintext shown once)
./target/release/wire key create --label gemini-cli --scope "*" --ttl 30d

# Start MCP server + Mission Control dashboard (http://127.0.0.1:5555)
./target/release/wire start

# Check daemon health, version, uptime, and routes
./target/release/wire status
```

## HTTP Endpoints

### MCP Server (`:55555`)
- `GET /health` — Unauthenticated liveness check (`status`, `version`, `uptime_secs`, `routes`, `guard_mode`, `panic`)
- `POST /mcp` — Authenticated stateless global MCP JSON-RPC 2.0 endpoint
- `POST /mcp/d/:slug` — Authenticated hard-jailed single-repo MCP endpoint

Pass your API key via `Authorization: Bearer wire_...` or `?access_token=wire_...`.

### Mission Control Admin Server (`127.0.0.1:5555`)
- `GET /` — Embedded single-file Mission Control dashboard
- `GET /api/stats` — Live metrics, uptime, latency, guard mode, and panic state
- `GET /api/events` — Real-time Server-Sent Events (`text/event-stream`)
- `GET /api/events/recent` — Recent 200 audit events
- `GET /api/routes`, `POST /api/routes`, `PATCH /api/routes/:slug`, `DELETE /api/routes/:slug`
- `GET /api/keys`, `POST /api/keys`, `DELETE /api/keys/:id`
- `GET /api/undo`, `POST /api/undo/:id/restore`
- `GET /api/approvals`, `POST /api/approvals/:id/approve`, `POST /api/approvals/:id/deny`
- `POST /api/mode` — Toggle `turbo` vs `guarded` mode
- `POST /api/panic` — Toggle the Panic Kill-Switch

## CLI Reference

| Command | Description |
| --- | --- |
| `wire init [--mcp-port 55555] [--admin-port 5555] [--force]` | Create default `~/.wire/config.json` |
| `wire route add <slug> <path> [--read-only]` | Register a hard-jailed repo route |
| `wire route remove <slug>` | Remove a registered route |
| `wire route list` | List registered routes |
| `wire key create --label <name> [--scope "*"] [--ttl "never"]` | Create an Argon2id-hashed scoped API key |
| `wire key list` | List API keys (prefixes and metadata only) |
| `wire key revoke <id>` | Revoke an API key immediately |
| `wire undo list` | List Time-Travel Undo snapshots |
| `wire undo restore <snapshot_id>` | Atomically restore a file from a snapshot |
| `wire start` | Start MCP + Mission Control dashboard |
| `wire status` | Ping `/health` and print status & routes |

## Tests

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## Attribution & License

`wire` is an independent rebuild inspired by [`N1N4U/dcp`](https://github.com/N1N4U/dcp), built with permission from the original author. Licensed under the [MIT License](LICENSE).
