# `wire` — Master Architecture & 5-Month Living Roadmap (`tree.md`)

> **Vision:** *"The Pure-Rust Local-First AI Operating System — CLI, Desktop, Mobile, Discord & Telegram."*
>
> **Repository:** `https://github.com/ishatxt/wire` · **Current Version:** `v3.1.0` · **Target:** `v4.0.0`
> **Stack:** 100% Pure Rust (`edition = "2021"`, MSRV `1.82`) + native `tao`/`wry`/`tray-icon` desktop shell + single-file embedded Obsidian Glass / Nothing OS `dashboard.html` (zero Node.js, zero Electron, zero npm at runtime).
> **Supported Targets:** Linux (`ubuntu-latest`) & Windows (`windows-latest`) **ONLY** (zero macOS CI/release jobs).
> **Cadence:** Solo builder working from mobile · **5–7 AI Studio prompts/day** (~150–200 prompts/month · ~800–1,000 prompts across 5 months / 20 weeks).

---

## 1. Live Progress Dashboard

<!-- DASHBOARD_TABLE_START -->
| Phase / Month | Done `[x]` | Partial `[~]` | Todo `[ ]` | Total | % Complete (Weighted) | Est. Prompts Remaining | Progress Bar |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | :--- |
| Phase 0 — Foundation Audit | 45 | 9 | 0 | 54 | 91.7% | 9p | `[##################--]` |
| Month 1 — DC Parity, Security & Hub | 21 | 0 | 36 | 57 | 36.8% | 47p | `[#######-------------]` |
| Month 2 — `wire-git` & Safety Net | 0 | 0 | 48 | 48 | 0.0% | 58p | `[--------------------]` |
| Month 3 — `wire-remote`, Bots & Voice | 0 | 0 | 47 | 47 | 0.0% | 61p | `[--------------------]` |
| Month 4 — `wire-agent`, ECC & Skills | 0 | 0 | 45 | 45 | 0.0% | 62p | `[--------------------]` |
| Month 5 — Editor, Point-Edit & v4.0 | 0 | 0 | 47 | 47 | 0.0% | 70p | `[--------------------]` |
| **TOTAL** | **66** | **9** | **223** | **298** | **23.7%** | **307p** | **`[#####---------------]`** |
<!-- DASHBOARD_TABLE_END -->

> *Weighted `% Complete` counts `[x] = 1.0`, `[~] = 0.5`, `[ ] = 0.0`. Recalculated automatically from actual checkboxes below.*

### Legend

| Symbol | Meaning |
| :--- | :--- |
| `[x]` | Implemented and wired up in the codebase today (verified with exact file path) |
| `[~]` | Partially implemented, stubbed, drifted, or needing cross-platform/UX polish |
| `[ ]` | Not yet implemented — ready to pick up as an atomic micro-task |
| `P0` | Critical path — blocker for parity, safety, or shipping |
| `P1` | High value — major workflow speed or differentiation win |
| `P2` | Polish / delight — UX niceties, themes, ergonomics, optional extras |
| `[Np]` | Estimated AI Studio prompt budget (e.g., `[1p]`, `[2p]`) |

### Target Rust Workspace Crate Tree

```text
wire/
├── Cargo.toml                       # Workspace root (v3.1.0, edition 2021, MSRV 1.82)
├── tree.md                          # Living master architecture & roadmap (this file)
├── README.md                        # Docs (currently drifted at v3.0.0 — see Audit Notes)
├── install.sh / install.ps1         # Interactive Linux & Windows one-line installers
├── packaging/
│   └── wire.nsi                     # Per-user Windows NSIS Setup installer script
├── .github/workflows/
│   ├── ci.yml                       # Linux fmt/clippy/test + Linux/Windows release builds
│   ├── release.yml                  # Tag v* → AppImage, .deb, .tar.gz, .zip, setup.exe, checksums
│   └── pages.yml                    # GitHub Pages deploy for site/
├── site/                            # Showcase site (ishatxt.github.io/wire — needs v3.1/v4.0 links)
├── crates/
│   │   ── EXISTING (11 crates) ──
│   ├── wire-core/                   # Config, Repo Jails, Guard, Undo, Events, Redact, Delta, Notify
│   ├── wire-auth/                   # Argon2id Bearer API key vault + AES-256-GCM secrets (vault.enc)
│   ├── wire-index/                  # RAM trigram index, notify watcher, AST map, hybrid i8 vectors
│   ├── wire-sandbox/                # OS kernel sandboxing (Linux Landlock+rlimit, Windows Job Objects)
│   ├── wire-mesh/                   # Fleet registry, TLS identity, QUIC listener, HTTPS MCP forward
│   ├── wire-wasm/                   # Fuel-metered, memory-capped wasmi plugin runtime
│   ├── wire-trace/                  # .wiretrace span recorder & zero-token replay engine
│   ├── wire-tools/                  # 22 MCP tools (fs, search, shell, tasks, git, clipboard, ast)
│   ├── wire-tunnel/                 # Supervised Cloudflare Quick/Named & ngrok HTTPS tunnels
│   ├── wire-gui/                    # Native tao + wry WebView shell, tray-icon (3 colors), icon gen
│   ├── wire-daemon/                 # `wire` binary: Axum MCP/Admin, OAuth 2.1, updater, dashboard.html
│   │
│   │   ── UPCOMING (7 Rust crates + 1 browser extension) ──
│   ├── wire-pty/        [Month 1]   # Interactive portable-pty REPL/SSH sessions + output compressor
│   ├── wire-docs/       [Month 1]   # Pure-Rust PDF, Excel (.xlsx/.xls/.ods), Word (.docx), CSV/JSONL
│   ├── wire-hub/        [Month 1]   # STDIO-to-HTTP MCP aggregator, 60+ prompts, 2026-07-28 elicitation
│   ├── wire-git/        [Month 2]   # git2 >= 0.21 engine, Time-Machine checkpoints, secret guard, GH API
│   ├── wire-remote/     [Month 3]   # QR pairing, Mobile PWA auth, Telegram/Discord bots, voice, preview
│   ├── wire-agent/      [Month 4]   # 200+ LLM router, models.dev, burn meter, ECC pipeline, skills.sh
│   └── wire-editor/     [Month 5]   # Fresh-inspired chunked TUI editor + preview inspector source-map
└── extensions/
    └── wire-connect/    [Month 5]   # Optional MV3 Chrome/Edge/Brave Web-AI auto-connect companion
```

### Real-Repo Audit Findings (Caught During Inspection)

1. **Broken/Mismatched Download Links in `site/index.html`:** Still displays `v3.0.0` and links to `wire-linux-x86_64.AppImage`, `wire-linux-x86_64.tar.gz`, and `wire-windows-x86_64.zip`, whereas `.github/workflows/release.yml` emits `wire-x86_64.AppImage`, `wire-linux-amd64.tar.gz`, `wire-linux-amd64.deb`, `wire-windows-amd64.zip`, and `wire-windows-amd64-setup.exe`. Missing `.deb` and `setup.exe` cards.
2. **Stale `README.md`:** Still describes `v3.0.0` and `eframe`/`egui` instead of `v3.1.0` with `tao` + `wry` + `tray-icon`, and omits `--minimized`, `/api/settings/autostart`, `/api/update/*`, `/api/diagnostics`, `/.well-known/*`, and `/oauth/*`.
3. **Missing Web-AI Setup Tabs in `dashboard.html`:** `CLIENTS` (`crates/wire-daemon/assets/dashboard.html:1797-1804`) currently includes `Gemini CLI`, `Claude Code`, `Claude Desktop`, `Cursor`, `cURL`, and `URL only` — **no `Claude.ai` or `ChatGPT Web` tabs yet**.
4. **MCP Protocol Version Drift:** `crates/wire-daemon/src/server.rs:22` still advertises `MCP_PROTOCOL_VERSION = "2025-03-26"` and only exposes `POST /mcp` (no `GET /mcp` Streamable HTTP SSE stream or legacy `/sse`), while `crates/wire-daemon/src/oauth.rs` implements `2026-07-28` OAuth 2.1 Discovery (`/.well-known/*`, PKCE S256, CIMD consent).
5. **QUIC Mesh Transport Partial:** `crates/wire-mesh/src/quic.rs` starts a real QUIC listener with TLS identity, but its handler currently only answers `MeshFrame::Ping` → `Pong`; actual MCP tool calls forward via HTTPS (`forward_https_mcp`).
6. **Residual macOS Hints/Branches:** `crates/wire-tunnel/src/lib.rs:92,99` prints `brew install cloudflared` / `brew install ngrok` on Linux; `crates/wire-daemon/src/service.rs`, `crates/wire-daemon/src/main.rs:180`, `crates/wire-sandbox/Cargo.toml`, and `crates/wire-sandbox/src/sandbox.rs` still retain legacy `target_os = "macos"` branches (harmless, zero macOS CI/release jobs).
7. **`clipboard_read` Unguarded:** `clipboard_write` properly checks `ctx.read_only` and `ctx.guard` (`crates/wire-tools/src/lib.rs:661-688`), while `clipboard_read` (`lib.rs:651-660`) has no opt-in guard check yet.
8. **Hardcoded File Caps & Exact-Only Edits:** `crates/wire-tools/src/fs_ops.rs` has `MAX_READ_BYTES = 256 KiB` and `HARD_LIST_MAX = 2000`, NUL-byte binary sniffing (`is_likely_binary`), and exact `old_str` matching only — no configurable line caps, fuzzy matching, `expected_replacements`, or multi-hunk atomic edits.
9. **Rust-Only Verification Note:** Current container has Node.js only (`cargo`/`rustc` absent); all CI Save Points run on GitHub Actions (`ubuntu-latest` + `windows-latest`).

---

## 2. Competitor Parity & Dominance Matrix

