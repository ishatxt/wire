# wire

**wire** is an ultra-fast, lightweight, always-on Rust MCP (Model Context Protocol) device controller designed to let AI assistants safely read, search, edit, run commands, and manage workspaces with minimal RAM and sub-10ms latency.

This repository currently implements **Milestone 4 (v0.4.0): Flagship Matte-Obsidian Dashboard, Real-Time Metrics Ring Buffer, One-Line Installers & Automated GitHub Releases** (100% pure Rust + single-file embedded HTML dashboard with zero external CDNs).

## One-Line Install

> Replace `<OWNER>` with the GitHub repository owner before publishing, or override with `WIRE_REPO=owner/wire`.

**Linux & macOS**
```bash
curl -fsSL https://raw.githubusercontent.com/<OWNER>/wire/main/install.sh | sh
# Update or uninstall later:
curl -fsSL https://raw.githubusercontent.com/<OWNER>/wire/main/install.sh | sh -s -- --update
curl -fsSL https://raw.githubusercontent.com/<OWNER>/wire/main/install.sh | sh -s -- --uninstall
```

**Windows (PowerShell)**
```powershell
irm https://raw.githubusercontent.com/<OWNER>/wire/main/install.ps1 | iex
```

## Architecture

- **`crates/wire-core`** — Configuration (`~/.wire/config.json`, plus TOML support), canonicalizing path-traversal/symlink jails, strict secret blocking & redaction (`.env*`, `*.pem`, `*.key`, `id_rsa`, `.ssh/`, and secret environment variables), **Time-Travel Undo** snapshot store (`~/.wire/history/`), **Approve / Deny Guard** (`turbo` vs `guarded` mode with 60s auto-deny timeout), and broadcast **EventBus** with 200-entry ring buffer.
- **`crates/wire-auth`** — Pure-Rust encrypted vault (`~/.wire/vault.enc` encrypted with **AES-256-GCM** using a `0600` local master key at `~/.wire/master.key`), `wire_<32 base62>` API keys hashed with **Argon2id**, encrypted tunnel token storage (`TUNNEL_TOKEN`, `NGROK_AUTHTOKEN`), scope enforcement (`*` vs `d/<slug>`), TTL expiration, revocation with instant cache invalidation, and a global **Panic Lock** kill-switch.
- **`crates/wire-tools`** — Fast, structured MCP tools enforcing jail, redaction, read-only guards, approval checks, and undo snapshots:
  - `read_file` — UTF-8 reads with optional `start_line` / `end_line` and automatic truncation guard.
  - `edit_file` — Exact-match search-and-replace with atomic writes returning compact unified diffs.
  - `write_file` — Atomic write (temp file + rename) with automatic parent directory creation.
  - `list_dir` — `.gitignore`-aware directory listing.
  - `search_files` — Parallel `ripgrep`-speed search via `ignore` (respects `.gitignore`, skips binaries and secrets, caps output cleanly).
  - `glob_files` — Fast `.gitignore`-aware file pattern matching.
  - `run_shell` — Persistent sub-5ms warm shell per route using sentinel framing, timeout cap, trailing 16 KiB output limit, and strict secret env stripping.
  - `run_task`, `task_status`, `task_cancel`, `list_tasks` — Async background task manager with rolling 500-line log buffers and real-time SSE streaming.
  - `system_stats` — Live OS info, CPU %, core count, RAM usage, daemon RSS memory, uptime, active warm shells, and top 8 processes via `sysinfo`.
  - `clipboard_read`, `clipboard_write` — Cross-platform host clipboard bridge via `arboard` with headless-safe error handling.
- **`crates/wire-tunnel`** — Pure-Rust auto-reconnecting tunnel supervisor supporting `local`, `cloudflare-quick`, `cloudflare-named`, and `ngrok`. Detects sleep/wake wall-clock jumps (>15s), restarts with `2s → 5s → 15s` backoff, passes tokens via environment variables only, surfaces platform install hints when binaries are missing, and emits live `tunnel_status` SSE updates.
- **`crates/wire-daemon`** (`wire` binary) — Runs the authenticated stateless MCP server (`:55555`), loopback-only Mission Control dashboard (`http://127.0.0.1:5555`), 5-second `MetricsHistory` ring buffer (last 60 buckets), and tunnel supervisor concurrently with `mimalloc` global allocator and graceful shutdown. The entire flagship matte-obsidian dashboard UI (`assets/dashboard.html`) is embedded offline via `include_str!` with zero external dependencies.

## Quickstart

