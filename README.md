# wire

**wire** is an ultra-fast, lightweight, always-on Rust MCP (Model Context Protocol) device controller designed to let AI assistants safely read, search, edit, inspect git state, run commands, and manage workspaces with minimal RAM and sub-10ms latency.

This repository implements **wire v0.4.4 (Native Desktop Edition)** — 100% pure Rust featuring a native GPU-accelerated `eframe`/`egui` desktop Control Center (`wire-gui`), full CLI, and a single-file offline web dashboard embedded via `include_str!` with zero external CDNs, Node.js, or Electron bloat.

## One-Line Interactive Install

> Install directly from `ishatxt/wire`, or override with `WIRE_REPO=owner/wire` when testing a fork.

**Linux (x86_64)** — interactive 4-option menu (`[1] Download & Install`, `[2] Update`, `[3] Uninstall`, `[4] Cancel`) with animated progress bar, SHA-256 verification, and AppImage desktop shortcut:
```bash
curl -fsSL https://raw.githubusercontent.com/ishatxt/wire/main/install.sh | bash
# Non-interactive automation flags:
curl -fsSL https://raw.githubusercontent.com/ishatxt/wire/main/install.sh | bash -s -- --install --appimage
curl -fsSL https://raw.githubusercontent.com/ishatxt/wire/main/install.sh | bash -s -- --update
curl -fsSL https://raw.githubusercontent.com/ishatxt/wire/main/install.sh | bash -s -- --uninstall
```

**Windows (PowerShell)** — interactive 4-option menu with optional Desktop shortcut to `wire.exe`:
```powershell
irm https://raw.githubusercontent.com/ishatxt/wire/main/install.ps1 | iex
```

**Double-Click Desktop App (Zero Terminal Windows)**
Download `wire-x86_64.AppImage` (Linux) or `wire-windows-amd64.zip` (Windows) from GitHub Releases and **double-click** it. Launching `wire` with no arguments automatically initializes safe defaults (`local` tunnel, `Guarded` mode, auto-generated API key) and opens the native **Control Center** (`960×640`) while running MCP (`:55555`) and the full web dashboard (`:5555`) in the background.

## Architecture & Performance

- **`crates/wire-core`** — Configuration (`~/.wire/config.json`, plus TOML support), canonicalizing path-traversal/symlink jails, strict secret blocking & redaction (`.env*`, `*.pem`, `*.key`, `id_rsa`, `.ssh/`, and secret environment variables), **BLAKE3 DeltaCache** (`DeltaResult::{Unchanged,Diff,Full}`), **Time-Travel Undo** snapshot store (`~/.wire/history/`), **Approve / Deny Guard** (`turbo` vs `guarded` mode with 60s auto-deny timeout), webhook validation & payload formatting, and broadcast **EventBus**.
- **`crates/wire-auth`** — Pure-Rust encrypted vault (`~/.wire/vault.enc` encrypted with **AES-256-GCM** using a `0600` local master key at `~/.wire/master.key`), `wire_<32 base62>` API keys hashed with **Argon2id**, encrypted secret storage (`TUNNEL_TOKEN`, `NGROK_AUTHTOKEN`, `notify_webhook_url`), scope enforcement (`*` vs `d/<slug>`), TTL expiration, instant revocation, and global **Panic Lock**.
- **`crates/wire-index`** — Sub-1ms trigram inverted index with live filesystem watching (`notify`), 256-dim `i8` quantized hybrid semantic+keyword search, and AST symbol extraction / surgical span replacement (`ast_map`, `read_symbol`, `edit_symbol`).
- **`crates/wire-sandbox`** — Pure-Rust OS sandbox isolation per route: Linux **Landlock LSM** + `RLIMIT_AS`/`RLIMIT_CPU` (graceful fallback on older kernels), Windows **Job Objects** (`KILL_ON_JOB_CLOSE` + memory limit), and macOS process-group CPU caps.
- **`crates/wire-mesh`** — Multi-device fleet registry with single-use constant-time join tokens, self-signed TLS identities (`~/.wire/mesh/node.{cert,key}.der`), **QUIC/0-RTT** listener (`quinn` + `rustls` on UDP `:55556`), and `@node` HTTPS MCP forwarding.
- **`crates/wire-wasm`** — Zero-trust **`wasmi`** WebAssembly plugin host with strict fuel metering, memory limits, live enable/disable toggling, and dynamic MCP tool injection (`wasm_<name>`).
- **`crates/wire-trace`** — Microsecond `.wiretrace` JSONL session recorder (`~/.wire/traces/`) tracking `auth_us`, `guard_us`, `exec_us`, and `cache_hit`, plus deterministic macro replay (`--dry-run` or live).
- **`crates/wire-tools`** — 22 fast, structured MCP tools enforcing jail, sandbox, redaction, read-only guards, approval checks, undo snapshots, delta caching, and UTF-8 safe head/tail output trimming:
  - Filesystem, delta & AST code tools: `read_file` (`session_id`/`delta_only`), `edit_file`, `write_file`, `list_dir`, `search_files` (trigram fast-path), `search_hybrid`, `glob_files`, `ast_map`, `read_symbol`, `edit_symbol`
  - Structured Git: `git_status`, `git_diff`, `git_branch`, `git_commit` (blocks `--amend`, `--force`, `-f`, `--no-verify`, and leading `-` flag-injection arguments)
  - Execution & tasks: `run_shell` (persistent sub-5ms warm shell per route with WebSocket live takeover), `run_task`, `task_status`, `task_cancel`, `list_tasks`
  - Host integration: `system_stats` (`sysinfo`), `clipboard_read`, `clipboard_write` (`arboard`, headless-safe)