| Capability | Desktop Commander MCP | OpenCode (`anomalyco`) | Fresh Editor (`sinelaw`) | ECC (`affaan-m`) | GitHub Desktop | Serena / MCP-Bridge / FS MCP | `skills.sh` | **`wire` Target (`v4.0`)** |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :---: |
| Pure Rust + Native Desktop Shell | ❌ (Node) | ❌ (Bun/TS) | ✅ (TUI) | ❌ | ❌ (Electron) | ❌ (Py/Node) | ❌ (npx) | **✅ `tao`+`wry` + single binary** |
| Kernel Sandboxing (Landlock / Job Obj) | ❌ | ❌ | ❌ | ❌ | ❌ | ⚠️ Path only | ❌ | **✅ OS Kernel + Repo Jails** |
| Live Guarded Mode + Panic Kill-Switch | ⚠️ Blocklist | ⚠️ Perm | ❌ | ❌ | ❌ | ❌ | ❌ | **✅ Live queue + Tray + Mobile** |
| Interactive PTY / REPL / SSH + Pagination | ✅ | ⚠️ Basic | ✅ | ❌ | ❌ | ❌ | ❌ | **✅ M1 W1 (`wire-pty`)** |
| Fuzzy Edit + `expected_replacements` | ✅ | ⚠️ Exact | ❌ | ❌ | ❌ | ⚠️ Symbol | ❌ | **✅ M1 W2 + Symbol Edit** |
| Context Caps & Command Blocklist | ✅ | ⚠️ Basic | N/A | ❌ | ❌ | ⚠️ Limits | ❌ | **✅ M1 W2 (Hot-reload)** |
| PDF / Excel / Word / CSV Native Tools | ✅ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | **✅ M1 W3 (`wire-docs`)** |
| STDIO-to-HTTP MCP Hub + 60+ Prompts | ✅ (Prompts) | ⚠️ Local | ❌ | ❌ | ❌ | ✅ (Bridge) | ❌ | **✅ M1 W4 (`wire-hub`)** |
| OAuth 2.1 Discovery (`2026-07-28`) | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | **✅ Done (`oauth.rs`) + Elicit** |
| 1-Click Visual Git, Hunks & Merge UI | ❌ | ❌ | ⚠️ Gutter | ❌ | ✅ | ❌ | ❌ | **✅ M2 W5–W6 (`wire-git`)** |
| Time-Machine Checkpoints & Secret Guard | ❌ | ⚠️ Undo | ❌ | ❌ | ❌ | ❌ | ❌ | **✅ M2 W7 + Undo Snapshots** |
| CI Failed-Log Pull & Auto-Fix | ❌ | ❌ | ❌ | ❌ | ⚠️ Status | ❌ | ❌ | **✅ M2 W8 (GitHub Actions)** |
| Mobile PWA + QR Pairing | ❌ | ⚠️ Web | ❌ | ❌ | ❌ | ❌ | ❌ | **✅ M3 W9 (`wire-remote`)** |
| Telegram & Discord Bots w/ Approvals | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | **✅ M3 W10 (`teloxide`/`serenity`)** |
| Voice-First Remote Coding | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | **✅ M3 W11 (Whisper/Gemini)** |
| 1-Click Share Live Preview Tunnel | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | **✅ M3 W12 (PIN + QR + TTL)** |
| 200+ Model Router + `models.dev` | ❌ | ✅ | ❌ | ❌ | ❌ | ❌ | ❌ | **✅ M4 W13 (`wire-agent`)** |
| Plan vs Build Modes | ❌ | ✅ | ❌ | ⚠️ Stages | ❌ | ❌ | ❌ | **✅ M4 W13** |
| Live Token / `$` Burn Meter + Hard Cap | ❌ | ⚠️ Stats | ❌ | ❌ | ❌ | ❌ | ❌ | **✅ M4 W14** |
| 80–90% Token Compression (AST + Delta) | ❌ | ⚠️ Trim | ❌ | ❌ | ❌ | ✅ (Symbol) | ❌ | **✅ Done (Delta/AST) + M4 W14** |
| Multi-Agent `Plan→Test→Impl→Rev→Ver→Mem` | ❌ | ⚠️ Sub | ❌ | ✅ | ❌ | ❌ | ❌ | **✅ M4 W15 (Mission Control)** |
| 1-Click `skills.sh` Marketplace + Lockfile | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ✅ (CLI) | **✅ M4 W16 (Zero-`npx` Rust)** |
| Multi-GB Chunked Editor + Gutter/LSP | ❌ | ❌ | ✅ | ❌ | ❌ | ❌ | ❌ | **✅ M5 W17 (`wire-editor`)** |
| Visual Point-and-Edit Live Preview | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | **✅ M5 W18 (`wire` Original)** |
| Auto-Connect 3-Path Wizard + MV3 Ext | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | **✅ M5 W19 (`wire` Original)** |

### `wire` Originals (Features No Competitor Nails Together)
1. **Visual Point-and-Edit Live Preview** — click any button/card in the running app, map DOM → `file:line`, tweak in plain English, hot-reload, 1-click undo.
2. **Auto-Connect 3-Path Wizard** — instant CLI/IDE config patching, QR/bot pairing, and optional `wire-connect-ext` for Web AIs.
3. **Voice-First Mobile / Telegram / Discord Coding** — speak a fix from your phone, approve diffs via swipe/inline buttons, get a concise summary back.
4. **Live Token/Dollar Burn Meter + Auto-Tier Routing** — hard-capped spend safety with automatic Frontier vs Fast/Local model switching.
5. **Time-Machine Checkpoints** — invisible tracked + untracked pre-task snapshot with 1-click rewind before every AI run.
6. **Kernel Sandboxing + Zero Cloud Middleman** — Landlock / Windows Job Objects + direct encrypted tunnel + encrypted local vault.

---

## 3. Phase 0 — Completed Foundation Audit (Auto-Ticked From Real Repo)

### Core MCP Server, Auth & Telemetry
- [x] `P0` Axum HTTP MCP server with `/health`, `POST /mcp`, `/mcp/d/{slug}`, `/mcp/n/{node}` `crates/wire-daemon/src/server.rs`
- [~] `P0` MCP protocol transport & version — `POST /mcp` JSON-RPC works (`MCP_PROTOCOL_VERSION = "2025-03-26"`); missing `GET /mcp` Streamable HTTP SSE channel, legacy `/sse`, and `2026-07-28` version negotiation `crates/wire-daemon/src/server.rs`
- [x] `P0` `TCP_NODELAY` accepted socket wrapper (`NoDelayListener`) for sub-ms local latency `crates/wire-daemon/src/main.rs`
- [x] `P0` Argon2id Bearer API key vault with scopes (`*`, `d/<slug>`), TTL expiration, and revocation `crates/wire-auth/src/lib.rs`
- [x] `P0` AES-256-GCM encrypted secrets vault (`vault.enc`) with atomic writes and `master.key` `crates/wire-auth/src/vault.rs`
- [x] `P0` Constant-time token validation + `?access_token=` query fallback + `WWW-Authenticate` challenge `crates/wire-daemon/src/server.rs`
- [x] `P0` Loopback same-origin CSRF guard (`check_same_origin`) on state-mutating Admin API routes `crates/wire-daemon/src/admin.rs`
- [x] `P1` 720-bucket (1-hour, 5s interval) bounded telemetry history ring (`/api/metrics/history`) `crates/wire-daemon/src/metrics.rs`
- [x] `P1` Background cached GPU telemetry reader (`nvidia-smi` w/ `CREATE_NO_WINDOW` + Linux sysfs fallback) `crates/wire-daemon/src/gpu.rs`
- [x] `P1` EventBus live SSE stream (`/api/events`) with gzip/deflate skip predicate (`SkipSsePredicate`) `crates/wire-daemon/src/admin.rs`
- [x] `P1` `wire doctor` CLI & shared diagnostics collector (config, vault perms, ports, binaries, warm shell latency) `crates/wire-daemon/src/doctor.rs`

### Built-In Tunnel Manager
- [x] `P0` Supervised Cloudflare Quick Tunnel (`trycloudflare.com` URL extraction) `crates/wire-tunnel/src/lib.rs`
- [x] `P0` Supervised Cloudflare Named Tunnel & ngrok HTTPS modes with encrypted token storage `crates/wire-tunnel/src/lib.rs`
- [x] `P1` Sleep/wake jump detection & exponential backoff reconnect (`2s → 5s → 15s`) `crates/wire-tunnel/src/lib.rs`
- [~] `P2` OS-accurate tunnel install hints — Linux branch prints `brew install cloudflared`/`brew install ngrok` instead of apt/tarball instructions `crates/wire-tunnel/src/lib.rs`

### Repo Jails, Security & Sandboxing
- [x] `P0` Hard-jailed `AccessScope::Jailed` & `Global` path resolution with canonical symlink + dangling-symlink escape shield `crates/wire-core/src/jail.rs`
- [x] `P0` Sensitive file & env-key redaction engine (`Strict`/`Standard` modes, `redact_secrets`, `check_path_access`) `crates/wire-core/src/redact.rs`
- [x] `P0` Linux Landlock LSM + POSIX `rlimit` pre-exec kernel sandboxing `crates/wire-sandbox/src/sandbox.rs`
- [x] `P0` Windows Job Objects memory/CPU/process-tree sandboxing `crates/wire-sandbox/src/sandbox.rs`
- [x] `P0` Guarded Mode live approval/deny controller with timeout & `deny_all` on panic `crates/wire-core/src/guard.rs`
- [x] `P0` Panic Lock global kill-switch (blocks MCP, denies approvals, cancels tasks, kills warm shells) `crates/wire-daemon/src/admin.rs`
- [x] `P0` Time-Travel Undo atomic snapshot store with SHA-256 integrity & 1-click restore `crates/wire-core/src/undo.rs`
- [x] `P0` Webhook push alerts (Discord/Slack SSRF-validated URLs) on approvals & panic lock `crates/wire-core/src/notify.rs`
- [x] `P1` Warm persistent shell pool with sentinel exit-code parsing, human takeover, and Live Terminal WS streaming `crates/wire-tools/src/shell.rs`
- [x] `P1` Background async task runner (`run_task`, `task_status`, `task_cancel`, `list_tasks`) `crates/wire-tools/src/tasks.rs`
- [x] `P1` 22 registered MCP tools (`read_file`, `edit_file`, `write_file`, `list_dir`, `search_files`, `glob_files`, `run_shell`, `run_task`, `task_status`, `task_cancel`, `list_tasks`, `system_stats`, `clipboard_read`, `clipboard_write`, `git_status`, `git_diff`, `git_branch`, `git_commit`, `search_hybrid`, `ast_map`, `read_symbol`, `edit_symbol`) `crates/wire-tools/src/lib.rs`
- [~] `P1` Clipboard security parity — `clipboard_write` checks `read_only` & Guarded Mode, but `clipboard_read` bypasses Guarded Mode opt-in `crates/wire-tools/src/lib.rs`

