/* Main site script — Three.js hero loads lazily after first text paint */

/* ── 1. Theme Toggle ── */
const root = document.documentElement;
const themeBtn = document.getElementById('themeToggle');
const savedTheme = localStorage.getItem('wire_site_theme');
let manualTheme = null;
if (savedTheme === 'light' || savedTheme === 'dark') {
  root.setAttribute('data-theme', savedTheme);
  // Treat saved theme only when user explicitly toggled in this session?
  // Let scroll-driven transition run cleanly from dark->light on fresh visits.
}

let onThemeChanged = () => {};
let onManualThemeToggle = () => {};
themeBtn?.addEventListener('click', () => {
  const next = root.getAttribute('data-theme') === 'light' ? 'dark' : 'light';
  manualTheme = next;
  root.setAttribute('data-theme', next);
  root.setAttribute('data-scroll-band', next);
  localStorage.setItem('wire_site_theme', next);
  onManualThemeToggle(next);
  onThemeChanged(next);
});

/* ── 1b. One-Time Staggered Hero Headline Reveal ── */
let heroRevealPlayed = false;
function initHeroHeadlineReveal() {
  if (heroRevealPlayed) return;
  const content = document.querySelector('.hero-content');
  const title = content?.querySelector('.hero-title');
  if (!content || !title) return;

  const prefersReduced = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
  if (prefersReduced) {
    heroRevealPlayed = true;
    return;
  }

  heroRevealPlayed = true;
  const fullLabel = (title.getAttribute('aria-label') || title.textContent || '')
    .replace(/\s+/g, ' ')
    .trim();
  title.setAttribute('aria-label', fullLabel);

  let charIndex = 0;
  const splitTextNode = (node) => {
    const frag = document.createDocumentFragment();
    const parts = (node.nodeValue || '').split(/(\s+)/);
    for (const part of parts) {
      if (!part) continue;
      if (/^\s+$/.test(part)) {
        frag.appendChild(document.createTextNode(' '));
        continue;
      }
      const word = document.createElement('span');
      word.className = 'hero-word';
      word.setAttribute('aria-hidden', 'true');
      for (const ch of Array.from(part)) {
        const span = document.createElement('span');
        span.className = 'hero-char';
        span.setAttribute('aria-hidden', 'true');
        span.style.setProperty('--char-index', String(charIndex));
        span.textContent = ch;
        word.appendChild(span);
        charIndex += 1;
      }
      frag.appendChild(word);
    }
    return frag;
  };

  const transformElement = (el) => {
    const children = Array.from(el.childNodes);
    for (const child of children) {
      if (child.nodeType === Node.TEXT_NODE) {
        if ((child.nodeValue || '').trim().length > 0) {
          el.replaceChild(splitTextNode(child), child);
        }
      } else if (child.nodeType === Node.ELEMENT_NODE) {
        if (child.tagName === 'BR') continue;
        child.setAttribute('aria-hidden', 'true');
        transformElement(child);
      }
    }
  };

  try {
    transformElement(title);
    content.classList.add('hero-anim-play');
    // Remove temporary animation class right after 1.2s finish so compositing stays light
    window.setTimeout(() => {
      content.classList.remove('hero-anim-play');
      content.setAttribute('data-hero-reveal', 'done');
    }, 1260);
  } catch {
    content.classList.remove('hero-anim-play');
  }
}
initHeroHeadlineReveal();

/* ── 2. rAF-Throttled Mouse-Tracking Glass Spotlight ── */
const glassCards = Array.from(document.querySelectorAll('.glass-card'));
let spotFrame = 0;
let spotEvent = null;

function applySpotlight() {
  spotFrame = 0;
  if (!spotEvent) return;
  for (const card of glassCards) {
    const r = card.getBoundingClientRect();
    if (r.bottom < -40 || r.top > window.innerHeight + 40) continue;
    card.style.setProperty('--mx', `${spotEvent.clientX - r.left}px`);
    card.style.setProperty('--my', `${spotEvent.clientY - r.top}px`);
  }
}

window.addEventListener(
  'pointermove',
  (e) => {
    spotEvent = e;
    if (!spotFrame) spotFrame = requestAnimationFrame(applySpotlight);
  },
  { passive: true },
);

