# wire

**wire** is an ultra-fast, lightweight, always-on Rust MCP (Model Context Protocol) device controller designed to let AI assistants safely read, search, edit, inspect git state, run commands, and manage workspaces with minimal RAM and sub-10ms latency.

This repository implements **wire v1.0.0** — 100% pure Rust + a single-file offline dashboard embedded via `include_str!` with zero external CDNs, Node.js, or runtime build dependencies.

## One-Line Install

> Install directly from `ishan/wire`, or override with `WIRE_REPO=owner/wire` when testing a fork.

**Linux & macOS**
```bash
curl -fsSL https://raw.githubusercontent.com/ishan/wire/main/install.sh | sh
# Update or uninstall later:
curl -fsSL https://raw.githubusercontent.com/ishan/wire/main/install.sh | sh -s -- --update
curl -fsSL https://raw.githubusercontent.com/ishan/wire/main/install.sh | sh -s -- --uninstall
```

**Windows (PowerShell)**
```powershell
irm https://raw.githubusercontent.com/ishan/wire/main/install.ps1 | iex
```

**Portable Linux AppImage**
Download `wire-x86_64.AppImage` from GitHub Releases, `chmod +x wire-x86_64.AppImage`, and run `./wire-x86_64.AppImage start`.

## Architecture & Performance

- **`crates/wire-core`** — Configuration (`~/.wire/config.json`, plus TOML support), canonicalizing path-traversal/symlink jails, strict secret blocking & redaction (`.env*`, `*.pem`, `*.key`, `id_rsa`, `.ssh/`, and secret environment variables), **Time-Travel Undo** snapshot store (`~/.wire/history/`), **Approve / Deny Guard** (`turbo` vs `guarded` mode with 60s auto-deny timeout), webhook validation & payload formatting (`ntfy`, Discord, Slack, generic JSON), and broadcast **EventBus** tracking total errors and the last 200 events.
- **`crates/wire-auth`** — Pure-Rust encrypted vault (`~/.wire/vault.enc` encrypted with **AES-256-GCM** using a `0600` local master key at `~/.wire/master.key`), `wire_<32 base62>` API keys hashed with **Argon2id**, encrypted secret storage (`TUNNEL_TOKEN`, `NGROK_AUTHTOKEN`, `notify_webhook_url`), scope enforcement (`*` vs `d/<slug>`), TTL expiration, instant revocation, and global **Panic Lock**.
- **`crates/wire-tools`** — 18 fast, structured MCP tools enforcing jail, redaction, read-only guards, approval checks, undo snapshots, and UTF-8 safe head/tail output trimming (`trim_output`, keeping first 25% + last 75%):
  - Filesystem & search: `read_file`, `edit_file`, `write_file`, `list_dir`, `search_files`, `glob_files`
  - Structured Git: `git_status`, `git_diff`, `git_branch`, `git_commit` (blocks `--amend`, `--force`, `-f`, `--no-verify`, and leading `-` flag-injection arguments)
  - Execution & tasks: `run_shell` (persistent sub-5ms warm shell per route), `run_task`, `task_status`, `task_cancel`, `list_tasks`
  - Host integration: `system_stats` (`sysinfo`), `clipboard_read`, `clipboard_write` (`arboard`, headless-safe)
- **`crates/wire-tunnel`** — Pure-Rust auto-reconnecting tunnel supervisor supporting `local`, `cloudflare-quick`, `cloudflare-named`, and `ngrok`. Detects sleep/wake wall-clock jumps (>15s), restarts with `2s → 5s → 15s` backoff, passes tokens via environment variables only, and emits live `tunnel_status` SSE updates.
- **`crates/wire-daemon`** (`wire` binary) — Optimized with `opt-level = 3`, `lto = "fat"`, `codegen-units = 1`, `strip = true`, `panic = "abort"`, and `mimalloc` global allocator:
  - Pre-serialized `OnceLock<Bytes>` `tools/list` cache (splices JSON-RPC `id` bytes directly without re-serializing schemas)
  - `TCP_NODELAY` on every accepted MCP and Admin socket
  - `tower-http` gzip/deflate compression on Admin HTTP responses (explicitly skipping `text/event-stream` SSE)
  - 60-slot `MetricsHistory` ring buffer (5s cadence) including per-bucket `error_count` and `warm_shells_active`
  - Push Alerts listener forwarding `PendingApproval` and `PanicChanged` events to the encrypted webhook URL
  - Embedded **Matte Carbon Obsidian & Signal Orange (`#FF4D00`)** Mission Control dashboard (`assets/dashboard.html`) with zero external dependencies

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