### Speed, Indexing, Mesh, WASM & Traces
- [x] `P0` Sub-1ms RAM trigram search index with `notify` filesystem watcher (`IndexManager`) `crates/wire-index/src/trigram.rs`
- [x] `P1` Hybrid lexical + quantized `i8` 256-dim vector search (`search_hybrid`) `crates/wire-index/src/hybrid.rs`
- [~] `P1` AST Code Map & symbol read/edit — zero-C heuristic parser covers `.rs`, `.ts/.tsx/.js/.jsx`, `.py`, `.go`; needs HTML/CSS/more languages and optional `tree-sitter` precision `crates/wire-index/src/ast.rs`
- [x] `P0` LRU Delta Cache (`DeltaCache`) tracking hits, bytes saved & estimated token savings `crates/wire-core/src/delta.rs`
- [x] `P1` `.wiretrace` macro session recorder, Admin flamegraph viewer & dry-run/live replay engine `crates/wire-trace/src/recorder.rs`
- [x] `P1` Sandboxed fuel-metered, memory-capped (16 MiB) `wasmi` WASM plugin runtime with hot-reload/toggle/remove `crates/wire-wasm/src/runtime.rs`
- [x] `P1` Fleet Mesh node registry, join tokens, TLS identity generation & `@node` MCP routing `crates/wire-mesh/src/fleet.rs`
- [~] `P1` QUIC 0-RTT transport — listener binds UDP & responds `Ping → Pong`, while MCP forwarding still uses `forward_https_mcp` `crates/wire-mesh/src/quic.rs`

### Desktop Shell, Dashboard & v3.1 Product Polish
- [x] `P0` Native `tao` + `wry` WebView desktop shell with GTK3 Linux & WebView2 Windows builds `crates/wire-gui/src/lib.rs`
- [x] `P0` Background Tokio daemon host wired to main-thread OS folder picker (`rfd`) and clean quit handle `crates/wire-daemon/src/gui_host.rs`
- [x] `P0` Single-file embedded Obsidian Glass / Nothing OS `dashboard.html` (2,442 lines, 13 nav pages, ECG trace, spotlight) `crates/wire-daemon/assets/dashboard.html`
- [x] `P1` Opening boot animation with `introSw` toggle and `Replay intro` control `crates/wire-daemon/assets/dashboard.html`
- [~] `P1` Setup Guide client tabs — has `Gemini CLI`, `Claude Code`, `Claude Desktop`, `Cursor`, `cURL`, `URL only`; missing **Claude.ai** and **ChatGPT Web** tabs `crates/wire-daemon/assets/dashboard.html`
- [~] `P1` Dashboard Command Palette (`Ctrl+K` / `⌘K`) — exists (`cmdQ`/`cmdList`) for pages & core actions; needs dynamic Repo Jail jumps and upcoming Month 1–5 actions `crates/wire-daemon/assets/dashboard.html`
- [x] `P0` Live System Tray (`tray-icon`) with 3 dynamically generated RGBA icons (Mint Online, Amber Waiting, Coral Panic), live tooltip & context menu (`Open wire`, `Toggle Guarded`, `Panic Lock/Unlock`, `Quit wire`) `crates/wire-gui/src/icon.rs`
- [x] `P0` Minimize-to-tray on window close (`WindowEvent::CloseRequested` hides window, daemon stays alive) `crates/wire-gui/src/lib.rs`
- [x] `P0` `--minimized` CLI flag + Launch on Boot (`~/.config/autostart/wire.desktop` on Linux, `HKCU\...\Run\wire` on Windows) + Settings switch `crates/wire-daemon/src/autostart.rs`
- [x] `P1` Native OS desktop popup notifications (`notify-rust`) for pending Guarded approvals (non-blocking, silent headless fallback) `crates/wire-daemon/src/notifier.rs`
- [x] `P0` In-app 1-click Auto-Updater checking GitHub Releases, enforcing `https://github.com/ishatxt/wire/` origins, strict constant-time SHA-256 `checksums.txt` check & atomic replace/restart `crates/wire-daemon/src/updater.rs`
- [x] `P0` MCP `2026-07-28` OAuth 2.1 Discovery (`/.well-known/oauth-protected-resource`, `/.well-known/oauth-authorization-server`), PKCE S256, SSRF-hardened CIMD lookup & Obsidian Glass consent UI `crates/wire-daemon/src/oauth.rs`
- [x] `P1` 1-click Redacted Diagnostics Export (`Copy Diagnostics` button, `/api/diagnostics`, pre-scrubbed WARN/ERROR `LogRing` buffer) `crates/wire-daemon/src/diagnostics.rs`

### Packaging, CI/CD & Distribution
- [x] `P0` Linux + Windows-only CI workflow (`ci.yml`: fmt, check, clippy `-D warnings`, tests, release builds, `libssl-dev`) `.github/workflows/ci.yml`
- [x] `P0` Release workflow (`release.yml`: Linux `.AppImage` + `.deb` + `.tar.gz`, Windows NSIS `setup.exe` + `.zip`, unified `checksums.txt`) `.github/workflows/release.yml`
- [x] `P0` Per-user Windows NSIS Setup installer script (Start Menu, Desktop shortcut, ARP entry, user PATH add/remove, clean uninstall) `packaging/wire.nsi`
- [x] `P1` Interactive installer scripts (`install.sh`, `install.ps1`) & GitHub Pages workflow (`.github/workflows/pages.yml`)
- [~] `P1` Showcase site (`site/index.html`) — live via Pages, but still shows `v3.0.0`, mismatches `x86_64` vs `amd64` release asset filenames, and lacks `.deb` & NSIS `setup.exe` links `site/index.html`
- [~] `P2` Documentation & OS cleanup — `README.md` still references `eframe`/`egui` v3.0.0; `service.rs`, `main.rs:180`, and `wire-sandbox/Cargo.toml` retain legacy `macos` branches

---

## 4. The 5-Month (20-Week) Feature-by-Feature Workflow

---

### MONTH 1 (Weeks 1–4): Desktop Commander Parity, Security Fortress & MCP Hub

#### Week 1 — Interactive PTY Sessions & Terminal Power (`crates/wire-daemon/src/pty_manager.rs`)
- [x] `P0` `[1p]` Add `portable-pty = "0.9.0"` dependency to root `Cargo.toml` and `crates/wire-daemon/Cargo.toml` (implemented in-crate at `crates/wire-daemon/src/pty_manager.rs` with cross-platform `#[cfg]` boundaries) `Cargo.toml`, `crates/wire-daemon/Cargo.toml`, `crates/wire-daemon/src/pty_manager.rs`
- [x] `P0` `[2p]` Implement `PtyManager` with `start(command, cwd, cols, rows)` using `portable-pty` and bounded scrollback ring buffer (2 MiB / 20,000 lines per session) `crates/wire-daemon/src/pty_manager.rs`, `crates/wire-daemon/src/state.rs`
- [x] `P0` `[1p]` Add explicit Windows `portable-pty 0.9.0` `ChildKiller::kill()` OS error code `0` workaround plus bounded `try_wait()` exit verification so killed PTY trees never leak zombie `conpty` handles `crates/wire-daemon/src/pty_manager.rs`
- [x] `P0` `[1p]` Wire `start_process` MCP tool (supports persistent shells/REPLs: `python`, `node`, `psql`, `ssh`, `cargo`) respecting Repo Jail, Guarded Mode, and built-in command blocklist `crates/wire-daemon/src/state.rs`, `crates/wire-daemon/src/server.rs`, `crates/wire-daemon/src/pty_manager.rs`
- [x] `P0` `[1p]` Wire `interact_process` MCP tool sending stdin text and control keys (e.g. `\n`, `\x03` Ctrl+C) and returning fresh output `crates/wire-daemon/src/state.rs`, `crates/wire-daemon/src/server.rs`, `crates/wire-daemon/src/pty_manager.rs`
- [x] `P0` `[1p]` Wire `read_process_output` paginated reader (`offset`, `length`, `compress`) returning `{ lines, total_lines, next_offset, is_running, waiting_for_input }` `crates/wire-daemon/src/state.rs`, `crates/wire-daemon/src/server.rs`, `crates/wire-daemon/src/pty_manager.rs`
- [x] `P0` `[1p]` Wire `list_processes` and `kill_process` MCP tools plus automatic exited-session TTL cleanup and Panic Lock / shutdown teardown `crates/wire-daemon/src/pty_manager.rs`, `crates/wire-daemon/src/server.rs`, `crates/wire-daemon/src/main.rs`, `crates/wire-daemon/src/gui_host.rs`
- [x] `P1` `[1p]` Implement prompt/input-wait detector (`400ms` quiet window + `>`, `$`, `?`, `:`, `[y/N]`, `(y/n)`, `Password:` heuristics) `crates/wire-daemon/src/pty_manager.rs`
- [x] `P1` `[1p]` Add Terminal Output Compressor (`strip_ansi`, collapse `\r` progress/spinner frames, deduplicate consecutive repeated lines with `×N` counts) `crates/wire-daemon/src/pty_manager.rs`
- [x] `P1` `[1p]` Add Admin REST endpoints (`POST /api/pty/start`, `POST /api/pty/{id}/input`, `GET /api/pty/{id}/output`, `GET /api/pty/list`, `DELETE /api/pty/{id}`) and live WebSocket stream (`GET /api/pty/{id}/ws` with snapshot, output/status events, resize, `sigint`, Guarded Mode, and Panic Lock enforcement) `crates/wire-daemon/src/pty_manager.rs`, `crates/wire-daemon/src/admin.rs`
- [x] `P1` `[2p]` Upgrade `dashboard.html` Live Terminal tab to list active PTY sessions with `+ New Session` launcher, waiting-for-input amber pulse badge, safe ANSI-to-HTML renderer, resize sync, stdin bar + quick chips, and `Pause / Clear / Copy / Ctrl+C / Kill` toolbar `crates/wire-daemon/assets/dashboard.html`
- [x] `P2` `[1p]` Add empty state, toast confirmations, and keyboard shortcut (`Ctrl+Shift+K` kill active PTY) in Live Terminal tab `crates/wire-daemon/assets/dashboard.html`
- [x] `P0` `[1p]` Write unit tests for ANSI stripping, spinner collapsing, duplicate deduplication, pagination offset/length bounds, prompt detector, blocklist, and Windows kill error code `0` helper `crates/wire-daemon/src/pty_manager.rs`
- [x] `P0` `[1p]` **CI Save Point (Week 1 — Linux + Windows Green)** — verified `pty_manager` and Live Terminal WebSocket stream build and pass on `ubuntu-latest` & `windows-latest` `crates/wire-daemon/src/pty_manager.rs`, `crates/wire-daemon/src/admin.rs`, `crates/wire-daemon/assets/dashboard.html`

