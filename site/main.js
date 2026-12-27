import * as THREE from 'three';
import { RoomEnvironment } from 'three/addons/environments/RoomEnvironment.js';

/* ── 1. Theme Toggle ── */
const root = document.documentElement;
const themeBtn = document.getElementById('themeToggle');
const savedTheme = localStorage.getItem('wire_site_theme');
if (savedTheme === 'light' || savedTheme === 'dark') {
  root.setAttribute('data-theme', savedTheme);
}

let onThemeChanged = () => {};
themeBtn?.addEventListener('click', () => {
  const next = root.getAttribute('data-theme') === 'light' ? 'dark' : 'light';
  root.setAttribute('data-theme', next);
  localStorage.setItem('wire_site_theme', next);
  onThemeChanged(next);
});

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

/* ── 3. Interactive Panic Kill-Switch Demo ── */
const panicDemo = document.getElementById('panicDemo');
const panicToggle = document.getElementById('panicToggle');
const panicStatusText = document.getElementById('panicStatusText');
const panicSubText = document.getElementById('panicSubText');
let panicLocked = false;

panicToggle?.addEventListener('click', () => {
  panicLocked = !panicLocked;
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
  if (panicToggle) {
    panicToggle.textContent = panicLocked ? 'UNLOCK ENGINE' : 'LOCK NOW';
  }
});