```bash
# Build optimized release binary
cargo build --release

# Initialize ~/.wire/config.json (default MCP port 55555, admin port 5555)
./target/release/wire init --tunnel local

# Register a hard-jailed repository route (add --read-only to disable writes & execution)
./target/release/wire route add my-repo /path/to/repo

# Create a scoped API key (plaintext shown once)
./target/release/wire key create --label gemini-cli --scope "*" --ttl 30d

# Optional: configure a Cloudflare Quick, Named, or ngrok tunnel
./target/release/wire tunnel set cloudflare-quick

# Start MCP server + Mission Control dashboard (http://127.0.0.1:5555) + tunnel supervisor
./target/release/wire start

# Check daemon health, version, uptime, tunnel mode, and routes
./target/release/wire status
```

## HTTP Endpoints

### MCP Server (`:55555`)
- `GET /health` — Unauthenticated liveness check (`status`, `version`, `uptime_secs`, `routes`, `guard_mode`, `panic`)
- `POST /mcp` — Authenticated stateless global MCP JSON-RPC 2.0 endpoint
- `POST /mcp/d/:slug` — Authenticated hard-jailed single-repo MCP endpoint

Pass your API key via `Authorization: Bearer wire_...` or `?access_token=wire_...`.

### Mission Control Admin Server (`127.0.0.1:5555`)
- `GET /` — Embedded flagship matte-obsidian Mission Control dashboard (collapsible sidebar, live telemetry ticker, KPI sparklines, interactive cubic-bezier performance chart, `⌘K` palette, incremental SSE audit feed, diff viewer, inline confirmations)
- `GET /api/stats` — Live metrics, uptime, latency, `process_ram_mb`, `tunnel_state`, `public_url`, guard mode, panic state, running tasks, and active shells
- `GET /api/metrics/history` — Last 60 telemetry buckets sampled every 5s (`timestamp`, `requests_count`, `total_requests`, `avg_latency_ms`, `cpu_percent`, `ram_mb`, `process_ram_mb`, `active_tasks`)
- `GET /api/system` — Live CPU, RAM, host info, active warm shells, and top 8 processes
- `GET /api/tasks`, `POST /api/tasks/{id}/cancel` — List and cancel background tasks
- `GET /api/tunnel`, `POST /api/tunnel` — Inspect and reconfigure tunnel mode/domain/encrypted token
- `GET /api/events` — Real-time Server-Sent Events (`text/event-stream`)
- `GET /api/events/recent` — Recent 200 audit events
- `GET /api/routes`, `POST /api/routes`, `PATCH /api/routes/{slug}`, `DELETE /api/routes/{slug}`
- `GET /api/keys`, `POST /api/keys`, `DELETE /api/keys/{id}`
- `GET /api/undo`, `POST /api/undo/{id}/restore`
- `GET /api/approvals`, `POST /api/approvals/{id}/approve`, `POST /api/approvals/{id}/deny`
- `POST /api/mode` — Toggle `turbo` vs `guarded` mode
- `POST /api/panic` — Engage/release Panic Lock (rejects MCP traffic with `503`, denies pending approvals, kills all running tasks and warm shells)

## CLI Reference

| Command | Description |
| --- | --- |
| `wire init [--mcp-port 55555] [--admin-port 5555] [--tunnel local] [--force]` | Create default `~/.wire/config.json` |
| `wire route add <slug> <path> [--read-only]` | Register a hard-jailed repo route |
| `wire route remove <slug>` | Remove a registered route |
| `wire route list` | List registered routes |
| `wire key create --label <name> [--scope "*"] [--ttl "never"]` | Create an Argon2id-hashed scoped API key |
| `wire key list` | List API keys (prefixes and metadata only) |
| `wire key revoke <id>` | Revoke an API key immediately |
| `wire undo list` | List Time-Travel Undo snapshots |
| `wire undo restore <snapshot_id>` | Atomically restore a file from a snapshot |
| `wire tunnel status` | Inspect configured and live tunnel status |
| `wire tunnel set <mode> [--token <tok>] [--domain <host>]` | Set tunnel mode and encrypt token in `vault.enc` |
| `wire start` | Start MCP, Mission Control dashboard, and tunnel supervisor |
| `wire status` | Ping `/health` and print status & routes |

## Releases & CI

Pushing a tag matching `v*` (e.g. `git tag v0.4.0 && git push --tags`) triggers `.github/workflows/release.yml`, which builds optimized release archives for Linux (`wire-linux-amd64.tar.gz`), Windows (`wire-windows-amd64.zip`), and macOS (`wire-macos-arm64.tar.gz`), generates SHA-256 `checksums.txt`, and publishes a GitHub Release automatically.

## Tests

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## Attribution & License

`wire` is an independent rebuild inspired by [`N1N4U/dcp`](https://github.com/N1N4U/dcp), built with permission from the original author. Licensed under the [MIT License](LICENSE).
