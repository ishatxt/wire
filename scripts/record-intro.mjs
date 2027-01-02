import http from 'node:http';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { chromium } from 'playwright';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(__dirname, '..');
const DASHBOARD_PATH = path.join(REPO_ROOT, 'crates', 'wire-daemon', 'assets', 'dashboard.html');
const RAW_VIDEO_DIR = path.join(REPO_ROOT, 'raw-video');
const HOST = '127.0.0.1';
const PORT = 4173;
const BASE_URL = `http://${HOST}:${PORT}`;

// Matches PAD in crates/wire-daemon/assets/dashboard.html
const STAGE_PAD = { l: 52, r: 16, t: 12, b: 32 };

// Real CSS #boot timeline in dashboard.html:
//   .boot-line ends 1500ms, .boot-dots ends 1740ms, .boot-stage & .boot-veil end 2025ms,
//   last [data-in] card (--n:9) rise ends 1425 + 9 * 67 + 570 = 2598ms,
//   ledHold clears at 1635ms.
// NOTE: intro.finish() in dashboard.html currently has a 16200ms timer that keeps the
// invisible #boot overlay capturing pointer events after animations settle.
const BOOT_VISUAL_MS = 2700;
const LED_WARMUP_MS = 1200;
const STAGE_GLIDE_MS = 1800;
const END_PAUSE_MS = 700;