/* ── 4. Copy Buttons ── */
document.querySelectorAll('.copy-btn').forEach((btn) => {
  btn.addEventListener('click', async () => {
    const targetId = btn.getAttribute('data-copy-target');
    const code = targetId ? document.getElementById(targetId)?.textContent?.trim() : '';
    if (!code) return;
    try {
      await navigator.clipboard.writeText(code);
    } catch {
      const ta = document.createElement('textarea');
      ta.value = code;
      document.body.appendChild(ta);
      ta.select();
      document.execCommand('copy');
      ta.remove();
    }
    btn.classList.add('copied');
    btn.textContent = 'Copied';
    setTimeout(() => {
      btn.classList.remove('copied');
      btn.textContent = 'Copy';
    }, 1800);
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
  const ink = isLight ? '#0B0B0D' : '#F5F5F7';
  const off = isLight ? 'rgba(11,11,13,0.08)' : 'rgba(255,255,255,0.08)';
  const pearl = isLight ? '#C75F93' : '#F2B5D4';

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
      ctx.fillStyle = isLight ? '#52525B' : '#8E8E98';
      ctx.font = '10px "Space Mono", monospace';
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
  const pearl = isLight ? '#C75F93' : '#F2B5D4';
  const lineEnd = isLight ? '#0B0B0D' : '#FFFFFF';
  const grid = isLight ? 'rgba(11,11,13,0.08)' : 'rgba(255,255,255,0.07)';
  const muted = isLight ? '#52525B' : '#71717A';

  const pad = { l: 38, r: 18, t: 22, b: 36 };
  const cw = w - pad.l - pad.r;
  const ch = h - pad.t - pad.b;
  const maxV = 5.0;

  ctx.strokeStyle = grid;
  ctx.lineWidth = 1;
  ctx.font = '10px "Space Mono", monospace';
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

  // Gradient fill
  const area = ctx.createLinearGradient(0, pad.t, 0, pad.t + ch);
  area.addColorStop(0, isLight ? 'rgba(199,95,147,0.22)' : 'rgba(242,181,212,0.22)');
  area.addColorStop(1, 'rgba(242,181,212,0)');
  ctx.beginPath();
  ctx.moveTo(pts[0].x, pad.t + ch);
  pts.forEach((p, i) => {
    if (i === 0) ctx.lineTo(p.x, p.y);
    else {
      const prev = pts[i - 1];
      const cx = (prev.x + p.x) / 2;
      ctx.bezierCurveTo(cx, prev.y, cx, p.y, p.x, p.y);
    }
  });
  ctx.lineTo(pts[pts.length - 1].x, pad.t + ch);
  ctx.closePath();
  ctx.fillStyle = area;
  ctx.fill();

  // Curve stroke
  const strokeGrad = ctx.createLinearGradient(pad.l, 0, w - pad.r, 0);
  strokeGrad.addColorStop(0, lineEnd);
  strokeGrad.addColorStop(1, pearl);
  ctx.strokeStyle = strokeGrad;
  ctx.lineWidth = 2.2;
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
  ctx.strokeStyle = isLight ? 'rgba(11,11,13,0.28)' : 'rgba(255,255,255,0.28)';
  ctx.lineWidth = 1;
  ctx.setLineDash([4, 4]);
  ctx.beginPath();
  ctx.moveTo(act.x, pad.t);
  ctx.lineTo(act.x, pad.t + ch);
  ctx.stroke();
  ctx.setLineDash([]);

  // Node glow
  ctx.fillStyle = isLight ? 'rgba(199,95,147,0.24)' : 'rgba(242,181,212,0.28)';
  ctx.beginPath();
  ctx.arc(act.x, act.y, 10, 0, Math.PI * 2);
  ctx.fill();
  ctx.fillStyle = pearl;
  ctx.beginPath();
  ctx.arc(act.x, act.y, 4.5, 0, Math.PI * 2);
  ctx.fill();

  // Inverted stark X-axis pill
  const pillW = 48;
  const pillH = 20;
  const px = Math.min(Math.max(act.x - pillW / 2, pad.l), w - pad.r - pillW);
  const py = pad.t + ch + 10;
  ctx.fillStyle = isLight ? '#0B0B0D' : '#FFFFFF';
  ctx.beginPath();
  ctx.roundRect(px, py, pillW, pillH, 999);
  ctx.fill();
  ctx.fillStyle = isLight ? '#F5F5F7' : '#050506';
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

/* ── 8. Three.js Hero Sculpture (with Software-WebGL Pacing) ── */
const heroCanvas = document.getElementById('heroCanvas');
const heroFallback = document.getElementById('heroFallback');

function initHero3D() {
  if (!heroCanvas) return;
  let renderer;
  try {
    const probe = heroCanvas.getContext('webgl2', { alpha: true }) || heroCanvas.getContext('webgl', { alpha: true });
    if (!probe) throw new Error('No WebGL');
    const dbg = probe.getExtension('WEBGL_debug_renderer_info');
    const gpuStr = dbg ? String(probe.getParameter(dbg.UNMASKED_RENDERER_WEBGL)) : '';
    const isSoftwareGl = /SwiftShader|llvmpipe|softpipe|Software|Basic Render/i.test(gpuStr);

    renderer = new THREE.WebGLRenderer({
      canvas: heroCanvas,
      context: probe,
      antialias: !isSoftwareGl,
      alpha: true,
      powerPreference: 'high-performance',
    });
    renderer.setPixelRatio(isSoftwareGl ? 1 : Math.min(window.devicePixelRatio || 1, 2));
    renderer.toneMapping = THREE.ACESFilmicToneMapping;
    renderer.toneMappingExposure = 1.1;

    const scene = new THREE.Scene();
    const camera = new THREE.PerspectiveCamera(42, 1, 0.1, 100);
    camera.position.set(0, 0.1, 8.6);

    const pmrem = new THREE.PMREMGenerator(renderer);
    const envTex = pmrem.fromScene(new RoomEnvironment(), 0.04).texture;
    scene.environment = envTex;

    const sculpture = new THREE.Group();
    sculpture.position.set(3.05, -0.05, 0);
    scene.add(sculpture);

    // Core matte-obsidian brushed-chrome sphere
    const coreMat = new THREE.MeshStandardMaterial({
      color: new THREE.Color('#141418'),
      metalness: 0.92,
      roughness: 0.24,
      envMapIntensity: 1.35,
    });
    const core = new THREE.Mesh(new THREE.SphereGeometry(1.42, 48, 48), coreMat);
    sculpture.add(core);

    // Inner dot-matrix lattice halo
    const wireMat = new THREE.MeshBasicMaterial({
      color: new THREE.Color('#f5f5f7'),
      wireframe: true,
      transparent: true,
      opacity: 0.08,
    });
    const cage = new THREE.Mesh(new THREE.IcosahedronGeometry(1.62, 2), wireMat);
    sculpture.add(cage);

    // Beveled orbital chrome rings
    const ringMat = new THREE.MeshStandardMaterial({
      color: new THREE.Color('#d4d4dc'),
      metalness: 0.95,
      roughness: 0.18,
    });
    const pearlRingMat = new THREE.MeshStandardMaterial({
      color: new THREE.Color('#f2b5d4'),
      emissive: new THREE.Color('#d886b2'),
      emissiveIntensity: 0.55,
      metalness: 0.7,
      roughness: 0.22,
    });

    const ring1 = new THREE.Mesh(new THREE.TorusGeometry(2.08, 0.042, 20, 96), ringMat);
    ring1.rotation.set(1.08, 0.42, 0.2);
    sculpture.add(ring1);

    const ring2 = new THREE.Mesh(new THREE.TorusGeometry(2.44, 0.02, 16, 96), pearlRingMat);
    ring2.rotation.set(-0.62, 0.85, 0.4);
    sculpture.add(ring2);

    // Flowing sculptural monochrome conduits orbiting tightly around the sphere
    const conduitMat = new THREE.MeshStandardMaterial({
      color: new THREE.Color('#b8b8c2'),
      metalness: 0.88,
      roughness: 0.28,
    });
    const curves = [
      new THREE.CatmullRomCurve3([
        new THREE.Vector3(-2.15, -1.25, -0.7),
        new THREE.Vector3(-1.05, -0.5, 1.35),
        new THREE.Vector3(0.45, 1.0, 1.35),
        new THREE.Vector3(2.05, 1.35, -0.45),
      ]),
      new THREE.CatmullRomCurve3([
        new THREE.Vector3(-1.85, 1.35, -0.55),
        new THREE.Vector3(-0.7, 0.45, -1.45),
        new THREE.Vector3(0.95, -0.95, 1.15),
        new THREE.Vector3(2.25, -1.15, -0.25),
      ]),
    ];
    curves.forEach((curve, idx) => {
      const geo = new THREE.TubeGeometry(curve, 64, idx === 0 ? 0.048 : 0.032, 12, false);
      sculpture.add(new THREE.Mesh(geo, idx === 0 ? conduitMat : pearlRingMat));
    });

    // Subtle micro-particle field
    const pCount = 160;
    const pPos = new Float32Array(pCount * 3);
    for (let i = 0; i < pCount; i++) {
      const rad = 2.8 + Math.random() * 3.2;
      const th = Math.random() * Math.PI * 2;
      const ph = Math.acos(2 * Math.random() - 1);
      pPos[i * 3] = rad * Math.sin(ph) * Math.cos(th);
      pPos[i * 3 + 1] = rad * Math.sin(ph) * Math.sin(th);
      pPos[i * 3 + 2] = rad * Math.cos(ph);
    }
    const pGeo = new THREE.BufferGeometry();
    pGeo.setAttribute('position', new THREE.BufferAttribute(pPos, 3));
    const pMat = new THREE.PointsMaterial({
      color: '#f2b5d4',
      size: 0.032,
      transparent: true,
      opacity: 0.6,
    });
    const particles = new THREE.Points(pGeo, pMat);
    sculpture.add(particles);

    // Lighting rig: cool specular key + Blush Pearl rim
    const keyLight = new THREE.DirectionalLight('#ffffff', 2.4);
    keyLight.position.set(5, 5, 6);
    scene.add(keyLight);

    const pearlRim = new THREE.PointLight('#f2b5d4', 18, 18, 1.5);
    pearlRim.position.set(3.2, -1.5, 4.2);
    scene.add(pearlRim);

    const coolBack = new THREE.PointLight('#d8dce8', 8, 16, 1.5);
    coolBack.position.set(-4, 3, -3);
    scene.add(coolBack);

    const resize = () => {
      const w = heroCanvas.parentElement?.clientWidth || window.innerWidth;
      const h = heroCanvas.parentElement?.clientHeight || window.innerHeight;
      renderer.setSize(w, h, false);
      camera.aspect = w / Math.max(1, h);
      camera.updateProjectionMatrix();
      sculpture.position.x = w < 860 ? 0 : 3.05;
      sculpture.scale.setScalar(w < 860 ? 0.68 : 0.96);
    };
    resize();
    window.addEventListener('resize', resize);

    let pointerX = 0;
    let pointerY = 0;
    window.addEventListener(
      'pointermove',
      (e) => {
        pointerX = (e.clientX / Math.max(1, window.innerWidth) - 0.5) * 2;
        pointerY = (e.clientY / Math.max(1, window.innerHeight) - 0.5) * 2;
      },
      { passive: true },
    );

    const syncTheme3D = (mode) => {
      const isLight = mode === 'light';
      coreMat.color.set(isLight ? '#2a2a32' : '#141418');
      wireMat.color.set(isLight ? '#0b0b0d' : '#f5f5f7');
      wireMat.opacity = isLight ? 0.08 : 0.075;
      pMat.color.set(isLight ? '#c75f93' : '#f2b5d4');
    };
    syncTheme3D(root.getAttribute('data-theme'));

    onThemeChanged = (next) => {
      syncTheme3D(next);
      renderDotTiles(previewTick);
      drawPreviewChart();
    };

    const reducedMotion = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
    let lastT = performance.now();
    let elapsed = 0;
    let disposed = false;

    const afterDraw = (fn) => {
      const gl = renderer.getContext();
      if (isSoftwareGl && typeof gl.fenceSync === 'function') {
        const sync = gl.fenceSync(gl.SYNC_GPU_COMMANDS_COMPLETE, 0);
        gl.flush();
        const poll = () => {
          if (disposed) return;
          const status = gl.clientWaitSync(sync, 0, 0);
          if (status === gl.ALREADY_SIGNALED || status === gl.CONDITION_SATISFIED || status === gl.WAIT_FAILED) {
            gl.deleteSync(sync);
            setTimeout(fn, 80);
          } else {
            setTimeout(poll, 24);
          }
        };
        setTimeout(poll, 24);
      } else {
        requestAnimationFrame(fn);
      }
    };

    const tick = (now = performance.now()) => {
      if (disposed) return;
      const dt = Math.min(0.05, Math.max(0.001, (now - lastT) / 1000));
      lastT = now;
      elapsed += dt;

      const scrollP = Math.min(1, window.scrollY / Math.max(1, window.innerHeight));
      const targetRotY = elapsed * (reducedMotion ? 0.02 : 0.22) + pointerX * 0.28 + scrollP * 0.65;
      const targetRotX = pointerY * 0.16 + Math.sin(elapsed * 0.35) * 0.08;

      sculpture.rotation.y = THREE.MathUtils.damp(sculpture.rotation.y, targetRotY, 4.0, dt);
      sculpture.rotation.x = THREE.MathUtils.damp(sculpture.rotation.x, targetRotX, 4.0, dt);
      ring1.rotation.z += dt * (reducedMotion ? 0.02 : 0.26);
      ring2.rotation.z -= dt * (reducedMotion ? 0.015 : 0.19);
      cage.rotation.y -= dt * 0.08;
      particles.rotation.y += dt * 0.05;
      sculpture.position.y = -0.05 - scrollP * 0.85;

      renderer.render(scene, camera);
      if (!reducedMotion) afterDraw(() => tick(performance.now()));
    };
    tick(performance.now());

    window.addEventListener('beforeunload', () => {
      disposed = true;
      pmrem.dispose();
      envTex.dispose();
      renderer.dispose();
    });
  } catch {
    heroFallback?.classList.add('visible');
    onThemeChanged = () => {
      renderDotTiles(previewTick);
      drawPreviewChart();
    };
  }
}

initHero3D();

/* ── 9. GSAP + ScrollTrigger + Lenis Smooth Choreography ── */
window.addEventListener('load', () => {
  const reduced = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
  const gsapLib = window.gsap;
  const ScrollTriggerLib = window.ScrollTrigger;
  const LenisLib = window.Lenis;

  if (gsapLib && ScrollTriggerLib && !reduced) {
    gsapLib.registerPlugin(ScrollTriggerLib);

    if (LenisLib) {
      const lenis = new LenisLib({ duration: 1.05, smoothWheel: true });
      lenis.on('scroll', ScrollTriggerLib.update);
      gsapLib.ticker.add((time) => lenis.raf(time * 1000));
      gsapLib.ticker.lagSmoothing(0);
    }

    gsapLib.utils.toArray('.reveal').forEach((el, idx) => {
      gsapLib.fromTo(
        el,
        { y: 20, opacity: 0.9 },
        {
          y: 0,
          opacity: 1,
          duration: 0.65,
          delay: (idx % 3) * 0.05,
          ease: 'power2.out',
          scrollTrigger: { trigger: el, start: 'top 90%', once: true },
        },
      );
    });

    const previewEl = document.getElementById('previewWindow');
    if (previewEl) {
      gsapLib.fromTo(
        previewEl,
        { scale: 0.97, y: 18 },
        {
          scale: 1,
          y: 0,
          ease: 'power2.out',
          scrollTrigger: {
            trigger: previewEl,
            start: 'top 88%',
            end: 'top 35%',
            scrub: 0.6,
          },
        },
      );
    }
  }
});