- **`crates/wire-tunnel`** — Pure-Rust auto-reconnecting tunnel supervisor supporting `local`, `cloudflare-quick`, `cloudflare-named`, and `ngrok`. Detects sleep/wake wall-clock jumps (>15s), restarts with `2s → 5s → 15s` backoff, passes tokens via environment variables only, and emits live `tunnel_status` SSE updates.
- **`crates/wire-gui`** — Pure-Rust native desktop Control Center (`eframe`/`egui` + `rfd` native folder picker + `open`) with **Obsidian Monochrome Glass × Blush Pearl (`#F2B5D4`)** styling, custom dot-matrix painter widgets, embedded geometric `W` + dot-matrix icon, beginner 3-step Welcome onboarding, 5 tabs (**Home**, **Folders**, **Keys**, **Tunnel & Mesh**, **Settings & Diagnostics**), and live Amber approval popup banner.
- **`crates/wire-daemon`** (`wire` binary) — Dual-mode entry (zero args / `wire gui` launches native desktop app; any CLI subcommand runs headless) optimized with `opt-level = 3`, `lto = true`, `codegen-units = 1`, `strip = true`, `panic = "abort"`, and `mimalloc` global allocator:
  - Dynamic `RwLock<Option<Bytes>>` `tools/list` cache merging enabled WASM plugin schemas
  - `TCP_NODELAY` on accepted MCP and Admin sockets, `tower-http` gzip/deflate (skipping SSE)
  - 60-slot `MetricsHistory` ring buffer (5s cadence) plus live Index, Delta, Fleet, and Sandbox telemetry
  - Embedded **Obsidian Monochrome Glass × Nothing OS Dot-Matrix × Blush Pearl (`#F2B5D4`)** Mission Control dashboard (`assets/dashboard.html`) with Welcome onboarding, dual Dark/Light frosted glass themes, **Fleet Mesh**, **Live WebSocket Terminal + Takeover**, **WASM Plugins**, and **Traces & pure-SVG Flamegraph**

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
- `POST /mcp/n/:node` — Authenticated fleet mesh proxy forwarding MCP calls to remote `@node` peers

Pass your API key via `Authorization: Bearer wire_...` or `?access_token=wire_...`.