function buildMockData() {
  const now = Date.now();
  const bucketCount = 60;
  const buckets = [];

  for (let i = bucketCount - 1; i >= 0; i -= 1) {
    const idx = bucketCount - 1 - i;
    const t = new Date(now - i * 5000).toISOString();
    const wave =
      4.9 +
      Math.sin(idx * 0.24) * 1.65 +
      Math.cos(idx * 0.11) * 0.95 +
      Math.sin(idx * 0.57) * 0.45;
    const peak =
      idx === 18 ? 1.8 : idx === 19 ? 0.9 : idx === 41 ? 2.2 : idx === 42 ? 1.1 : 0;
    const latencyMs = +Math.min(9.4, Math.max(2.1, wave + peak)).toFixed(2);
    const reqs = Math.max(
      1,
      Math.round(4 + Math.sin(idx * 0.31) * 2.2 + (idx % 6 === 0 ? 3 : idx % 3 === 0 ? 1 : 0)),
    );
    const cpu = +Math.min(48, Math.max(11, 21 + Math.sin(idx * 0.22) * 5.8 + Math.cos(idx * 0.47) * 2.6)).toFixed(1);
    const ramMb = Math.round(14120 + Math.sin(idx * 0.16) * 240 + idx * 3.5);
    buckets.push({
      timestamp: t,
      requests_count: reqs,
      latency_ms: latencyMs,
      cpu_percent: cpu,
      ram_mb: ramMb,
    });
  }

  const editDiffPrimary = [
    '--- a/crates/wire-daemon/src/server.rs',
    '+++ b/crates/wire-daemon/src/server.rs',
    '@@ -336,4 +336,5 @@',
    '     if method == "tools/list" {',
    '         let id_bytes = serde_json::to_vec(&id).unwrap_or_else(|_| b"null".to_vec());',
    '-        let result_bytes = state.cached_tools_bytes(ctx.read_only).await;',
    '+        let result_bytes = state.cached_tools_bytes(ctx.read_only).await; // zero-copy hit',
    '+        state.delta.record_schema_hit();',
  ].join('\n');

  const editDiffSecondary = [
    '--- a/crates/wire-tunnel/src/lib.rs',
    '+++ b/crates/wire-tunnel/src/lib.rs',
    '@@ -78,3 +78,5 @@',
    ' pub fn backoff_delay_secs(attempt: u32) -> u64 {',
    '-    match attempt { 0 => 3, _ => 15 }',
    '+    match attempt {',
    '+        0 => 2,',
    '+        1 => 5,',
    '+        _ => 15,',
    '+    }',
    ' }',
  ].join('\n');

  const events = [
    {
      id: 'ev-01',
      timestamp: new Date(now - 2000).toISOString(),
      tool: 'edit_file',
      route: 'd/wire-core',
      path: 'crates/wire-daemon/src/server.rs',
      latency_ms: 4.2,
      status: 'ok',
      snapshot_id: 'snap-18',
      diff: editDiffPrimary,
    },
    {
      id: 'ev-02',
      timestamp: new Date(now - 7000).toISOString(),
      tool: 'read_file',
      route: 'd/wire-core',
      path: 'crates/wire-index/src/trigram.rs',
      latency_ms: 2.1,
      status: 'ok',
    },
    {
      id: 'ev-03',
      timestamp: new Date(now - 14000).toISOString(),
      tool: 'wasm_lint',
      route: 'd/wire-core',
      path: 'crates/wire-daemon/src/admin.rs',
      latency_ms: 8.6,
      status: 'ok',
    },
    {
      id: 'ev-04',
      timestamp: new Date(now - 21000).toISOString(),
      tool: 'git_status',
      route: 'd/wire-core',
      path: '.',
      latency_ms: 3.4,
      status: 'ok',
    },
    {
      id: 'ev-05',
      timestamp: new Date(now - 30000).toISOString(),
      tool: 'run_shell',
      route: 'd/wire-core',
      path: 'cargo test --workspace --quiet',
      latency_ms: 9.4,
      status: 'ok',
    },
    {
      id: 'ev-06',
      timestamp: new Date(now - 42000).toISOString(),
      tool: 'edit_file',
      route: 'd/wire-core',
      path: 'crates/wire-tunnel/src/lib.rs',
      latency_ms: 5.1,
      status: 'ok',
      snapshot_id: 'snap-17',
      diff: editDiffSecondary,
    },
    {
      id: 'ev-07',
      timestamp: new Date(now - 54000).toISOString(),
      tool: 'read_file',
      route: 'd/api-gateway',
      path: 'src/routes/health.rs',
      latency_ms: 2.6,
      status: 'ok',
    },
    {
      id: 'ev-08',
      timestamp: new Date(now - 68000).toISOString(),
      tool: 'wasm_lint',
      route: 'd/api-gateway',
      path: 'src/middleware/auth.rs',
      latency_ms: 7.3,
      status: 'ok',
    },
    {
      id: 'ev-09',
      timestamp: new Date(now - 83000).toISOString(),
      tool: 'read_file',
      route: 'd/wire-core',
      path: 'crates/wire-auth/src/vault.rs',
      latency_ms: 2.4,
      status: 'ok',
    },
    {
      id: 'ev-10',
      timestamp: new Date(now - 97000).toISOString(),
      tool: 'git_status',
      route: 'd/docs-vault',
      path: '.',
      latency_ms: 3.1,
      status: 'ok',
    },
    {
      id: 'ev-11',
      timestamp: new Date(now - 112000).toISOString(),
      tool: 'run_shell',
      route: 'd/wire-core',
      path: 'cargo clippy --workspace --all-targets',
      latency_ms: 6.8,
      status: 'ok',
    },
    {
      id: 'ev-12',
      timestamp: new Date(now - 129000).toISOString(),
      tool: 'read_file',
      route: 'd/docs-vault',
      path: 'architecture/overview.md',
      latency_ms: 2.2,
      status: 'ok',
    },
  ];

  const tunnel = {
    mode: 'cloudflare-quick',
    state: 'online',
    public_url: 'https://wire-demo.trycloudflare.com',
    domain: null,
    error: null,
    binary_hint: null,
    restarts: 0,
    has_cf_token: false,
    has_ngrok_token: false,
  };

  return {
    '/api/stats': {
      version: '3.0.0',
      mcp_port: 55555,
      admin_port: 55556,
      quic_port: 55557,
      guard_mode: 'guarded',
      panic: false,
      sensitive_mode: 'strict',
      uptime_secs: 18420,
      avg_latency_ms: 4.8,
      warm_shells_active: 2,
      total_requests: 1482,
      error_count: 1,
      process_ram_mb: 14.2,
      routes_count: 3,
      snapshots_count: 18,
      keys_count: 4,
      running_tasks: 1,
      gpu_percent: 38,
      gpu_name: 'RTX 4070',
      gpu_temp_c: 52,
      fleet: { online_count: 3, total_count: 3 },
      tunnel,
      index: {
        files_indexed: 2418,
        repos_watched: 3,
        trigrams_count: 61480,
      },
      delta: {
        hits_unchanged: 684,
        hits_diff: 312,
        misses: 164,
        tokens_saved_est: 248900,
        bytes_saved: 995600,
      },
      sandbox: {
        mechanism: 'Landlock LSM',
        available: true,
        detail: 'OS folder isolation and resource limits enabled',
      },
    },
    '/api/system': {
      cpu_usage_pct: 22,
      core_count: 16,
      ram_used_mb: 14336,
      ram_total_mb: 32768,
      hostname: 'workstation',
      os_name: 'Linux',
      os_version: '6.8',
      top_processes: [
        { name: 'wire', pid: 4120, cpu_pct: 0.4, ram_mb: 14.2 },
        { name: 'cloudflared', pid: 4218, cpu_pct: 0.3, ram_mb: 21.8 },
        { name: 'rustc', pid: 18402, cpu_pct: 14.6, ram_mb: 624.5 },
        { name: 'systemd', pid: 1, cpu_pct: 0.1, ram_mb: 18.0 },
      ],
    },
    '/api/metrics/history': {
      interval_secs: 5,
      buckets,
    },
    '/api/events/recent': {
      events,
    },
    '/api/routes': {
      routes: [
        {
          slug: 'wire-core',
          path: '/home/dev/projects/wire',
          read_only: false,
          sandbox: true,
          sensitive_mode: 'strict',
          description: 'Primary Rust MCP engine',
        },
        {
          slug: 'api-gateway',
          path: '/home/dev/projects/api-gateway',
          read_only: false,
          sandbox: true,
          sensitive_mode: 'strict',
          description: 'Edge routing service',
        },
        {
          slug: 'docs-vault',
          path: '/home/dev/docs/vault',
          read_only: true,
          sandbox: true,
          sensitive_mode: 'strict',
          description: 'Read-only knowledge base',
        },
      ],
    },
    '/api/keys': {
      keys: [
        {
          id: 'k-1',
          label: 'claude-web',
          key_prefix: 'wire_8f3a',
          scope: 'd/wire-core',
          created_at: new Date(now - 86400 * 1000 * 4).toISOString(),
          expires_at: null,
          active: true,
          revoked: false,
        },
        {
          id: 'k-2',
          label: 'chatgpt-web',
          key_prefix: 'wire_c41d',
          scope: 'd/wire-core',
          created_at: new Date(now - 86400 * 1000 * 3).toISOString(),
          expires_at: null,
          active: true,
          revoked: false,
        },
        {
          id: 'k-3',
          label: 'gemini-cli',
          key_prefix: 'wire_29be',
          scope: '*',
          created_at: new Date(now - 86400 * 1000 * 2).toISOString(),
          expires_at: null,
          active: true,
          revoked: false,
        },
        {
          id: 'k-4',
          label: 'cursor-dev',
          key_prefix: 'wire_7a19',
          scope: 'd/api-gateway',
          created_at: new Date(now - 86400 * 1000).toISOString(),
          expires_at: null,
          active: true,
          revoked: false,
        },
      ],
    },
    '/api/tasks': {
      tasks: [
        {
          id: 'task-1',
          slug: 'wire-core',
          command: 'cargo test --workspace',
          status: 'running',
          started_at: new Date(now - 24000).toISOString(),
          elapsed_secs: 24,
          exit_code: null,
          output: ['Compiling wire-daemon v3.0.0', 'Running unit tests...'],
        },
      ],
    },
    '/api/undo': {
      snapshots: [
        {
          id: 'snap-18',
          timestamp: new Date(now - 2000).toISOString(),
          route: 'd/wire-core',
          path: '/home/dev/projects/wire/crates/wire-daemon/src/server.rs',
          display_path: 'crates/wire-daemon/src/server.rs',
          tool: 'edit_file',
          existed: true,
          diff: editDiffPrimary,
        },
        {
          id: 'snap-17',
          timestamp: new Date(now - 42000).toISOString(),
          route: 'd/wire-core',
          path: '/home/dev/projects/wire/crates/wire-tunnel/src/lib.rs',
          display_path: 'crates/wire-tunnel/src/lib.rs',
          tool: 'edit_file',
          existed: true,
          diff: editDiffSecondary,
        },
      ],
    },
    '/api/approvals': {
      approvals: [],
    },
    '/api/fleet': {
      local_node: 'workstation',
      online_count: 3,
      total_count: 3,
      nodes: [
        {
          id: 'local',
          name: 'workstation',
          addr: '127.0.0.1:55557',
          os: 'Linux',
          version: '3.0.0',
          online: true,
          ping_ms: 0.4,
          cpu_percent: 22,
          ram_percent: 44,
          transport: 'quic',
        },
        {
          id: 'peer-laptop',
          name: 'laptop',
          addr: '100.64.0.12:55557',
          os: 'Linux',
          version: '3.0.0',
          online: true,
          ping_ms: 6.1,
          cpu_percent: 14,
          ram_percent: 38,
          transport: 'quic',
        },
        {
          id: 'peer-win',
          name: 'win-rig',
          addr: '100.64.0.21:55557',
          os: 'Windows',
          version: '3.0.0',
          online: true,
          ping_ms: 10.4,
          cpu_percent: 28,
          ram_percent: 52,
          transport: 'quic',
        },
      ],
    },
    '/api/plugins': {
      plugins: [
        {
          name: 'lint',
          tool_name: 'wasm_lint',
          version: '1.2.0',
          enabled: true,
          description: 'Fast sandboxed static lint checks via wasmi.',
          fuel_limit: 500000,
          max_memory_bytes: 16 * 1024 * 1024,
          wasm_size_bytes: 91200,
        },
      ],
    },
    '/api/traces': {
      traces: [
        {
          session_id: 'sess-2027-01-02',
          span_count: 12,
          total_us: 18400,
          error_count: 0,
          last_timestamp: new Date(now - 2000).toISOString(),
        },
      ],
    },
    '/api/tunnel': tunnel,
    '/api/notify': {
      configured: false,
      webhook_masked: null,
      notify_on_approval: true,
      notify_on_panic: true,
      desktop_notifications: true,
    },
    '/api/pty/list': {
      processes: [],
    },
    '/api/settings/autostart': {
      enabled: true,
      supported: true,
    },
    '/api/update/status': {
      current: '3.0.0',
      latest: '3.0.0',
      update_available: false,
    },
  };
}