/* ── 2b. Shared Button Async State Helper (loading / success / error / idle) ── */
const SVG_NS = 'http://www.w3.org/2000/svg';
function createStateIcon(kind) {
  if (kind === 'loading') {
    const spinner = document.createElement('span');
    spinner.className = 'btn-spinner';
    spinner.setAttribute('aria-hidden', 'true');
    return spinner;
  }
  const svg = document.createElementNS(SVG_NS, 'svg');
  svg.setAttribute('viewBox', '0 0 16 16');
  svg.setAttribute('fill', 'none');
  svg.setAttribute('stroke', 'currentColor');
  svg.setAttribute('stroke-width', '2');
  svg.setAttribute('stroke-linecap', 'round');
  svg.setAttribute('stroke-linejoin', 'round');
  svg.setAttribute('aria-hidden', 'true');
  svg.setAttribute('class', 'btn-state-icon');
  const path = document.createElementNS(SVG_NS, 'path');
  path.setAttribute('d', kind === 'success' ? 'M3.5 8.5l3 3 6-6.5' : 'M4 4l8 8M12 4l-8 8');
  svg.appendChild(path);
  return svg;
}

function setButtonState(btn, state, label) {
  if (!btn) return;
  if (state === 'idle') {
    btn.removeAttribute('data-state');
    btn.removeAttribute('aria-busy');
    btn.disabled = false;
    btn.classList.remove('copied');
    btn.textContent = label;
    return;
  }
  btn.setAttribute('data-state', state);
  btn.setAttribute('aria-busy', state === 'loading' ? 'true' : 'false');
  btn.disabled = state === 'loading';
  btn.classList.toggle('copied', state === 'success' && btn.classList.contains('copy-btn'));
  btn.textContent = '';
  btn.appendChild(createStateIcon(state));
  btn.appendChild(document.createTextNode(label));
}

const waitMs = (ms) =>
  new Promise((resolve) =>
    window.setTimeout(
      resolve,
      window.matchMedia('(prefers-reduced-motion: reduce)').matches ? 0 : ms,
    ),
  );

/* ── 3. Interactive Panic Kill-Switch Demo ── */
const panicDemo = document.getElementById('panicDemo');
const panicToggle = document.getElementById('panicToggle');
const panicStatusText = document.getElementById('panicStatusText');
const panicSubText = document.getElementById('panicSubText');
let panicLocked = false;
let panicResetTimer = 0;

panicToggle?.addEventListener('click', async () => {
  if (panicToggle.getAttribute('data-state') === 'loading') return;
  window.clearTimeout(panicResetTimer);
  const nextLocked = !panicLocked;
  setButtonState(panicToggle, 'loading', nextLocked ? 'Locking…' : 'Unlocking…');
  await waitMs(260);
  panicLocked = nextLocked;
  panicDemo?.classList.toggle('locked', panicLocked);
  if (panicStatusText) {
    panicStatusText.textContent = panicLocked
      ? 'PANIC LOCKED · ALL TOOLS HALTED'
      : 'ENGINE ARMED · GUARDED';
  }
  if (panicSubText) {
    panicSubText.textContent = panicLocked
      ? 'Zero filesystem or shell calls accepted'
      : 'Writes await explicit human approval';
  }
  const settledLabel = panicLocked ? 'UNLOCK ENGINE' : 'LOCK NOW';
  setButtonState(panicToggle, 'success', settledLabel);
  panicResetTimer = window.setTimeout(() => {
    setButtonState(panicToggle, 'idle', settledLabel);
  }, 1200);
});

/* ── 4. Copy Buttons (loading -> success / error inside button) ── */
async function copyText(code) {
  if (!code) return false;
  if (navigator.clipboard?.writeText) {
    try {
      await navigator.clipboard.writeText(code);
      return true;
    } catch {
      // Fallback below when clipboard permission is unavailable
    }
  }
  try {
    const ta = document.createElement('textarea');
    ta.value = code;
    ta.setAttribute('readonly', '');
    ta.style.position = 'fixed';
    ta.style.opacity = '0';
    document.body.appendChild(ta);
    ta.select();
    const ok = document.execCommand('copy');
    ta.remove();
    return Boolean(ok);
  } catch {
    return false;
  }
}