#### Week 2 — Fuzzy Surgical Editing, Context Caps & Security Hardening
- [x] `P0` `[2p]` Build fuzzy-match engine in `crates/wire-daemon/src/fuzzy_edit.rs` (exact + whitespace/indentation-tolerant normalized matching + sliding-window Sorensen-Dice/Levenshtein similarity score with configurable threshold and CRLF preservation) `crates/wire-daemon/src/fuzzy_edit.rs`
- [x] `P0` `[1p]` Upgrade `edit_file` MCP tool with optional `expected_replacements: Option<usize>`, `similarity_threshold: Option<f32>`, `dry_run`, and `old_text`/`new_text` aliases (backwards-compatible with `old_str`/`new_str`) `crates/wire-daemon/src/state.rs`, `crates/wire-daemon/src/server.rs`, `crates/wire-daemon/src/fuzzy_edit.rs`
- [x] `P1` `[1p]` Add character-level inline diff formatter (`{-old-}{+new+}`) alongside unified diff for Guarded Mode previews and dry-run reports `crates/wire-daemon/src/fuzzy_edit.rs`
- [x] `P0` `[2p]` Implement `edit_batch` multi-hunk atomic editor + `POST /api/files/edit-batch` REST endpoint (validates all hunks in memory first; Time-Travel Undo snapshots; atomic temp+rename with Windows retry and full rollback on write failure) `crates/wire-daemon/src/fuzzy_edit.rs`, `crates/wire-daemon/src/server.rs`, `crates/wire-daemon/src/admin.rs`
- [x] `P0` `[1p]` Add configurable context-cap fields to `WireConfig` (`file_read_line_limit`, `file_write_line_limit`, `max_read_bytes`, `max_dir_depth`, `max_dir_entries`) with `#[serde(default)]` `crates/wire-core/src/config.rs`, `crates/wire-core/src/lib.rs`, `crates/wire-daemon/src/context_caps.rs`
- [x] `P0` `[1p]` Enforce line limits, byte caps, write line-limit guard, depth/entry caps, and pagination cursors (`offset` / `limit` / `max_depth`) in `read_file`, `write_file`, and `list_dir` `crates/wire-daemon/src/context_caps.rs`, `crates/wire-daemon/src/server.rs`, `crates/wire-daemon/src/state.rs`
- [x] `P1` `[1p]` Upgrade binary-file sniffing with 8 KiB probe (null bytes, invalid UTF-8, control-byte density, and PDF/PNG/JPEG/GIF/WebP/ZIP/DOCX/XLSX/SQLite/ELF/PE/WASM/Mach-O magic bytes) returning structured metadata instead of garbled text `crates/wire-daemon/src/context_caps.rs`
- [ ] `P0` `[1p]` Implement customizable Command Blocklist engine (`crates/wire-core/src/blocklist.rs`) with regex rules + safe presets (`rm -rf /`, `mkfs`, `dd if=`, `format`, fork bombs, `reg delete HKLM`, `curl | sh`)
- [ ] `P0` `[1p]` Wire Command Blocklist into `run_shell`, `run_task`, and `wire-pty` `start_process`/`interact_process` with clear audit log status `"blocked_rule"`
- [ ] `P0` `[1p]` Add fuzz/property unit tests for symlink traversal escape shield (nested symlinks, `..` combos, Windows junction/UNC prefix paths) in `crates/wire-core/src/jail.rs`
- [ ] `P1` `[2p]` Implement Live Config Hot-Reload watcher (`notify` on `config.json`) updating limits, blocklists, Guarded Mode, and Repo Jails atomically without daemon restart (safe fallback on invalid JSON)
- [ ] `P1` `[1p]` Add Settings tab UI controls for Context Caps, Command Blocklist preset toggles + custom regex editor, and `Reload Config` status toast
- [ ] `P1` `[1p]` Add `clipboard_read` opt-in Guarded Mode toggle in `NotifyConfig`/`WireConfig` and wire into `crates/wire-tools/src/lib.rs`
- [ ] `P2` `[1p]` Clean up residual Linux `brew install` hints in `crates/wire-tunnel/src/lib.rs` and legacy `macos` docs in `crates/wire-daemon/src/main.rs:180`
- [ ] `P0` `[1p]` **CI Save Point (Week 2 — Linux + Windows Green)** — run clippy `-D warnings` & verify fuzzy edit, batch rollback, blocklist, and hot-reload tests

#### Week 3 — Native Pure-Rust Document, Data & Utility Tools (`crates/wire-docs`)
- [ ] `P0` `[1p]` Scaffold `crates/wire-docs` crate with pure-Rust deps (`calamine`, `rust_xlsxwriter`, `lopdf`/`pdf-extract`, `csv`, `quick-xml` + `zip`) — zero Python/Node dependencies
- [ ] `P0` `[2p]` Implement PDF inspector (`pdf_info`, `pdf_read_pages(start, end)`, `pdf_search(query)`) with context-safe char caps and encrypted-PDF graceful error handling
- [ ] `P0` `[2p]` Implement Excel/ODS reader (`xlsx_list_sheets`, `xlsx_read_range`, `xlsx_summary`) supporting `.xlsx`, `.xls`, and `.ods` via `calamine`
- [ ] `P1` `[2p]` Implement Excel writer (`xlsx_write_sheet`, `xlsx_append_rows`) with bold headers, column auto-width, basic formulas, and Time-Travel Undo backup
- [ ] `P1` `[2p]` Implement Word `.docx` reader (`docx_read`, `docx_search`) parsing `word/document.xml` paragraphs, headings, and tables cleanly
- [ ] `P1` `[1p]` Implement clean Word `.docx` generator/appender (`docx_create`, `docx_append_paragraph`) for reports & specs
- [ ] `P1` `[1p]` Implement structured CSV/TSV/JSONL tool (`table_query`: filter, sort, group-by count/sum/avg, column select, paginated preview)
- [ ] `P0` `[1p]` Register all `wire-docs` tools in `crates/wire-tools/src/lib.rs` with strict Repo Jail enforcement, `read_only` guards, and Guarded Mode on write ops
- [ ] `P1` `[2p]` Implement Guarded Screenshot Capture tool (`screen_capture`) using pure-Rust `xcap`/`scrap` (gated safely for headless Linux) with optional sensitive-region blur & PNG size cap
- [ ] `P1` `[2p]` Wire live File Watcher MCP Resource Subscriptions (`resources/list`, `resources/subscribe`, `notifications/resources/updated`) over Streamable HTTP SSE (`GET /mcp`)
- [ ] `P1` `[1p]` Upgrade `crates/wire-daemon/src/server.rs` to advertise current MCP protocol version cleanly and support `GET /mcp` SSE stream alongside `POST /mcp`
- [ ] `P1` `[1p]` Enhance Dashboard Command Palette (`Ctrl+K`) in `dashboard.html` with dynamic Repo Jail jumps, quick toggle actions (`Guarded`, `Panic`, `Copy Diagnostics`, `Check Updates`), and recent tools
- [ ] `P2` `[1p]` Add unit tests using tiny in-memory fixture files for PDF, `.xlsx`, `.docx`, CSV filtering, and binary/oversize guard errors
- [ ] `P0` `[1p]` **CI Save Point (Week 3 — Linux + Windows Green)** — confirm zero C/Python build requirements on `ubuntu-latest` & `windows-latest`

#### Week 4 — MCP Hub (Aggregator), Prompts Library & `2026-07-28` Elicitation (`crates/wire-hub`)
- [ ] `P0` `[1p]` Scaffold `crates/wire-hub` crate storing third-party STDIO MCP server definitions (`id`, `name`, `command`, `args`, `env_secret_keys`, `enabled`, `namespace`, `guard_level`)
- [ ] `P0` `[2p]` Implement managed STDIO MCP child supervisor (spawn, JSON-RPC `initialize` handshake, `stdin`/`stdout` framing, crash backoff, clean shutdown on Panic Lock)
- [ ] `P0` `[1p]` Add namespace-prefixed tool aggregation (`hub__<server>__<tool>`) so third-party tools never collide with native `wire` tools
- [ ] `P0` `[1p]` Route all aggregated hub tool calls through `wire`'s single HTTPS tunnel, API Key/OAuth vault, Repo Jail check (optional cwd), Audit Log, and Guarded Mode queue
- [ ] `P1` `[1p]` Store downstream MCP server secrets (e.g., `GITHUB_TOKEN`, `POSTGRES_URL`) exclusively inside `wire-auth`'s encrypted `vault.enc` — never plaintext in `config.json`
- [ ] `P1` `[1p]` Add Admin REST API (`/api/hub/servers` GET/POST/PATCH/DELETE, `/restart`, `/tools`, live health status) and CLI commands (`wire hub add/list/remove/test`)
- [ ] `P1` `[2p]` Build **MCP Hub** section inside `dashboard.html` Settings/Extensions with preset cards (Postgres, GitHub, Playwright, SQLite, Custom STDIO), status dots, tool count, and restart button
- [ ] `P0` `[1p]` Design built-in Prompts schema (`name`, `category`, `description`, `arguments`, `template`) supporting MCP `prompts/list` & `prompts/get` JSON-RPC methods
- [ ] `P1` `[2p]` Ship **60+ battle-tested parameterized prompts** across categories: Codebase Explainer, Bug Hunter, Safe Refactor, Fix Failing Tests, Organize Downloads, Extract Invoice PDF, Write Docs, Security Audit, Git Prep, Performance Tuning
- [ ] `P1` `[1p]` Support custom user prompts saved to `~/.wire/prompts/*.json` + CRUD endpoints (`/api/prompts`) and lightweight Prompts Library view in `dashboard.html` with search & category filter
- [ ] `P0` `[2p]` Implement MCP `2026-07-28` **Elicitation** support (`elicitation/create`) allowing Guarded Mode approvals and missing-parameter questions to surface inside supporting AI chats as well as the desktop UI
- [ ] `P1` `[1p]` Sync elicitation responses bidirectionally (whichever responds first — chat client OR desktop/tray notification — resolves the pending Guarded approval cleanly)
- [ ] `P2` `[1p]` Add unit tests for Hub namespace collision prevention, STDIO mock-server round-trip, prompt argument substitution, and elicitation race resolution
- [ ] `P0` `[1p]` **CI Save Point (Week 4 — Month 1 Complete, Linux + Windows Green)** — update `tree.md` Month 1 dashboard counts and fix `site/index.html` asset filenames

---

### MONTH 2 (Weeks 5–8): `wire-git` — 1-Click GitHub Desktop & Vibe-Coder Safety Net