function startLocalServer(mockData) {
  const html = fs.readFileSync(DASHBOARD_PATH);
  const sseClients = new Set();

  const server = http.createServer((req, res) => {
    const reqUrl = new URL(req.url || '/', BASE_URL);

    if (reqUrl.pathname === '/api/events') {
      res.writeHead(200, {
        'Content-Type': 'text/event-stream; charset=utf-8',
        'Cache-Control': 'no-cache, no-transform',
        Connection: 'keep-alive',
        'X-Accel-Buffering': 'no',
      });
      res.write(': connected\n\n');
      sseClients.add(res);
      req.on('close', () => sseClients.delete(res));
      return;
    }

    if (reqUrl.pathname === '/' || reqUrl.pathname === '/dashboard.html') {
      res.writeHead(200, {
        'Content-Type': 'text/html; charset=utf-8',
        'Cache-Control': 'no-store',
      });
      res.end(html);
      return;
    }

    if (Object.hasOwn(mockData, reqUrl.pathname)) {
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify(mockData[reqUrl.pathname]));
      return;
    }

    if (reqUrl.pathname.startsWith('/api/')) {
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end('{}');
      return;
    }

    res.writeHead(404, { 'Content-Type': 'text/plain' });
    res.end('Not found');
  });

  const keepAlive = setInterval(() => {
    for (const client of sseClients) {
      client.write(': ping\n\n');
    }
  }, 10000);

  return new Promise((resolve) => {
    server.listen(PORT, HOST, () => {
      resolve({
        async close() {
          clearInterval(keepAlive);
          for (const client of sseClients) {
            client.end();
          }
          await new Promise((r) => server.close(r));
        },
      });
    });
  });
}