### Mission Control Admin Server (`127.0.0.1:5555`)
- `GET /` — Embedded flagship v2.0 dashboard (collapsible `248px`/`68px` sidebar, live ticker with Index/Delta stats, KPI sparklines, interactive cubic-bezier Signal Orange chart, `⌘K` palette, incremental SSE audit feed, Fleet Mesh, Live WebSocket Terminal with Takeover, WASM Plugins, Traces & SVG Flamegraph)
- `GET /api/stats` — Live metrics, uptime, latency, `process_ram_mb`, `warm_shells_active`, `error_count`, `index`, `delta`, `fleet`, `sandbox`, `quic_port`, `tunnel_state`, `public_url`, guard mode, panic state, and running tasks
- `GET /api/index/stats` — Trigram index and file watcher telemetry
- `GET /api/ws/shell/{slug}` — WebSocket live warm-shell output stream, stdin injection, and human `takeover` toggle
- `GET /api/fleet`, `POST /api/fleet/token`, `POST /api/fleet/join`, `DELETE /api/fleet/{node_id}` — Mesh node management and single-use join tokens
- `GET /api/plugins`, `POST /api/plugins/reload`, `POST /api/plugins/{name}/toggle`, `DELETE /api/plugins/{name}` — Sandboxed `wasmi` plugin control
- `GET /api/traces`, `GET /api/traces/{id}`, `POST /api/traces/{id}/replay` — Microsecond `.wiretrace` sessions and macro replay
- `GET /api/metrics/history` — Last 60 telemetry buckets sampled every 5s
- `GET /api/system` — Live CPU, RAM, host info, active warm shells, and top 8 processes
- `GET /api/notify`, `POST /api/notify`, `POST /api/notify/test` — Encrypted webhook alert configuration and live test ping
- `GET /api/tasks`, `POST /api/tasks/{id}/cancel` — List and cancel background tasks
- `GET /api/tunnel`, `POST /api/tunnel` — Inspect and reconfigure tunnel mode/domain/encrypted token
- `GET /api/events` — Real-time Server-Sent Events (`text/event-stream`, uncompressed)
- `GET /api/events/recent` — Recent 200 audit events
- `GET /api/routes`, `POST /api/routes`, `PATCH /api/routes/{slug}`, `DELETE /api/routes/{slug}` — Jail CRUD including `read_only`, `sensitive_mode`, and `sandbox` toggles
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
| `wire doctor` | Validate config, vault permissions, OS sandbox, ports, binaries, and warm shell latency |
| `wire fleet init` / `list` | Initialize QUIC/0-RTT mesh node identity or list connected peers |
| `wire join <hub_addr> --name <name> --token <token>` | Join a remote `wire` fleet hub with a single-use token |
| `wire plugin list` / `add` / `toggle` / `remove` | Manage sandboxed `wasmi` MCP plugins |
| `wire trace list` | List recorded `.wiretrace` session files |
| `wire replay <trace_id> [--dry-run] [--slug <slug>]` | Replay a recorded `.wiretrace` macro deterministically |
| `wire service install` / `uninstall` | Install or remove OS user background service (`systemd`, `LaunchAgent`, Windows Startup) |
| `wire gui` | Launch the native desktop Control Center GUI (also default when run with no arguments) |
| `wire start` | Start MCP, QUIC mesh listener, Mission Control dashboard, and tunnel supervisor |
| `wire status` | Ping `/health` and print status & routes |

## Releases & CI

Pushing a tag matching `v*` (e.g. `git tag v0.4.4 && git push --tags`) triggers `.github/workflows/release.yml` (Linux & Windows only), which builds optimized release archives for:
- Linux: `wire-linux-amd64.tar.gz` and portable `wire-x86_64.AppImage` (`Terminal=false` for double-click GUI launch)
- Windows: `wire-windows-amd64.zip`

It also generates SHA-256 `checksums.txt` and publishes the GitHub Release automatically.

## Tests

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## Attribution & License

`wire` is an independent rebuild inspired by [`N1N4U/dcp`](https://github.com/N1N4U/dcp), built with permission from the original author. Licensed under the [MIT License](LICENSE).