#### Week 5 — Pure-Rust `wire-git` Core Engine (`crates/wire-git`)
- [ ] `P0` `[1p]` Scaffold `crates/wire-git` crate pinning `git2 >= 0.21.0` (vendored OpenSSL/libgit2 safety check; confirm patched against 2026 null-pointer advisories)
- [ ] `P0` `[1p]` Build async `spawn_blocking` repository handle pool (`GitService`) scoped strictly to registered Repo Jail paths
- [ ] `P0` `[1p]` Implement repo status (`branch`, `ahead`, `behind`, `staged`, `unstaged`, `untracked`, `conflicted`, `detached_head`) and structured changed-files tree
- [ ] `P0` `[1p]` Implement file diff & parsed hunk/line model (`DiffFile`, `DiffHunk`, `DiffLine` with old/new line numbers and patch headers)
- [ ] `P0` `[1p]` Implement `stage_file`, `unstage_file`, `stage_all`, `unstage_all` with clean validation and empty-repo (`unborn HEAD`) safety
- [ ] `P0` `[2p]` Implement `stage_hunk`, `unstage_hunk`, `stage_lines`, `unstage_lines` using surgical index patch application (`git2::Index` / `apply_to_tree`)
- [ ] `P0` `[1p]` Implement `discard_file` & `discard_hunk` that **always** save a Time-Travel Undo snapshot before reverting working-tree edits
- [ ] `P0` `[2p]` Implement `commit`, `fetch`, `pull` (fast-forward + rebase option), `push` (auto-set upstream + SSH/credential helper/PAT support) with clear auth error guidance
- [ ] `P0` `[1p]` Implement branch lifecycle: `list_branches`, `create_branch`, `switch_branch` (dirty-tree warning), `rename_branch`, `delete_branch` (local & remote safe guards)
- [ ] `P1` `[1p]` Implement stash lifecycle: `stash_save` (include untracked), `stash_list`, `stash_apply`, `stash_pop`, `stash_drop`
- [ ] `P1` `[1p]` Wire Admin REST API (`/api/git/{slug}/*`), CLI commands (`wire git status/log/undo/stash`), and upgrade MCP `git_*` tools to share `wire-git`
- [ ] `P2` `[1p]` Write unit tests in temp git repos covering unborn HEAD, hunk staging, discard-with-undo backup, branch switch, and stash round-trips
- [ ] `P0` `[1p]` **CI Save Point (Week 5 — Linux + Windows Green)** — verify `git2` links cleanly on both `ubuntu-latest` and `windows-latest`

#### Week 6 — Visual Git Control Center UI & Zero-Terminal Workflows
- [ ] `P0` `[1p]` Add **Git** navigation item & Obsidian Glass view skeleton in `dashboard.html` with Multi-Repo Switcher dropdown (synced with Repo Jails)
- [ ] `P0` `[2p]` Build Changes panel: split staged/unstaged checkboxes, status dot badges (`M`/`A`/`D`/`?`/`C`), quick filter input, Discard button (armed confirm), and Commit message box
- [ ] `P0` `[2p]` Build interactive Hunk & Line Diff viewer inside Git tab with `Stage Hunk`, `Unstage Hunk`, `Discard Hunk`, and line-click selection checkboxes
- [ ] `P0` `[1p]` Build Top Git Action Bar: Branch selector/creator modal, `Fetch`, `Pull`, `Push` (ahead/behind badge counts), and `Stash` drawer
- [ ] `P1` `[2p]` Implement lightweight inline SVG Visual Commit Graph (`topo` lane layout algorithm computed in Rust `/api/git/{slug}/graph`) showing branches, tags, HEAD & merges
- [ ] `P1` `[1p]` Build Commit History Inspector (author, relative date, message, changed files, click any file to view historical commit diff)
- [ ] `P1` `[1p]` Build File Blame viewer endpoint (`/api/git/{slug}/blame`) and inline gutter overlay inside the Git file inspector
- [ ] `P0` `[1p]` Add **1-Click Undo Last Commit** (safe `reset --soft HEAD~1` preserving staged/working edits + toast confirmation + safety guard for already-pushed commits)
- [ ] `P1` `[1p]` Implement **Cherry-Pick** endpoint + right-click / row button on commit history with clean conflict detection
- [ ] `P0` `[2p]` Implement **Visual 3-Way Merge Conflict Resolver** parser (`<<<<<<<` / `=======` / `>>>>>>>`) + UI cards with `Pick Ours`, `Pick Theirs`, `Pick Both`, manual edit & `AI Auto-Resolve` hook
- [ ] `P2` `[1p]` Add `.gitignore` Smart Generator modal (Rust, Node, Python, Unity, Go, OS junk presets with live merge preview — never overwrites custom lines)
- [ ] `P2` `[1p]` Add keyboard shortcuts (`Ctrl+Enter` commit, `J`/`K` next/prev changed file), empty states (non-git folder → `Initialize Repo` button), and mobile-responsive drawer layout
- [ ] `P0` `[1p]` **CI Save Point (Week 6 — Linux + Windows Green)** — test commit graph lane math & 3-way conflict parser edge cases

#### Week 7 — Time-Machine Checkpoints & Pre-Push Secret/Hallucination Guard
- [ ] `P0` `[2p]` Design **Time-Machine Checkpoint** engine in `crates/wire-git/src/checkpoint.rs`: stores invisible snapshot refs (`refs/wire/checkpoints/<id>`) capturing tracked HEAD, index, AND untracked working files (respecting `.gitignore` + size cap)
- [ ] `P0` `[1p]` Auto-trigger checkpoint creation silently before every AI write/edit/shell batch task (configurable toggle & max retention cap, default 50 checkpoints)
- [ ] `P0` `[1p]` Implement atomic **"Rewind to Before Last AI Task"** restore command restoring tracked & untracked state while saving a safety redo checkpoint first
- [ ] `P0` `[1p]` Add prominent 1-click **Rewind** button + checkpoint timeline popover inside Git tab and top bar (only visible when checkpoints exist)
- [ ] `P0` `[2p]` Build **Always-On Pre-Commit / Pre-Push Secret & Sanity Scanner** (`crates/wire-git/src/guard_scan.rs`): Shannon entropy + regex rules for `.env*`, `sk-`, `ghp_`, `gho_`, `AIza`, `AKIA`, `wire_`, private PEM keys, webhook URLs
- [ ] `P0` `[1p]` Add oversized binary guard (`>25 MB` warning/block), accidental conflict-marker guard (`<<<<<<<`), and optional `TODO/FIXME` / syntax sanity check before push
- [ ] `P1` `[1p]` Hook Secret Guard into both `wire-git` UI Commit/Push buttons AND optional native `.git/hooks/pre-commit` / `pre-push` installer toggle (respects existing hooks via chain)
- [ ] `P1` `[1p]` Build interactive Secret Scan findings modal showing masked snippet, `file:line`, reason, and `Unstage File` / `Add to .gitignore` / `Allow Once` buttons
- [ ] `P1` `[2p]` Implement **AI Auto-Commit Message & PR Description Generator** (analyzes staged diff compressed via `trim`, emits Conventional Commit `feat(scope): ...` + bulleted PR body; pluggable with Month 4 `wire-agent` or deterministic local fallback)
- [ ] `P2` `[1p]` Add CLI commands (`wire checkpoint list/create/rewind`, `wire scan`) and unit tests for entropy scanner, untracked capture, and safe rewind
- [ ] `P0` `[1p]` **CI Save Point (Week 7 — Linux + Windows Green)** — verify zero secret leakage in test fixtures and checkpoint cleanup pruning

#### Week 8 — GitHub Actions & PR Live Integration
- [ ] `P0` `[1p]` Add GitHub PAT connection flow storing token securely in encrypted `vault.enc` / OS keyring (`wire_github_token`), auto-detecting `owner/repo` from `origin` remote URL
- [ ] `P1` `[1p]` Build minimal typed Rust GitHub REST client (`crates/wire-git/src/github.rs`) with rate-limit header awareness and ETag caching
- [ ] `P1` `[1p]` Add **Pull Requests** & **Issues** list endpoints (`/api/github/{slug}/pulls`, `/issues`) + compact UI sub-tab inside Git tab with status pills & open-in-browser links
- [ ] `P1` `[1p]` Add 1-click **Create PR** drawer (prefilled branch, AI/auto-generated description, draft toggle, target base branch)
- [ ] `P0` `[1p]` Add live **GitHub Actions CI Workflow Runs** feed (`/api/github/{slug}/runs`, job steps, pass/fail/running dots, duration, commit SHA link)
- [ ] `P0` `[2p]` Implement **1-Click "Pull Failed CI Logs & Auto-Fix"**: downloads exact failed job log zip/text via GitHub API, strips timestamps/ANSI noise, extracts root compiler/test errors into compact prompt bundle
- [ ] `P1` `[1p]` Wire Auto-Fix bundle to copy-to-clipboard (for Web AIs), invoke MCP Prompt, or hand off directly to `wire-agent` QA/Build-Fixer (once Month 4 lands)
- [ ] `P1` `[1p]` Add Desktop OS Notification (`notify-rust`) + Dashboard toast when a watched CI workflow finishes green or fails red
- [ ] `P2` `[1p]` Add graceful offline / missing-PAT empty state with 1-click link to fine-grained GitHub token scopes doc
- [ ] `P2` `[1p]` Write unit tests for GitHub remote URL parser (HTTPS/SSH/enterprise), log noise compressor, and ETag cache invalidation
- [ ] `P0` `[1p]` **CI Save Point (Week 8 — Month 2 Complete, Linux + Windows Green)** — update `tree.md` Month 2 dashboard counts

---

### MONTH 3 (Weeks 9–12): `wire-remote` — Mobile PWA, Telegram, Discord & Voice Control