document.querySelectorAll('.copy-btn').forEach((btn) => {
  let resetTimer = 0;
  btn.addEventListener('click', async () => {
    if (btn.getAttribute('data-state') === 'loading') return;
    window.clearTimeout(resetTimer);
    const targetId = btn.getAttribute('data-copy-target');
    const code = targetId ? document.getElementById(targetId)?.textContent?.trim() : '';
    setButtonState(btn, 'loading', 'Copying…');
    const [ok] = await Promise.all([copyText(code), waitMs(220)]);
    if (ok) {
      setButtonState(btn, 'success', 'Copied');
      resetTimer = window.setTimeout(() => setButtonState(btn, 'idle', 'Copy'), 1800);
    } else {
      setButtonState(btn, 'error', 'Failed');
      resetTimer = window.setTimeout(() => setButtonState(btn, 'idle', 'Copy'), 2200);
    }
  });
});

/* ── 4b. Connect Your AI Setup Guide Tabs ── */
const guideTabs = Array.from(document.querySelectorAll('[data-guide-tab]'));
const guidePanels = Array.from(document.querySelectorAll('[data-guide-panel]'));
guideTabs.forEach((tab) => {
  tab.addEventListener('click', () => {
    const id = tab.getAttribute('data-guide-tab');
    guideTabs.forEach((t) => {
      const active = t === tab;
      t.setAttribute('aria-selected', String(active));
      t.classList.toggle('btn-primary', active);
      t.classList.toggle('btn-glass', !active);
    });
    guidePanels.forEach((panel) => {
      panel.hidden = panel.getAttribute('data-guide-panel') !== id;
    });
  });
});

/* ── 5. FAQ Accordion ── */
document.querySelectorAll('.faq-item').forEach((item) => {
  const trigger = item.querySelector('.faq-q');
  const panel = item.querySelector('.faq-a');
  trigger?.addEventListener('click', () => {
    const isOpen = item.classList.toggle('open');
    trigger.setAttribute('aria-expanded', String(isOpen));
    if (panel) {
      panel.style.maxHeight = isOpen ? `${panel.scrollHeight + 8}px` : '0px';
    }
  });
});