async function glideAcrossStage(page, durationMs) {
  const stage = page.locator('#stage');
  await stage.waitFor({ state: 'visible', timeout: 5000 });
  const box = await stage.boundingBox();
  if (!box) {
    throw new Error('Could not determine #stage bounding box.');
  }

  const startX = box.x + STAGE_PAD.l + 8;
  const endX = box.x + box.width - STAGE_PAD.r - 8;
  const plotH = Math.max(40, box.height - STAGE_PAD.t - STAGE_PAD.b);
  const midY = box.y + STAGE_PAD.t + plotH * 0.48;

  const steps = 90;
  const startTime = Date.now();
  for (let i = 0; i <= steps; i += 1) {
    const t = i / steps;
    const eased = 0.5 - 0.5 * Math.cos(Math.PI * t);
    const x = startX + (endX - startX) * eased;
    const y = midY + Math.sin(t * Math.PI * 2) * (plotH * 0.08);
    await page.mouse.move(x, y);
    const target = startTime + (i + 1) * (durationMs / steps);
    const wait = target - Date.now();
    if (wait > 0) await page.waitForTimeout(wait);
  }
}

async function main() {
  fs.rmSync(RAW_VIDEO_DIR, { recursive: true, force: true });
  fs.mkdirSync(RAW_VIDEO_DIR, { recursive: true });

  const mockData = buildMockData();
  const server = await startLocalServer(mockData);
  let browser;
  let videoPath = null;

  try {
    browser = await chromium.launch({
      headless: true,
      args: ['--disable-gpu-sandbox', '--enable-webgl', '--ignore-gpu-blocklist'],
    });

    const context = await browser.newContext({
      viewport: { width: 1600, height: 900 },
      colorScheme: 'dark',
      recordVideo: {
        dir: RAW_VIDEO_DIR,
        size: { width: 1600, height: 900 },
      },
    });

    // Guarded for opaque data: origin so the dark pre-frame throws no SecurityError.
    // Deliberately sets ONLY wire_hide_welcome so the real #boot intro plays untouched.
    await context.addInitScript(() => {
      if (location.protocol !== 'http:' && location.protocol !== 'https:') return;
      try {
        localStorage.setItem('wire_hide_welcome', '1');
      } catch {
        // Ignore if storage is unavailable
      }
    });

    await context.route('**/api/**', async (route) => {
      const reqUrl = new URL(route.request().url());
      if (reqUrl.pathname === '/api/events') {
        await route.continue();
        return;
      }
      const payload = mockData[reqUrl.pathname];
      await route.fulfill({
        status: 200,
        contentType: 'application/json',
        body: JSON.stringify(payload !== undefined ? payload : {}),
      });
    });

    const page = await context.newPage();

    // Paint #050506 first to eliminate any initial white Chromium frame.
    await page.goto('data:text/html,<style>html,body{margin:0;background:%23050506}</style>');
    await page.goto(`${BASE_URL}/dashboard.html`, { waitUntil: 'domcontentloaded' });

    // Let the entire real #boot opening sequence and all [data-in] card entrances finish.
    await page.waitForTimeout(BOOT_VISUAL_MS);

    // Release the invisible #boot overlay if dashboard.html's 16200ms timer is still holding it
    // open so glass backdrop-filter resumes and #stage receives pointer hover events.
    const stillBooting = await page.evaluate(() =>
      document.documentElement.classList.contains('booting'),
    );
    if (stillBooting) {
      await page.keyboard.press('Escape');
      await page.waitForFunction(
        () => !document.documentElement.classList.contains('booting'),
        { timeout: 2000 },
      );
    }

    await page.waitForFunction(
      () => document.getElementById('tpState')?.textContent?.includes('ONLINE'),
      { timeout: 5000 },
    );

    // Let LEDs finish warming up and the latency ECG sweep before hovering.
    await page.waitForTimeout(LED_WARMUP_MS);

    // Smoothly trace the latency curve so the crosshair, pearl node dot, and glass tooltip appear.
    await glideAcrossStage(page, STAGE_GLIDE_MS);

    // Brief hold on the settled frame before stopping the recording.
    await page.waitForTimeout(END_PAUSE_MS);

    const video = page.video();
    await context.close();
    videoPath = video ? await video.path() : null;

    if (!videoPath || !fs.existsSync(videoPath)) {
      throw new Error('Playwright did not produce a recorded .webm video.');
    }
    console.log(`Recorded intro video: ${videoPath}`);
  } finally {
    if (browser) await browser.close();
    await server.close();
  }
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