#### Week 9 — Encrypted QR Pairing & Mobile-First Obsidian Glass PWA (`crates/wire-remote`)
- [ ] `P0` `[1p]` Scaffold `crates/wire-remote` crate defining `PairedDevice`, `RemotePermission` (`ReadOnly`, `Guarded`, `Full`), and encrypted device registry persisted in `vault.enc`
- [ ] `P0` `[2p]` Implement scoped Mobile Session Token manager (short-lived HS256/EdDSA JWTs + rotating refresh tokens, device name/UA/last-seen tracking, 1-click `Revoke Device`)
- [ ] `P0` `[1p]` Implement one-time pairing handshake (`POST /api/remote/pair/init` → 60s single-use nonce, `POST /api/remote/pair/exchange` → scoped token pair) with rate limiting & constant-time verify
- [ ] `P0` `[1p]` Add pure-Rust QR Code SVG generator (`qrcode` crate) rendering pairing URL (`<https_tunnel_url>/m#pair=<nonce>`) inside Desktop Settings → **Mobile & Remote** panel
- [ ] `P0` `[1p]` Build paired devices list UI in `dashboard.html` showing device name, permission badge, last active timestamp, live dot, and armed `Revoke` button
- [ ] `P0` `[1p]` Serve PWA assets embedded directly from Rust binary (`GET /m`, `/manifest.json`, `/sw.js`, `/icons/wire-192.png`, `/icons/wire-512.png`) with zero external CDN dependencies
- [ ] `P1` `[2p]` Implement offline-tolerant service worker (`sw.js`) with shell caching, installability prompt banner, and live WebSocket auto-reconnect indicator
- [ ] `P0` `[2p]` Design responsive **Mobile-First Obsidian Glass UI** with bottom navigation bar (`Pulse`, `Approvals`, `Term`, `Git`, `Settings`), thumb-reachable targets (`>=44px`), and safe-area insets
- [ ] `P1` `[2p]` Implement **Swipe-Right to Approve / Swipe-Left to Deny** touch gesture cards for Guarded Mode approvals with haptic vibration feedback & tap-to-view colorized diffs
- [ ] `P1` `[1p]` Add Mobile Terminal quick-key bar (`Esc`, `Tab`, `Ctrl+C`, `↑`, `↓`, `Enter`, `Clear`) wired to `/api/ws/pty/{id}`
- [ ] `P2` `[1p]` Add unit tests for pairing nonce single-use/expiry, refresh-token rotation, revocation enforcement, and QR SVG validity
- [ ] `P0` `[1p]` **CI Save Point (Week 9 — Linux + Windows Green)** — confirm zero Node build step required for embedded PWA assets

#### Week 10 — Native Rust Telegram Bot (`teloxide`) & Discord Bot (`serenity`)
- [ ] `P0` `[1p]` Add `teloxide` (default-features-off + `rustls`) and `serenity` (minimal gateway + `rustls`) behind optional Cargo features enabled by default in `wire-remote` (verify fast Windows/Linux compile)
- [ ] `P0` `[2p]` Implement encrypted bot token & strict owner User-ID allowlist storage (`vault.enc` + `config.json`), silently dropping all messages from non-allowlisted IDs
- [ ] `P0` `[2p]` Build Telegram bot loop: `/status`, `/git`, `/run <cmd>`, `/panic`, `/unlock`, `/rewind`, `/jails` commands + clean startup/shutdown lifecycle tied to daemon
- [ ] `P0` `[1p]` Add Telegram inline keyboard cards for pending Guarded Approvals (**`Approve` · `Deny` · `View Diff` · `Panic Lock`**) updating message state live on press or desktop resolution
- [ ] `P0` `[2p]` Build Discord bot loop (`serenity`): register slash commands (`/status`, `/git`, `/run`, `/panic`, `/rewind`), threaded task sessions per channel, and graceful shutdown
- [ ] `P1` `[1p]` Add rich Discord embeds for diffs, build summaries, and interactive `Button` components (`Approve` / `Deny` / `Diff` / `Panic`) restricted to allowlisted Discord User IDs
- [ ] `P0` `[1p]` Implement per-channel Permission Profiles (*Read-Only Monitor*, *Guarded Approvals*, *Full Remote Control*) shared across Mobile PWA, Telegram, and Discord
- [ ] `P1` `[1p]` Wire **1-click Test Ping** endpoint (`/api/remote/bots/{platform}/test`) confirming bot token validity & delivering a greeting to the owner chat
- [ ] `P1` `[2p]` Add **Telegram & Discord** setup cards inside `dashboard.html` with masked token inputs, owner ID field, permission dropdown, live connection pill, and test ping button
- [ ] `P2` `[1p]` Truncate oversized Telegram (>4,096 chars) / Discord (>2,000 chars) diff messages cleanly into paginated replies or attached `.diff` files
- [ ] `P2` `[1p]` Add unit tests for allowlist rejection, permission profile matrix, and message chunking/escaping
- [ ] `P0` `[1p]` **CI Save Point (Week 10 — Linux + Windows Green)** — confirm clean `rustls` build (no native OpenSSL mismatches) on both platforms

#### Week 11 — Voice-First Remote Coding & Notification Bridges
- [ ] `P0` `[1p]` Define pluggable `SpeechToText` trait (`crates/wire-remote/src/voice.rs`) accepting audio bytes (`.ogg`/`.opus`/`.webm`/`.wav`/`.m4a`) with max duration/size safety cap
- [ ] `P0` `[2p]` Implement cloud STT adapters: OpenAI Whisper API (`whisper-1` / `gpt-4o-mini-transcribe`) and Google Gemini Audio transcription (API keys stored in `vault.enc`)
- [ ] `P1` `[2p]` Add optional feature-gated local offline `whisper-rs` adapter (downloadable tiny/base GGML model with SHA-256 verification) — **off** by default so CI stays fast and binary stays tiny
- [ ] `P0` `[1p]` Add push-to-talk **Mic Recorder** button (`MediaRecorder` API) inside Mobile PWA with waveform dot animation, cancel swipe, and transcript preview before send
- [ ] `P0` `[2p]` Wire Telegram voice notes (`.ogg` download) and Discord voice-message attachments into STT → command/intent router → `wire` / AI agent → concise reply + diff summary card
- [ ] `P1` `[1p]` Add optional concise TTS voice reply toggle (or clean bulleted mobile card fallback) for hands-free responses
- [ ] `P1` `[2p]` Upgrade Notification Hub (`crates/wire-core/src/notify.rs` + `notifier.rs`) with unified fan-out: **Web Push (VAPID)**, **Telegram ping**, **Discord DM**, **`ntfy.sh`**, and **Slack webhook**
- [ ] `P1` `[1p]` Add notification rule toggles: approval needed, panic triggered, long task/build finished, build/CI failed, agent budget cap reached (with quiet-hours option)
- [ ] `P1` `[1p]` Implement **Remote PC Power Guard** (`keep_awake_while_active`: Windows `SetThreadExecutionState`, Linux systemd-inhibit/DBus `ScreenSaver.Inhibit` gated via `#[cfg]`)
- [ ] `P2` `[1p]` Expose live **Battery %, AC/Charging, CPU %, RAM %, GPU Temp** telemetry pill in Mobile PWA header and `/status` bot replies
- [ ] `P2` `[1p]` Add unit tests for audio size caps, quiet-hours logic, notification fan-out retry, and power-guard state machine
- [ ] `P0` `[1p]` **CI Save Point (Week 11 — Linux + Windows Green)** — verify `#[cfg]` gates for Linux/Windows power guard

#### Week 12 — Instant "Share Live Preview" Tunnel & Multi-Device Handoff
- [ ] `P0` `[2p]` Build **Dev Server Preview Proxy** (`crates/wire-remote/src/preview.rs`): local Axum reverse proxy (HTTP + WebSocket HMR passthrough) targeting any loopback port (`3000`, `5173`, `8080`, custom)
- [ ] `P0` `[1p]` Enforce optional **PIN / Password gate** (Argon2/constant-time session cookie + rate limiting) and SSRF lock (strictly `127.0.0.1`/`[::1]` upstreams only)
- [ ] `P0` `[1p]` Wire Preview Tunnel lifecycle into `wire-tunnel` (temporary Cloudflare Quick Tunnel / ngrok route) with auto-expire TTL timer (`15m` / `1h` / `4h` / `manual`) and instant `Revoke`
- [ ] `P1` `[1p]` Auto-detect listening local dev ports (`3000`, `4173`, `5173`, `8000`, `8080`) for 1-click **"Share Preview"** suggestions in `dashboard.html`
- [ ] `P1` `[1p]` Render instant **Preview QR Code + Copy URL + PIN + Countdown Timer** modal so users can open the AI-built web app on their phone immediately
- [ ] `P1` `[1p]` Add CLI command `wire preview <port> [--pin <pin>] [--ttl 1h]` with live QR ASCII output in terminal
- [ ] `P0` `[2p]` Implement **Desktop ↔ Mobile Live State Sync** over multiplexed WebSocket (`/api/ws/sync`): approvals, task logs, active PTY output, Panic Lock, Guarded Mode, and Git status sync instantaneously across all connected devices
- [ ] `P1` `[1p]` Add connected-sessions indicator in Desktop top bar (e.g., `1 phone online`) with 1-click jump to device management & Panic disconnect
- [ ] `P1` `[1p]` Add `/m` Mobile PWA **Previews** card showing active shared URLs, expiry countdown, hit counter, and 1-click kill button
- [ ] `P2` `[1p]` Write unit tests for preview PIN cookie verification, loopback-only SSRF rejection, TTL auto-shutdown, and WebSocket sync fan-out
- [ ] `P0` `[1p]` **CI Save Point (Week 12 — Month 3 Complete, Linux + Windows Green)** — update `tree.md` Month 3 dashboard counts

---

### MONTH 4 (Weeks 13–16): `wire-agent` — Multi-Model Router, 80–90% Token Saver, ECC Agents & `skills.sh`

#### Week 13 — Pure-Rust Multi-Provider LLM Router (`crates/wire-agent`, OpenCode-Inspired)
- [ ] `P0` `[1p]` Scaffold `crates/wire-agent` crate with unified streaming traits (`LlmProvider`, `ChatMessage`, `ToolCall`, `StreamChunk`, `UsageStats`)
- [ ] `P0` `[2p]` Implement OpenAI-compatible SSE streaming client covering **OpenAI, OpenRouter, Groq, NVIDIA NIM, DeepSeek, Together, LM Studio, Ollama, llama.cpp**
- [ ] `P0` `[2p]` Implement native **Anthropic Messages API** client (tool use, prompt caching headers, thinking blocks, streaming SSE)
- [ ] `P0` `[2p]` Implement native **Google Gemini API** client (AI Studio & Vertex-compatible endpoint, function calling, inline media/vision, streaming SSE)
- [ ] `P1` `[2p]` Build auto-syncing **`models.dev` catalog loader** (context window, input/output `$` per 1M tokens, tool-calling & vision flags, 200+ models) cached to `~/.wire/models-cache.json` with bundled offline fallback
- [ ] `P0` `[1p]` Integrate **OS Keyring API Key Vault** (`keyring` crate on Linux Secret Service + Windows Credential Manager) with seamless fallback to `wire-auth`'s encrypted `vault.enc`
- [ ] `P0` `[1p]` Implement **multi-key rotation & automatic `429` / `5xx` fallback chain** (exponential backoff + cooldown timer per key + seamless failover to backup provider/model)
- [ ] `P0` `[1p]` Implement OpenCode-style **`Plan` (read-only analysis, zero writes/exec) vs `Build` (full write/exec + Guarded Mode + Time-Machine checkpoint)** execution modes
- [ ] `P1` `[2p]` Build core agentic tool loop (`max_turns`, parallel tool execution, abort/cancel token, automatic context-window compaction when >80% full)
- [ ] `P1` `[1p]` Add **Models & Providers** tab in `dashboard.html` with searchable model picker, provider key inputs, `Test Connection` ping, fallback chain drag-order, and `Plan`/`Build` toggle
- [ ] `P2` `[1p]` Write unit tests using mock HTTP SSE streams for Anthropic, Gemini, OpenAI tool-call parsing, `429` rotation, and `Plan`-mode write blocking
- [ ] `P0` `[1p]` **CI Save Point (Week 13 — Linux + Windows Green)** — confirm `keyring` Linux/Windows target dependencies compile cleanly