# Run diagnostics (config, master.key permissions, ports, git/tunnel binaries, warm shell latency)
./target/release/wire doctor

# Optional: install wire as an OS background service (systemd user / LaunchAgent / Startup)
./target/release/wire service install

# Start MCP server + Mission Control dashboard (http://127.0.0.1:5555) + tunnel supervisor
./target/release/wire start
```

## HTTP Endpoints

### MCP Server (`:55555`)
- `GET /health` — Unauthenticated liveness check (`status`, `version`, `uptime_secs`, `routes`, `guard_mode`, `panic`)
- `POST /mcp` — Authenticated stateless global MCP JSON-RPC 2.0 endpoint
- `POST /mcp/d/:slug` — Authenticated hard-jailed single-repo MCP endpoint

Pass your API key via `Authorization: Bearer wire_...` or `?access_token=wire_...`.

### Mission Control Admin Server (`127.0.0.1:5555`)
- `GET /` — Embedded flagship dashboard (collapsible `248px`/`68px` sidebar, live ticker, KPI sparklines, interactive cubic-bezier Signal Orange chart, `⌘K` palette, incremental SSE audit feed, diff viewer, Push Alerts, Doctor & Status)
- `GET /api/stats` — Live metrics, uptime, latency, `process_ram_mb`, `warm_shells_active`, `error_count`, `tunnel_state`, `public_url`, guard mode, panic state, and running tasks
- `GET /api/metrics/history` — Last 60 telemetry buckets sampled every 5s (`timestamp`, `requests_count`, `total_requests`, `error_count`, `total_errors`, `avg_latency_ms`, `cpu_percent`, `ram_mb`, `process_ram_mb`, `active_tasks`)
- `GET /api/system` — Live CPU, RAM, host info, active warm shells, and top 8 processes
- `GET /api/notify`, `POST /api/notify`, `POST /api/notify/test` — Encrypted webhook alert configuration (masked on `GET`, HTTPS or loopback HTTP enforced) and live test ping
- `GET /api/tasks`, `POST /api/tasks/{id}/cancel` — List and cancel background tasks
- `GET /api/tunnel`, `POST /api/tunnel` — Inspect and reconfigure tunnel mode/domain/encrypted token
- `GET /api/events` — Real-time Server-Sent Events (`text/event-stream`, uncompressed)
- `GET /api/events/recent` — Recent 200 audit events
- `GET /api/routes`, `POST /api/routes`, `PATCH /api/routes/{slug}`, `DELETE /api/routes/{slug}`
- `GET /api/keys`, `POST /api/keys`, `DELETE /api/keys/{id}`
- `GET /api/undo`, `POST /api/undo/{id}/restore`
- `GET /api/approvals`, `POST /api/approvals/{id}/approve`, `POST /api/approvals/{id}/deny`
- `POST /api/mode` — Toggle `turbo` vs `guarded` mode
- `POST /api/panic` — Engage/release Panic Lock (rejects MCP traffic with `503`, denies pending approvals, kills running tasks and warm shells)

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
| `wire doctor` | Validate config, vault permissions, ports, binaries, and warm shell latency |
| `wire service install` / `uninstall` | Install or remove OS user background service (`systemd`, `LaunchAgent`, Windows Startup) |
| `wire start` | Start MCP, Mission Control dashboard, and tunnel supervisor |
| `wire status` | Ping `/health` and print status & routes |

## Releases & CI

Pushing a tag matching `v*` (e.g. `git tag v1.0.0 && git push --tags`) triggers `.github/workflows/release.yml`, which builds optimized release archives for:
- Linux: `wire-linux-amd64.tar.gz` and portable `wire-x86_64.AppImage`
- Windows: `wire-windows-amd64.zip`
- macOS: `wire-macos-arm64.tar.gz`

It also generates SHA-256 `checksums.txt` and publishes the GitHub Release automatically.

## Tests

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## Attribution & License

`wire` is an independent rebuild inspired by [`N1N4U/dcp`](https://github.com/N1N4U/dcp), built with permission from the original author. Licensed under the [MIT License](LICENSE).