/* ── 6. Nothing OS 5×7 Dot-Matrix Preview Tiles ── */
const GLYPHS = {
  '0': [0x0e, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0e],
  '1': [0x04, 0x0c, 0x04, 0x04, 0x04, 0x04, 0x0e],
  '2': [0x0e, 0x11, 0x01, 0x06, 0x08, 0x10, 0x1f],
  '3': [0x1f, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0e],
  '4': [0x02, 0x06, 0x0a, 0x12, 0x1f, 0x02, 0x02],
  '5': [0x1f, 0x10, 0x1e, 0x01, 0x01, 0x11, 0x0e],
  '6': [0x06, 0x08, 0x10, 0x1e, 0x11, 0x11, 0x0e],
  '7': [0x1f, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
  '8': [0x0e, 0x11, 0x11, 0x0e, 0x11, 0x11, 0x0e],
  '9': [0x0e, 0x11, 0x11, 0x0f, 0x01, 0x02, 0x0c],
  '.': [0x00, 0x00, 0x00, 0x00, 0x00, 0x0c, 0x0c],
  '%': [0x18, 0x19, 0x02, 0x04, 0x08, 0x13, 0x03],
};

function drawDotGlyphs(ctx, text, x0, y0, pitch, r, onColor, offColor) {
  let x = x0;
  for (const ch of text) {
    const g = GLYPHS[ch] || [0, 0, 0, 0, 0, 0, 0];
    for (let row = 0; row < 7; row++) {
      for (let col = 0; col < 5; col++) {
        const on = (g[row] >> (4 - col)) & 1;
        ctx.fillStyle = on ? onColor : offColor;
        ctx.beginPath();
        ctx.arc(x + col * pitch, y0 + row * pitch, r, 0, Math.PI * 2);
        ctx.fill();
      }
    }
    x += ch === '.' ? pitch * 3 : pitch * 6.2;
  }
}

function sizeCanvas(canvas) {
  const dpr = Math.min(window.devicePixelRatio || 1, 2);
  const w = Math.max(120, Math.floor(canvas.clientWidth));
  const h = Math.max(48, Math.floor(canvas.clientHeight || Number(canvas.getAttribute('height')) || 54));
  if (canvas.width !== Math.floor(w * dpr) || canvas.height !== Math.floor(h * dpr)) {
    canvas.width = Math.floor(w * dpr);
    canvas.height = Math.floor(h * dpr);
  }
  const ctx = canvas.getContext('2d');
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  return { ctx, w, h };
}

function renderDotTiles(t) {
  const isLight = root.getAttribute('data-theme') === 'light';
  const ink = isLight ? '#161114' : '#F7F2F5';
  const off = isLight ? '#DFD6DA' : '#282125';
  const pearl = isLight ? '#9E356B' : '#F2B5D4';

  const c1 = document.getElementById('tileCalls');
  if (c1) {
    const { ctx, w, h } = sizeCanvas(c1);
    ctx.clearRect(0, 0, w, h);
    const val = String(420 + Math.round(Math.sin(t * 0.9) * 18));
    drawDotGlyphs(ctx, val, 4, 12, 4.4, 1.5, ink, off);
    const bx = Math.max(120, w - 120);
    for (let i = 0; i < 16; i++) {
      const bars = 2 + Math.round((Math.sin(t * 1.4 + i * 0.65) * 0.5 + 0.5) * 5);
      for (let j = 0; j < 7; j++) {
        ctx.fillStyle = j < bars ? (i === 15 ? pearl : ink) : off;
        ctx.beginPath();
        ctx.arc(bx + i * 7, h - 10 - j * 5.6, 1.7, 0, Math.PI * 2);
        ctx.fill();
      }
    }
  }

  const c2 = document.getElementById('tileLatency');
  if (c2) {
    const { ctx, w, h } = sizeCanvas(c2);
    ctx.clearRect(0, 0, w, h);
    const ms = (3.1 + Math.sin(t * 1.1) * 0.3).toFixed(1);
    drawDotGlyphs(ctx, ms, 4, 12, 4.4, 1.5, pearl, off);
    const startX = Math.max(115, w - 135);
    ctx.strokeStyle = pearl;
    ctx.lineWidth = 1.6;
    ctx.beginPath();
    for (let i = 0; i <= 40; i++) {
      const px = startX + (i / 40) * 128;
      const py =
        h * 0.54 -
        Math.sin(i * 0.48 + t * 2.2) * 8 -
        Math.exp(-Math.pow((i - 22) / 2.6, 2)) * 14;
      if (i === 0) ctx.moveTo(px, py);
      else ctx.lineTo(px, py);
    }
    ctx.stroke();
  }

  const c3 = document.getElementById('tilePulse');
  if (c3) {
    const { ctx, w, h } = sizeCanvas(c3);
    ctx.clearRect(0, 0, w, h);
    const rows = [
      { label: 'CPU', pct: 0.14 + Math.sin(t * 0.7) * 0.04, accent: false },
      { label: 'IDX', pct: 0.88, accent: true },
      { label: 'MEM', pct: 0.24, accent: false },
    ];
    rows.forEach((row, ri) => {
      const y = 12 + ri * 16;
      ctx.fillStyle = isLight ? '#62565C' : '#A99EA4';
      ctx.font = '12px "Space Grotesk", sans-serif';
      ctx.fillText(row.label, 2, y + 3);
      const count = 18;
      const lit = Math.round(row.pct * count);
      for (let i = 0; i < count; i++) {
        ctx.fillStyle = i < lit ? (row.accent && i > lit - 4 ? pearl : ink) : off;
        ctx.beginPath();
        ctx.arc(38 + i * ((w - 46) / count), y, 2.0, 0, Math.PI * 2);
        ctx.fill();
      }
    });
  }
}

/* ── 7. Interactive Preview Crosshair Area Chart ── */
const previewChart = document.getElementById('previewChart');
const chartReadout = document.getElementById('chartReadout');
const chartData = [
  { t: '00:00', v: 3.8 },
  { t: '00:05', v: 3.4 },
  { t: '00:10', v: 4.1 },
  { t: '00:15', v: 3.2 },
  { t: '00:20', v: 2.9 },
  { t: '00:25', v: 3.6 },
  { t: '00:30', v: 2.7 },
  { t: '00:35', v: 3.1 },
  { t: '00:40', v: 2.4 },
  { t: '00:45', v: 2.8 },
  { t: '00:50', v: 2.2 },
  { t: '00:55', v: 2.6 },
];
let hoverIdx = 8;

function drawPreviewChart() {
  if (!previewChart) return;
  const { ctx, w, h } = sizeCanvas(previewChart);
  ctx.clearRect(0, 0, w, h);

  const isLight = root.getAttribute('data-theme') === 'light';
  const pearl = isLight ? '#9E356B' : '#F2B5D4';
  const lineEnd = isLight ? '#161114' : '#F7F2F5';
  const grid = isLight ? '#DFD6DA' : '#282125';
  const muted = isLight ? '#62565C' : '#A99EA4';

  const pad = { l: 38, r: 18, t: 22, b: 36 };
  const cw = w - pad.l - pad.r;
  const ch = h - pad.t - pad.b;
  const maxV = 5.0;

  ctx.strokeStyle = grid;
  ctx.lineWidth = 1;
  ctx.font = '12px "Space Grotesk", sans-serif';
  ctx.fillStyle = muted;
  for (let i = 0; i <= 4; i++) {
    const y = pad.t + (ch / 4) * i;
    ctx.beginPath();
    ctx.moveTo(pad.l, y);
    ctx.lineTo(w - pad.r, y);
    ctx.stroke();
    const label = `${(maxV - (maxV / 4) * i).toFixed(1)}`;
    ctx.fillText(label, 4, y + 3);
  }

  const pts = chartData.map((d, i) => ({
    x: pad.l + (i / (chartData.length - 1)) * cw,
    y: pad.t + ch - (d.v / maxV) * ch,
    ...d,
  }));

  // Flat curve stroke (no gradients or colored glow)
  ctx.strokeStyle = lineEnd;
  ctx.lineWidth = 2;
  ctx.beginPath();
  pts.forEach((p, i) => {
    if (i === 0) ctx.moveTo(p.x, p.y);
    else {
      const prev = pts[i - 1];
      const cx = (prev.x + p.x) / 2;
      ctx.bezierCurveTo(cx, prev.y, cx, p.y, p.x, p.y);
    }
  });
  ctx.stroke();

  // Active crosshair
  const act = pts[Math.max(0, Math.min(pts.length - 1, hoverIdx))];
  ctx.strokeStyle = grid;
  ctx.lineWidth = 1;
  ctx.setLineDash([4, 4]);
  ctx.beginPath();
  ctx.moveTo(act.x, pad.t);
  ctx.lineTo(act.x, pad.t + ch);
  ctx.stroke();
  ctx.setLineDash([]);

  // Single accent active point
  ctx.fillStyle = pearl;
  ctx.beginPath();
  ctx.arc(act.x, act.y, 4.5, 0, Math.PI * 2);
  ctx.fill();

  // Flat X-axis active pill
  const pillW = 48;
  const pillH = 20;
  const px = Math.min(Math.max(act.x - pillW / 2, pad.l), w - pad.r - pillW);
  const py = pad.t + ch + 10;
  ctx.fillStyle = pearl;
  ctx.beginPath();
  ctx.roundRect(px, py, pillW, pillH, 999);
  ctx.fill();
  ctx.fillStyle = isLight ? '#FAF6F8' : '#0A0809';
  ctx.textAlign = 'center';
  ctx.fillText(act.t, px + pillW / 2, py + 13.5);
  ctx.textAlign = 'left';

  if (chartReadout) {
    chartReadout.innerHTML = `Sample ${act.t} · <strong>${act.v.toFixed(1)} ms</strong>`;
  }
}

previewChart?.addEventListener('pointermove', (e) => {
  const r = previewChart.getBoundingClientRect();
  const rel = (e.clientX - r.left - 38) / Math.max(1, r.width - 56);
  hoverIdx = Math.round(Math.max(0, Math.min(1, rel)) * (chartData.length - 1));
  drawPreviewChart();
});

let previewTick = 0;
function updatePreview() {
  previewTick += 0.14;
  renderDotTiles(previewTick);
}
updatePreview();
drawPreviewChart();
setInterval(updatePreview, 180);
window.addEventListener('resize', () => {
  renderDotTiles(previewTick);
  drawPreviewChart();
});

/* ── 8. Lazy Three.js Glass Card Fan (loads after text paint) ── */
const heroCanvas = document.getElementById('heroCanvas');
const heroFallback = document.getElementById('heroFallback');
const heroSection = document.querySelector('.hero');

let syncHeroTheme = () => {};
onThemeChanged = (next) => {
  syncHeroTheme(next);
  renderDotTiles(previewTick);
  drawPreviewChart();
};

function showHeroFallback(reason) {
  if (heroCanvas) {
    heroCanvas.setAttribute('data-hero-state', 'fallback');
    heroCanvas.setAttribute('data-hero-reason', reason);
    heroCanvas.style.display = 'none';
  }
  if (heroFallback) {
    const src = heroFallback.getAttribute('data-src');
    if (src && !heroFallback.getAttribute('src')) heroFallback.setAttribute('src', src);
    heroFallback.classList.add('visible');
  }
}

function hasWebGL() {
  try {
    const probe = document.createElement('canvas');
    const gl = probe.getContext('webgl2') || probe.getContext('webgl');
    if (!gl) return false;
    gl.getExtension('WEBGL_lose_context')?.loseContext();
    return true;
  } catch {
    return false;
  }
}

async function initHero3D() {
  if (!heroCanvas || !heroSection) return;

  const prefersReduced = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
  if (prefersReduced) {
    showHeroFallback('reduced-motion');
    return;
  }

  if (!hasWebGL()) {
    showHeroFallback('no-webgl');
    return;
  }

  heroCanvas.setAttribute('data-hero-state', 'loading');
  try {
    const { mountHeroFan } = await import('./hero3d.js');
    const handle = await mountHeroFan({
      canvas: heroCanvas,
      fallback: heroFallback,
      heroSection,
      getTheme: () => root.getAttribute('data-theme') || 'dark',
      onThemeHook: (fn) => {
        syncHeroTheme = fn;
      },
    });
    if (!handle) {
      showHeroFallback('init-failed');
    }
  } catch {
    showHeroFallback('load-error');
  }
}

// Wait until hero text has painted before downloading Three.js & WebP card textures
requestAnimationFrame(() => {
  requestAnimationFrame(() => {
    if ('requestIdleCallback' in window) {
      window.requestIdleCallback(() => {
        initHero3D();
      }, { timeout: 450 });
    } else {
      window.setTimeout(initHero3D, 60);
    }
  });
});

/* ── 9. Single rAF Scroll-Linked Motion Loop (Native Scrolling Only) ── */
const scrollLightBg = document.querySelector('.scroll-light-bg');
const heroCanvasWrap = document.querySelector('.hero-canvas-wrap');
const heroFgLayer = document.querySelector('.hero-fg-layer');
const pinRunway = document.getElementById('preview');
const previewTiles = document.getElementById('previewTiles');
const previewChartCard = document.getElementById('previewChartCard');
const pinProgressFill = document.getElementById('pinProgressFill');

const reducedMotionQuery = window.matchMedia('(prefers-reduced-motion: reduce)');
const clamp01 = (v) => Math.max(0, Math.min(1, v));
const smoothstep = (edge0, edge1, x) => {
  const t = clamp01((x - edge0) / Math.max(1e-6, edge1 - edge0));
  return t * t * (3 - 2 * t);
};
const lerp = (a, b, t) => a + (b - a) * t;

let scrollRafId = 0;
let lastAppliedTheme = root.getAttribute('data-theme') || 'dark';
let lastAppliedBand = root.getAttribute('data-scroll-band') || lastAppliedTheme;
let lastPinQ = -1;

// Step opacity cleanly across the exact WCAG luminance crossover [0.45 -> 0.49]
// so body/muted ink is guaranteed >= 4.5:1 at every scroll position.
function mapScrollOpacity(rawP) {
  if (rawP < 0.5) return rawP * 0.9;
  return 0.49 + (rawP - 0.5) * 1.02;
}

function resolveScrollTheme(opacity) {
  if (opacity <= 0.20) return { theme: 'dark', band: 'dark' };
  if (opacity <= 0.45) return { theme: 'dark', band: 'mid-dark' };
  if (opacity < 0.85) return { theme: 'light', band: 'mid-light' };
  return { theme: 'light', band: 'light' };
}

function applyScrollMotion() {
  scrollRafId = 0;
  const reduced = reducedMotionQuery.matches;
  const y = Math.max(0, window.scrollY || window.pageYOffset || 0);
  const vh = Math.max(1, window.innerHeight || 900);

  // 1. Scroll-driven dark-to-light background overlay (reversible)
  if (manualTheme !== null) {
    const manualOp = manualTheme === 'light' ? 1 : 0;
    if (scrollLightBg) scrollLightBg.style.opacity = String(manualOp);
    document.body.setAttribute('data-scroll-p', String(manualOp));
    document.body.setAttribute('data-scroll-opacity', String(manualOp));
    lastAppliedTheme = manualTheme;
    lastAppliedBand = manualTheme;
  } else {
    const rawP = reduced ? (savedTheme === 'light' ? 1 : 0) : clamp01((y - vh * 0.12) / (vh * 0.78));
    const opacity = reduced ? rawP : mapScrollOpacity(rawP);
    if (scrollLightBg) scrollLightBg.style.opacity = opacity.toFixed(4);
    document.body.setAttribute('data-scroll-p', rawP.toFixed(3));
    document.body.setAttribute('data-scroll-opacity', opacity.toFixed(3));

    const { theme, band } = resolveScrollTheme(opacity);
    if (band !== lastAppliedBand || theme !== lastAppliedTheme) {
      root.classList.add('band-snap');
      if (band !== lastAppliedBand) {
        root.setAttribute('data-scroll-band', band);
        lastAppliedBand = band;
      }
      if (theme !== lastAppliedTheme) {
        root.setAttribute('data-theme', theme);
        lastAppliedTheme = theme;
        onThemeChanged(theme);
      }
      // Force style flush so colors update immediately without lagging behind scroll
      void root.offsetHeight;
      requestAnimationFrame(() => root.classList.remove('band-snap'));
    }
  }

  // Reduced motion: zero parallax movement and static crisp pinned section
  if (reduced) {
    if (heroCanvasWrap) heroCanvasWrap.style.transform = '';
    if (heroFgLayer) heroFgLayer.style.transform = '';
    if (previewTiles) {
      previewTiles.style.transform = '';
      previewTiles.style.opacity = '1';
    }
    if (previewChartCard) {
      previewChartCard.style.transform = '';
      previewChartCard.style.opacity = '1';
    }
    if (pinProgressFill) pinProgressFill.style.transform = 'scaleX(1)';
    if (pinRunway) {
      pinRunway.setAttribute('data-pin-q', 'static');
      pinRunway.setAttribute('data-pin-phase', 'static');
    }
    return;
  }

  // 2. Three-layer hero parallax (bg slow, content normal 1.0x, fg faster)
  const heroScroll = Math.min(y, vh * 1.25);
  if (heroCanvasWrap) {
    heroCanvasWrap.style.transform = `translate3d(0, ${(heroScroll * 0.28).toFixed(2)}px, 0)`;
  }
  if (heroFgLayer) {
    heroFgLayer.style.transform = `translate3d(0, ${(-heroScroll * 0.30).toFixed(2)}px, 0)`;
  }

  // 3. Pinned #preview stage (transform + opacity only, 3 phases over 1 screen)
  if (pinRunway) {
    const navH = 64;
    const rect = pinRunway.getBoundingClientRect();
    const travel = Math.max(1, rect.height - (vh - navH));
    const q = clamp01((navH - rect.top) / travel);

    if (pinProgressFill) {
      pinProgressFill.style.transform = `scaleX(${q.toFixed(4)})`;
    }

    const toPhase2 = smoothstep(0.24, 0.40, q);
    const toPhase3 = smoothstep(0.62, 0.78, q);

    // Phase 1: tiles crisp / chart recessed -> Phase 2: chart focused / tiles softened -> Phase 3: both crisp
    const tilesOpacity = lerp(1.0, 0.68, toPhase2) + lerp(0, 0.32, toPhase3);
    const tilesY = lerp(0, -6, toPhase2) + lerp(0, 6, toPhase3);
    const tilesScale = lerp(1.0, 0.988, toPhase2) + lerp(0, 0.012, toPhase3);

    const chartOpacity = lerp(0.52, 1.0, toPhase2);
    const chartY = lerp(14, 0, toPhase2);
    const chartScale = lerp(0.984, 1.0, toPhase2);

    if (previewTiles) {
      previewTiles.style.opacity = tilesOpacity.toFixed(3);
      previewTiles.style.transform = `translate3d(0, ${tilesY.toFixed(2)}px, 0) scale(${tilesScale.toFixed(4)})`;
    }
    if (previewChartCard) {
      previewChartCard.style.opacity = chartOpacity.toFixed(3);
      previewChartCard.style.transform = `translate3d(0, ${chartY.toFixed(2)}px, 0) scale(${chartScale.toFixed(4)})`;
    }

    // Scrub interactive chart cursor reversibly while pinned
    if (Math.abs(q - lastPinQ) > 0.002) {
      lastPinQ = q;
      if (q > 0.02 && q < 0.98) {
        const scrubIdx = Math.round(clamp01((q - 0.12) / 0.76) * (chartData.length - 1));
        if (scrubIdx !== hoverIdx) {
          hoverIdx = scrubIdx;
          drawPreviewChart();
        }
      }
    }

    const phase = q < 0.34 ? '1' : q < 0.68 ? '2' : '3';
    pinRunway.setAttribute('data-pin-q', q.toFixed(3));
    pinRunway.setAttribute('data-pin-phase', phase);
  }
}

function scheduleScrollFrame() {
  if (!scrollRafId) {
    scrollRafId = requestAnimationFrame(applyScrollMotion);
  }
}

onManualThemeToggle = () => {
  scheduleScrollFrame();
};

window.addEventListener('scroll', scheduleScrollFrame, { passive: true });
window.addEventListener('resize', scheduleScrollFrame, { passive: true });
reducedMotionQuery.addEventListener?.('change', scheduleScrollFrame);
applyScrollMotion();

/* ── 10. Dev-Only Column Grid Overlay (toggle with G key) ── */
const isDevEnvironment = (() => {
  const host = window.location.hostname;
  return (
    host === 'localhost' ||
    host === '127.0.0.1' ||
    host === '[::1]' ||
    host.endsWith('.local') ||
    host.startsWith('ais-dev-')
  );
})();

if (isDevEnvironment) {
  const overlay = document.createElement('div');
  overlay.className = 'dev-grid-overlay';
  overlay.setAttribute('aria-hidden', 'true');
  overlay.hidden = true;

  const badge = document.createElement('div');
  badge.className = 'dev-grid-badge';

  const syncOverlayColumns = () => {
    const styles = getComputedStyle(document.documentElement);
    const cols = parseInt(styles.getPropertyValue('--grid-cols'), 10) || 12;
    const gap = styles.getPropertyValue('--grid-gap').trim() || '24px';
    const margin = styles.getPropertyValue('--grid-margin').trim() || '72px';
    const currentCols = overlay.querySelectorAll('.dev-grid-col').length;
    if (currentCols !== cols) {
      overlay.innerHTML = '';
      for (let i = 0; i < cols; i += 1) {
        const col = document.createElement('div');
        col.className = 'dev-grid-col';
        overlay.appendChild(col);
      }
      overlay.appendChild(badge);
    }
    badge.textContent = `${cols} col · ${gap} gap · ${margin} margin · G to toggle`;
  };

  syncOverlayColumns();
  document.body.appendChild(overlay);
  window.addEventListener('resize', syncOverlayColumns);

  window.addEventListener('keydown', (e) => {
    if (e.metaKey || e.ctrlKey || e.altKey) return;
    const target = e.target;
    if (
      target instanceof HTMLElement &&
      (target.isContentEditable ||
        /^(INPUT|TEXTAREA|SELECT)$/.test(target.tagName))
    ) {
      return;
    }
    if (e.key === 'g' || e.key === 'G') {
      overlay.hidden = !overlay.hidden;
      if (!overlay.hidden) syncOverlayColumns();
    }
  });
}