#### Week 14 — 80–90% Token Compression, Smart Model Routing & Dollar Meter
- [ ] `P0` `[2p]` Upgrade `wire-index/src/ast.rs` with optional pure/bundled **`tree-sitter` grammars** (Rust, TS/JS, Python, Go, HTML, CSS) for exact AST spans (retaining zero-C fallback if needed)
- [ ] `P0` `[2p]` Implement **Symbol-Only Context Packer** (`crates/wire-agent/src/packer.rs`, Serena-inspired): sends requested function body + direct callers + imported type signatures instead of whole files
- [ ] `P1` `[1p]` Build lightweight cross-file reference/caller graph lookup in `wire-index` powering `find_references` & `symbol_overview` MCP tools
- [ ] `P1` `[1p]` Stack compression pipeline before every LLM call: Delta Cache (unchanged files skipped) + Terminal Output Compressor + Symbol Packing + whitespace/comment compaction toggle
- [ ] `P0` `[2p]` Build **Auto-Tier Smart Router** (`crates/wire-agent/src/router.rs`): classifies task complexity and routes Architecture/Hard Debugging → **Frontier Tier** (Opus/Argon/Neon) and CSS/docs/commit msgs/summaries → **Fast/Free/Local Tier** (Helium/Flash/Ollama) with user overrides
- [ ] `P0` `[1p]` Implement persistent SQLite/JSONL **Usage & Cost Ledger** (`~/.wire/usage.jsonl`) recording provider, model, input/output/cached tokens, raw vs compressed tokens, and exact `$` cost
- [ ] `P0` `[1p]` Add **Live Token & Dollar Burn Meter** widget inside `dashboard.html` top bar & Mission Control showing session tokens, `$` spent, `% tokens saved`, and per-model breakdown bar
- [ ] `P0` `[1p]` Implement **Session & Daily Budget Hard-Cap** (`max_session_usd`, `max_daily_usd`): auto-pauses active agent turn cleanly before crossing limit, fires notification, offers `Raise Cap +$1` / `Switch to Free/Local`
- [ ] `P1` `[1p]` Add **"Token Receipt"** expandable panel after every agent run comparing *Naive Whole-File Cost* vs *`wire` Compressed Cost* (`Saved 86% · $0.42 saved`)
- [ ] `P2` `[1p]` Add unit tests for symbol packer fidelity, auto-tier classifier rules, cost calculation against `models.dev` rates, and budget hard-cap interruption
- [ ] `P0` `[1p]` **CI Save Point (Week 14 — Linux + Windows Green)** — verify `tree-sitter` C/build toolchain works cleanly on `ubuntu-latest` and `windows-latest`

#### Week 15 — ECC Multi-Agent Orchestrator & "Mission Control" Room
- [ ] `P0` `[2p]` Implement **ECC Pipeline** (`Plan → Test → Implement → Review → Verify → Remember`) as a native resumable Rust state machine (`crates/wire-agent/src/pipeline.rs`)
- [ ] `P0` `[2p]` Author 7 built-in **Specialist Agent Personas** loaded from Markdown (`~/.wire/agents/*.md`, editable): **Orchestrator/Architect, Frontend/React Dev, API Designer, UI/UX Designer, Rust Systems Dev, Security Auditor, QA/Build-Fixer**
- [ ] `P0` `[2p]` Implement parallel sub-agent scheduler with bounded concurrency, per-agent tool allowlists, shared context bus, and structured JSON/Markdown execution report per stage
- [ ] `P1` `[2p]` Build **"Mission Control" Room** view in `dashboard.html`: live Nothing OS dot-matrix status cards per active sub-agent (role, active file, live tool call, elapsed timer, token `$` meter, final report drawer, pause/abort)
- [ ] `P0` `[1p]` Implement **Persistent Project Memory** (`WIRE_MEMORY.md` + `.wire/lessons.json`) automatically capturing conventions, recurring build fixes, and architectural decisions during the `Remember` stage
- [ ] `P1` `[1p]` Add Memory Inspector UI in `dashboard.html` to view, search, pin, edit, or delete learned lessons (zero silent prompt pollution)
- [ ] `P1` `[2p]` Implement **Side-by-Side Model Arena** (`crates/wire-agent/src/arena.rs`): spawns two isolated `git worktree` sandboxes, runs the same prompt on 2 models concurrently, renders side-by-side diff + cost + test pass badge + 1-click **"Apply Winner"**
- [ ] `P1` `[2p]` Implement **Scheduled Background Cron Agents** (`~/.wire/schedules.json`, lightweight Tokio cron runner): e.g., nightly `cargo test`/lint check, dependency audit, stale-branch digest with push alerts
- [ ] `P2` `[1p]` Add Mobile PWA mini Mission Control strip + Telegram/Discord pipeline-stage completion pings
- [ ] `P2` `[1p]` Write unit tests for pipeline stage transitions, resume-after-crash, worktree cleanup on Arena cancel, and memory deduplication
- [ ] `P0` `[1p]` **CI Save Point (Week 15 — Linux + Windows Green)** — verify clean worktree & cron shutdown under Panic Lock

#### Week 16 — 1-Click `skills.sh` Marketplace & Custom Skill Studio
- [ ] `P0` `[1p]` Build pure-Rust `skills.sh` catalog client (`crates/wire-agent/src/skills.rs`) querying index/search API with local cache & graceful offline mode
- [ ] `P0` `[2p]` Build **Pure-Rust GitHub Skill Downloader** (zero `npx` required): fetches `SKILL.md` + helper files via HTTPS, validates paths against traversal, enforces size caps, writes cleanly into `.agents/skills/<name>/` (project) or `~/.agents/skills/<name>/` (global)
- [ ] `P0` `[1p]` Implement SHA-256 integrity manifest **`skills-lock.json`** (records repo, commit/ref, file hashes, install scope, install date) verifying hashes before loading skills into prompts
- [ ] `P1` `[1p]` Display **Security Audit / Trust Score badges** (Verified / Community / Flagged, flags suspicious shell/network patterns inside `SKILL.md`) before user confirms install
- [ ] `P0` `[2p]` Build **Skills Store Tab** in `dashboard.html` matching Obsidian Glass styling: instant search, category chips, sort by installs/trust, skill preview drawer (rendered Markdown), and 1-click `Install to Project` / `Install Global`
- [ ] `P1` `[1p]` Add per-project Skill **Toggle Switches** (enable/disable without deleting), **Check Updates** diff viewer, and **Uninstall** button
- [ ] `P1` `[1p]` Automatically inject enabled `SKILL.md` workflows into `wire-agent` system context AND expose them as MCP prompts via `wire-hub`
- [ ] `P1` `[2p]` Build **Custom Skill Studio** inside Skills tab: clean Markdown/frontmatter editor (`name`, `description`, `triggers`, `allowed_tools`), live validation, and 1-click `.zip`/`.md` export
- [ ] `P2` `[1p]` Add CLI commands (`wire skill search/install/list/toggle/update/remove`) mirroring the UI
- [ ] `P2` `[1p]` Write unit tests for `SKILL.md` frontmatter parser, SHA-256 lockfile verification/tamper detection, path traversal rejection, and trust scanner flags
- [ ] `P0` `[1p]` **CI Save Point (Week 16 — Month 4 Complete, Linux + Windows Green)** — update `tree.md` Month 4 dashboard counts

---

### MONTH 5 (Weeks 17–20): Built-In Editor (`fresh`-Inspired), Visual Point-and-Edit, Auto-Connect & v4.0 Launch

#### Week 17 — Pure-Rust Terminal Editor (`crates/wire-editor`, Fresh-Inspired) & Web/Mobile Code View
- [ ] `P0` `[1p]` Scaffold `crates/wire-editor` crate with pure-Rust rope/piece-table buffer (`ropey` or custom chunked piece tree) designed for multi-GB files
- [ ] `P0` `[2p]` Implement **Lazy Chunked File Loader** mapping huge files (100 MB–10 GB+) by byte-range window with instant startup (<20 ms) and tiny RAM footprint
- [ ] `P0` `[2p]` Implement **Viewport-Only Syntax Highlighting** (`syntect` or `tree-sitter` incremental highlight) rendering only visible terminal rows so scrolling stays 60fps
- [ ] `P1` `[2p]` Build `wire edit <file>` TUI shell (`ratatui` + `crossterm`) with VS Code keybindings (`Ctrl+S` save w/ Time-Travel Undo snapshot, `Ctrl+F` find, `Ctrl+G` goto line, `Ctrl+Z`/`Ctrl+Y` undo/redo, `Ctrl+P` fuzzy file jump)
- [ ] `P1` `[2p]` Add **Multi-Cursor** editing (`Ctrl+D` select next match, `Alt+Click` add cursor) and soft-wrap toggle inside TUI editor
- [ ] `P1` `[1p]` Add inline **Git Diff Gutter** (`+`/`~`/`-` markers from `wire-git`) and toggleable **inline Git Blame** annotation on current line
- [ ] `P2` `[2p]` Add optional lightweight **LSP Client** (`rust-analyzer`, `typescript-language-server`, `pyright` auto-detect on PATH) rendering error/warning underlines & hover tooltip
- [ ] `P0` `[2p]` Build **Embedded Code Viewer/Editor Tab** inside `dashboard.html` (and compact Mobile PWA read/comment view): lazy Repo Jail file tree, multi-tab bar, line numbers, syntax highlight, and side-by-side diff toggle
- [ ] `P0` `[2p]` Implement **Inline Comment-to-Edit** (highlight any lines → type *"make this button red instead of white"* → routes exact `file:start-end` + context to `wire-agent` / active AI → previews inline diff → 1-click `Accept` / `Reject` / `Undo`)
- [ ] `P2` `[1p]` Add empty states, unsaved-dot indicator, dirty-tab close guard, and `wire-editor` unit tests (chunked read boundary, multi-cursor offset ordering, undo/redo)
- [ ] `P0` `[1p]` **CI Save Point (Week 17 — Linux + Windows Green)** — confirm `ratatui`/`crossterm` compiles and renders cleanly on Linux & Windows terminals

#### Week 18 — Visual "Point-and-Edit" Live Preview (The Vibe-Coder Killer Feature)
- [ ] `P0` `[1p]` Build **Embedded Live Preview Pane** inside `dashboard.html` (sandboxed iframe pointing at Week 12 local preview proxy) and Mobile PWA tab with device-width presets (`Desktop` / `Tablet` / `Phone`)
- [ ] `P0` `[2p]` Create ultra-lightweight dev-only **Inspector Overlay Script** (`~4 KB` vanilla JS, zero deps) injected strictly by `wire`'s local preview proxy when `?__wire_inspect=1` is active (never touches user repo files!)
- [ ] `P0` `[2p]` Implement click-to-select UI highlight box (hover outline, element tag/class/text chip, computed color/font/spacing pill) supporting both Desktop mouse and Mobile tap-to-pick
- [ ] `P0` `[2p]` Build **DOM → Source `file:line` Mapper** (`crates/wire-editor/src/sourcemap.rs`): combines React/Vue/Svelte data-source/dev fiber hints, Vite source maps, and `wire-index` AST + fuzzy text/class search to pinpoint exact source lines with confidence score
- [ ] `P0` `[2p]` Build floating **Point-and-Edit Prompt Popover** (*"Describe your tweak..."* + quick chips: `Bigger`, `Center`, `Change Color`, `Hide`, `Fix Spacing`) submitting target `file:line` + DOM snapshot + screenshot crop to `wire-agent`
- [ ] `P0` `[1p]` Wire **Instant Hot-Reload + Floating 1-Click Undo Pill** (*"Applied to `src/Hero.tsx:42` · Undo"*) backed by Time-Travel Undo / Time-Machine checkpoint
- [ ] `P1` `[2p]` Implement automatic **Browser Console & Network Error Capture** (hook `window.onerror`, `unhandledrejection`, `console.error`, failed `fetch` >=400 inside injected dev script → POST back to `/api/preview/telemetry`)
- [ ] `P1` `[1p]` Add red error counter badge on Preview toolbar with 1-click **"Send Errors to QA / Build-Fixer"** button feeding exact stack traces & source locations to `wire-agent`
- [ ] `P2` `[1p]` Add keyboard toggle (`Alt+Shift+E`) for inspector mode, element breadcrumb trail, and `"Open in Code Editor"` jump button
- [ ] `P2` `[1p]` Write unit tests for HTML proxy script injection (CSP-safe, skips non-HTML assets, respects WebSockets) and DOM → source AST resolver heuristics
- [ ] `P0` `[1p]` **CI Save Point (Week 18 — Linux + Windows Green)** — verify zero injected code leaks when inspector mode is off

#### Week 19 — "Auto-Connect `wire`" 3-Path Wizard & Companion Browser Extension (`wire-connect-ext`)
- [ ] `P0` `[1p]` Add missing **`Claude.ai`** and **`ChatGPT Web`** tabs to existing `dashboard.html` Setup Guide immediately as foundation for the wizard
- [ ] `P0` `[2p]` Build unified **"Auto-Connect `wire`" Modal** accessible from top bar & empty states: choose Target (`Claude.ai`, `ChatGPT Web`, `Claude Code`, `Gemini CLI`, `Cursor`, `Windsurf`, `OpenCode`, `Mobile PWA`, `Telegram`, `Discord`) + Repo Jail + Permission Level (*Read-Only* / *Guarded* / *Full*)
- [ ] `P0` `[2p]` Implement **Path A — Local CLI/IDE 100% Auto-Patcher** (`crates/wire-daemon/src/autoconnect.rs`): safely detects, **backs up (`.bak.<ts>`)**, parses, merges (never clobbers other MCP servers!), and writes configs for **Claude Code, Gemini CLI, Cursor, Windsurf, and OpenCode** (with OS-specific Linux/Windows paths)
- [ ] `P0` `[1p]` Auto-mint scoped Bearer key per connected client (stored in `vault.enc`, labeled `auto: <client> / <slug>`), run **live MCP `ping` + `tools/list` verification**, and show green check confirmation
- [ ] `P1` `[1p]` Add 1-click **`Disconnect / Restore Backup`** button for every auto-configured IDE/CLI client
- [ ] `P1` `[1p]` Implement **Path B — Mobile / Telegram / Discord Guided Pairing** inside the same modal: live QR code for Mobile PWA, or 1-paste bot token + owner ID verifier with instant test ping
- [ ] `P1` `[1p]` Scaffold optional Manifest V3 **Companion Browser Extension** in `extensions/wire-connect/` (`manifest.json`, `popup.html`, `background.js`, `content-claude.js`, `content-chatgpt.js`, icons) — zero npm/build step (plain ES2022 JS)
- [ ] `P1` `[2p]` Implement explicit user-consent localhost pairing between `wire-connect-ext` and local `wire` (`127.0.0.1:5555` ephemeral origin-checked pairing token, never silent access)
- [ ] `P1` `[2p]` Add Web-AI autofill scripts that open the Claude.ai / ChatGPT Connectors screen, auto-fill the live HTTPS tunnel URL + OAuth/Bearer details, and **highlight the final user confirmation button** (never auto-submits blind)
- [ ] `P2` `[1p]` Add **Path C** fallback card with 1-click copy buttons + side-load install instructions for Chrome/Edge/Brave (packaged as `wire-connect-ext.zip` in GitHub Releases)
- [ ] `P2` `[1p]` Write Rust unit tests for JSON/TOML config merge (preserving comments/existing servers, backup creation, invalid-JSON recovery) across Linux & Windows paths
- [ ] `P0` `[1p]` **CI Save Point (Week 19 — Linux + Windows Green)** — verify `autoconnect.rs` tests pass on both OSes

#### Week 20 — Commercial Polish, Security Audit, Benchmarks & `v4.0.0` Launch
- [ ] `P0` `[2p]` Build **Interactive 60-Second First-Run Onboarding Wizard** (Step 1: Pick Repo Jail → Step 2: Choose Safety Mode → Step 3: Auto-Connect AI or Local Model → Step 4: Live Test Ping) with `Skip` & replay from Settings
- [ ] `P0` `[2p]` Implement **Encrypted Config & Vault Export/Import Bundle** (`.wirebundle`, Argon2id passphrase-derived AES-256-GCM archive carrying jails, settings, prompts, skills lockfile, and optional keys/secrets — migrate PCs in 1 file)
- [ ] `P1` `[1p]` Implement **Compliance Audit Log Export** (filterable date range / route / status → download `CSV` or `JSONL` record of every AI read, write, edit, approval, and command)
- [ ] `P0` `[1p]` Add **100% Offline / Air-Gapped Mode** toggle in Settings (hard-blocks all outbound HTTP except `127.0.0.1` / local Ollama/LM Studio, pauses auto-updater, `models.dev` sync, tunnels & cloud bots; clear UI badge)
- [ ] `P2` `[2p]` Add **Theme Switcher** preserving Obsidian Glass default, plus **High-Contrast Accessible** (WCAG AAA borders/focus rings) and **Light Pearl** themes persisted in preferences
- [ ] `P1` `[1p]` Implement **`wire --safe-mode` Recovery Flag** (boots with WASM plugins, hub servers, cron agents, and tunnels disabled so users can recover any bad config) + redacted **Panic Crash Reporter** hook
- [ ] `P0` `[2p]` Full **Security Audit & Hardening Pass**: verify zero secret leaks in logs/diagnostics/crash reports, verify every mutating Admin route enforces CSRF/same-origin, verify every MCP tool enforces Repo Jail + `read_only`, audit `unsafe` blocks, run `cargo audit` in CI
- [ ] `P1` `[2p]` Build **Automated Benchmark Suite** (`benches/` + `scripts/bench`): compare `wire` vs Desktop Commander on RAM footprint (RSS), cold startup time, trigram search latency, `edit_file` speed, and compressed vs raw token count
- [ ] `P0` `[2p]` Build **Cross-Platform E2E Integration Test Suite** (head-to-head MCP `2026-07-28` OAuth + PTY + Fuzzy Edit + Docs + Hub + Git Checkpoint + Preview Proxy) running in GitHub Actions
- [ ] `P1` `[1p]` Update `README.md` (true v4.0 architecture, `tao`+`wry`+`tray-icon`, full Competitor Matrix, CLI/HTTP docs, GIF/screenshot placeholders)
- [ ] `P1` `[2p]` Refresh `site/` (`ishatxt.github.io/wire`) for **v4.0.0** — fix exact release asset filenames (`.AppImage`, `.deb`, `.tar.gz`, `setup.exe`, `.zip`, `wire-connect-ext.zip`, `checksums.txt`), add Feature Showcase, Benchmarks & Parity Matrix
- [ ] `P2` `[1p]` Final workspace version bump (`3.1.0` → `4.0.0`), remove any leftover legacy `macos` branches in `service.rs`/`wire-sandbox`, tag `v4.0.0` release notes
- [ ] `P0` `[1p]` **CI Save Point (Week 20 — `v4.0.0` LAUNCH: Linux + Windows Release Assets Green)** — celebrate & update `tree.md` to 100%

---

## 5. Living Document Maintenance Rules ("AI Session Protocol")

Every future AI Studio coding session working on `wire` **MUST** follow this 5-step protocol:

1. **Read `tree.md` First:** Before writing any code, inspect Section 1 (Live Progress Dashboard) and locate the current active Week in Section 4.
2. **Pick Only 1–3 Atomic Micro-Tasks:** Choose the next **1–3 `[ ]` tasks** whose combined budget fits within **1–2 AI Studio prompts** (never jump ahead to a later Month or batch 10 tasks at once).
3. **Preserve Stability & Guardrails:**
   - Keep **100% Pure Rust** core + native `tao`/`wry` shell + embedded `dashboard.html` aesthetic intact.
   - Gate OS-specific code cleanly behind `#[cfg(target_os = "linux")]` and `#[cfg(target_os = "windows")]` — **zero macOS jobs** in workflows.
   - Never delete or gut existing v1–v3.1 features to make a new crate compile.
4. **Update `tree.md` After Every Task:**
   - Flip completed tasks from `[ ]` → `[x]` and append the exact file path in backticks (or `[~]` with a 1-line remaining note).
   - Update the Section 1 Live Completion Table counts, weighted `% Complete`, remaining prompt budget, and ASCII progress bar.
5. **Respect Green CI Save Points:** **Never scaffold the next crate or start the next Week until GitHub Actions CI (`ubuntu-latest` + `windows-latest`) is green** on the current Week's Save Point.
