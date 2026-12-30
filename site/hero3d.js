import * as THREE from 'three';
import { RoomEnvironment } from 'three/addons/environments/RoomEnvironment.js';

const CARD_DEFS = [
  {
    src: './assets/cards/fleet.webp',
    label: 'Fleet Mesh',
    x: -1.18,
    y: 0.72,
    z: -1.08,
    rotX: -0.06,
    rotY: 0.32,
    rotZ: 0.14,
    scale: 0.74,
    featured: false,
  },
  {
    src: './assets/cards/routes.webp',
    label: 'Repo Jails',
    x: -0.58,
    y: 0.34,
    z: -0.5,
    rotX: -0.03,
    rotY: 0.18,
    rotZ: 0.07,
    scale: 0.84,
    featured: false,
  },
  {
    src: './assets/cards/mission.webp',
    label: 'Mission Control',
    x: 0,
    y: 0.02,
    z: 0.24,
    rotX: 0.01,
    rotY: -0.08,
    rotZ: 0,
    scale: 0.92,
    featured: true,
  },
  {
    src: './assets/cards/terminal.webp',
    label: 'Live Terminal',
    x: 0.62,
    y: -0.34,
    z: -0.36,
    rotX: 0.02,
    rotY: -0.22,
    rotZ: -0.07,
    scale: 0.84,
    featured: false,
  },
  {
    src: './assets/cards/traces.webp',
    label: 'Traces & Flamegraph',
    x: 1.18,
    y: -0.7,
    z: -0.94,
    rotX: 0.05,
    rotY: -0.34,
    rotZ: -0.14,
    scale: 0.74,
    featured: false,
  },
];

// Match exact aspect ratio of compressed 768x536 WebP textures (1.4328:1)
const CARD_W = 2.66;
const CARD_H = 1.86;
const CARD_R = 0.13;
const GLASS_DEPTH = 0.056;
const BEVEL = 0.015;

// Reusable scratch state for zero per-frame allocations
const _targetPos = { x: 0, y: 0, z: 0 };

function createRoundedShape(w, h, r) {
  const hw = w * 0.5;
  const hh = h * 0.5;
  const cr = Math.min(r, hw, hh);
  const s = new THREE.Shape();
  s.moveTo(-hw + cr, -hh);
  s.lineTo(hw - cr, -hh);
  s.quadraticCurveTo(hw, -hh, hw, -hh + cr);
  s.lineTo(hw, hh - cr);
  s.quadraticCurveTo(hw, hh, hw - cr, hh);
  s.lineTo(-hw + cr, hh);
  s.quadraticCurveTo(-hw, hh, -hw, hh - cr);
  s.lineTo(-hw, -hh + cr);
  s.quadraticCurveTo(-hw, -hh, -hw + cr, -hh);
  return s;
}

function createNormalizedRoundedPlane(w, h, r, curveSegments = 10) {
  const geo = new THREE.ShapeGeometry(createRoundedShape(w, h, r), curveSegments);
  const pos = geo.attributes.position;
  const uv = geo.attributes.uv;
  for (let i = 0; i < pos.count; i += 1) {
    uv.setXY(i, (pos.getX(i) + w * 0.5) / w, (pos.getY(i) + h * 0.5) / h);
  }
  uv.needsUpdate = true;
  return geo;
}

function createEdgeLoopGeometry(shape, zOffset, curveSegments = 10) {
  const pts = shape.getPoints(curveSegments);
  const positions = new Float32Array(pts.length * 3);
  for (let i = 0; i < pts.length; i += 1) {
    positions[i * 3] = pts[i].x;
    positions[i * 3 + 1] = pts[i].y;
    positions[i * 3 + 2] = zOffset;
  }
  const geo = new THREE.BufferGeometry();
  geo.setAttribute('position', new THREE.BufferAttribute(positions, 3));
  return geo;
}

function createReflectionSheenTexture() {
  const canvas = document.createElement('canvas');
  canvas.width = 256;
  canvas.height = 256;
  const ctx = canvas.getContext('2d');
  const grad = ctx.createLinearGradient(0, 0, 256, 256);
  grad.addColorStop(0.0, 'rgba(255,255,255,0.0)');
  grad.addColorStop(0.24, 'rgba(255,255,255,0.0)');
  grad.addColorStop(0.36, 'rgba(255,255,255,0.28)');
  grad.addColorStop(0.45, 'rgba(255,255,255,0.06)');
  grad.addColorStop(0.62, 'rgba(255,255,255,0.0)');
  grad.addColorStop(0.76, 'rgba(255,240,248,0.12)');
  grad.addColorStop(0.86, 'rgba(255,255,255,0.0)');
  grad.addColorStop(1.0, 'rgba(255,255,255,0.0)');
  ctx.fillStyle = grad;
  ctx.fillRect(0, 0, 256, 256);
  const tex = new THREE.CanvasTexture(canvas);
  tex.colorSpace = THREE.SRGBColorSpace;
  return tex;
}

function createSoftShadowTexture() {
  const canvas = document.createElement('canvas');
  canvas.width = 256;
  canvas.height = 256;
  const ctx = canvas.getContext('2d');
  const g = ctx.createRadialGradient(128, 128, 8, 128, 128, 124);
  g.addColorStop(0, 'rgba(242,181,212,0.18)');
  g.addColorStop(0.45, 'rgba(18,12,15,0.18)');
  g.addColorStop(1, 'rgba(0,0,0,0)');
  ctx.fillStyle = g;
  ctx.fillRect(0, 0, 256, 256);
  const tex = new THREE.CanvasTexture(canvas);
  tex.colorSpace = THREE.SRGBColorSpace;
  return tex;
}

export async function mountHeroFan({ canvas, fallback, heroSection, getTheme, onThemeHook }) {
  if (!canvas || !heroSection) return null;

  let probe;
  try {
    probe =
      canvas.getContext('webgl2', { alpha: true, antialias: true, powerPreference: 'high-performance' }) ||
      canvas.getContext('webgl', { alpha: true, antialias: true, powerPreference: 'high-performance' });
  } catch {
    probe = null;
  }

  if (!probe) {
    canvas.setAttribute('data-hero-state', 'fallback');
    fallback?.classList.add('visible');
    return null;
  }

  const dbg = probe.getExtension('WEBGL_debug_renderer_info');
  const gpuStr = dbg ? String(probe.getParameter(dbg.UNMASKED_RENDERER_WEBGL)) : '';
  const isSoftwareGl = /SwiftShader|llvmpipe|softpipe|Software|Basic Render/i.test(gpuStr);

  const renderer = new THREE.WebGLRenderer({
    canvas,
    context: probe,
    antialias: !isSoftwareGl,
    alpha: true,
    powerPreference: 'high-performance',
  });
  renderer.outputColorSpace = THREE.SRGBColorSpace;
  renderer.toneMapping = THREE.ACESFilmicToneMapping;
  renderer.toneMappingExposure = 1.08;
  renderer.setPixelRatio(isSoftwareGl ? 1 : Math.min(window.devicePixelRatio || 1, 2));
  renderer.shadowMap.enabled = false;

  const scene = new THREE.Scene();
  const camera = new THREE.PerspectiveCamera(34, 1, 0.1, 40);
  camera.position.set(0, 0.06, 8.85);

  // Studio environment reflections for glass bevels and clearcoat
  const pmrem = new THREE.PMREMGenerator(renderer);
  const envTex = pmrem.fromScene(new RoomEnvironment(), 0.04).texture;
  scene.environment = envTex;
  pmrem.dispose();

  // Warm-neutral key + cool hemisphere + blush rim lighting
  const hemi = new THREE.HemisphereLight('#f7eef3', '#1d1519', 1.15);
  scene.add(hemi);

  const keyLight = new THREE.DirectionalLight('#fff8fb', 2.2);
  keyLight.position.set(4.5, 5.2, 6.2);
  scene.add(keyLight);

  const rimLight = new THREE.DirectionalLight('#f2b5d4', 1.9);
  rimLight.position.set(-4.2, 2.2, 2.5);
  scene.add(rimLight);

  const edgeBack = new THREE.DirectionalLight('#dce4f2', 1.2);
  edgeBack.position.set(2.5, -3.5, -4.0);
  scene.add(edgeBack);

  const fanGroup = new THREE.Group();
  fanGroup.name = 'glass_card_fan';
  scene.add(fanGroup);

  // Shared geometries built once and reused across all 5 cards
  const slabShape = createRoundedShape(CARD_W, CARD_H, CARD_R);
  const slabGeo = new THREE.ExtrudeGeometry(slabShape, {
    depth: GLASS_DEPTH,
    bevelEnabled: true,
    bevelThickness: BEVEL,
    bevelSize: BEVEL,
    bevelSegments: 3,
    curveSegments: 12,
  });
  slabGeo.translate(0, 0, -GLASS_DEPTH * 0.5);

  const artGeo = createNormalizedRoundedPlane(CARD_W - 0.08, CARD_H - 0.08, CARD_R - 0.03, 12);
  const sheenGeo = createNormalizedRoundedPlane(CARD_W - 0.04, CARD_H - 0.04, CARD_R - 0.015, 12);
  const frontEdgeGeo = createEdgeLoopGeometry(
    createRoundedShape(CARD_W + BEVEL * 0.9, CARD_H + BEVEL * 0.9, CARD_R + BEVEL * 0.4),
    GLASS_DEPTH * 0.5 + BEVEL + 0.002,
    14,
  );
  const backEdgeGeo = createEdgeLoopGeometry(
    createRoundedShape(CARD_W + BEVEL * 0.9, CARD_H + BEVEL * 0.9, CARD_R + BEVEL * 0.4),
    -(GLASS_DEPTH * 0.5 + BEVEL + 0.002),
    14,
  );

  // Shared PBR optical smoked-glass slab materials (preserves deep card blacks)
  const glassFaceMat = new THREE.MeshPhysicalMaterial({
    color: new THREE.Color('#0f0b0d'),
    metalness: 0.06,
    roughness: 0.06,
    clearcoat: 1.0,
    clearcoatRoughness: 0.04,
    ior: 1.52,
    reflectivity: 1.0,
    envMapIntensity: 1.8,
    transparent: true,
    opacity: 0.09,
    depthWrite: false,
  });

  const glassEdgeMat = new THREE.MeshPhysicalMaterial({
    color: new THREE.Color('#f0dce6'),
    metalness: 0.58,
    roughness: 0.12,
    clearcoat: 1.0,
    clearcoatRoughness: 0.05,
    emissive: new THREE.Color('#4a2939'),
    emissiveIntensity: 0.55,
    envMapIntensity: 2.3,
    transparent: true,
    opacity: 0.78,
  });

  const backPlateMat = new THREE.MeshStandardMaterial({
    color: new THREE.Color('#140f12'),
    metalness: 0.3,
    roughness: 0.34,
    envMapIntensity: 0.9,
  });

  const sheenTex = createReflectionSheenTexture();
  const sheenMat = new THREE.MeshBasicMaterial({
    map: sheenTex,
    transparent: true,
    opacity: 0.24,
    depthWrite: false,
    blending: THREE.AdditiveBlending,
  });

  const accentEdgeMat = new THREE.LineBasicMaterial({
    color: new THREE.Color('#f2b5d4'),
    transparent: true,
    opacity: 0.96,
  });

  const subtleEdgeMat = new THREE.LineBasicMaterial({
    color: new THREE.Color('#dfd0d8'),
    transparent: true,
    opacity: 0.68,
  });

  const backEdgeMat = new THREE.LineBasicMaterial({
    color: new THREE.Color('#9c8691'),
    transparent: true,
    opacity: 0.42,
  });

  // Soft ambient grounding glow behind the fan
  const glowTex = createSoftShadowTexture();
  const glowMat = new THREE.MeshBasicMaterial({
    map: glowTex,
    transparent: true,
    opacity: 0.85,
    depthWrite: false,
  });
  const glowPlane = new THREE.Mesh(new THREE.PlaneGeometry(6.8, 4.6), glowMat);
  glowPlane.position.set(0, -0.1, -1.6);
  glowPlane.renderOrder = -1;
  fanGroup.add(glowPlane);

  // Load compressed WebP textures asynchronously
  const maxAniso = renderer.capabilities.getMaxAnisotropy();
  const loader = new THREE.TextureLoader();
  const loadedTextures = [];
  const artMaterials = [];
  const cards = [];

  const loadTex = (url) =>
    new Promise((resolve, reject) => {
      loader.load(
        url,
        (tex) => {
          tex.colorSpace = THREE.SRGBColorSpace;
          tex.anisotropy = maxAniso;
          tex.minFilter = THREE.LinearMipmapLinearFilter;
          tex.magFilter = THREE.LinearFilter;
          tex.generateMipmaps = true;
          tex.needsUpdate = true;
          loadedTextures.push(tex);
          resolve(tex);
        },
        undefined,
        reject,
      );
    });

  // Build cards immediately with smoked-glass placeholders, then swap in real WebPs
  CARD_DEFS.forEach((def, idx) => {
    const card = new THREE.Group();
    card.name = `card_${idx}`;
    card.position.set(def.x, def.y, def.z);
    card.rotation.set(def.rotX, def.rotY, def.rotZ);
    card.scale.setScalar(def.scale);

    // 1. Solid smoked backing plate inside the glass slab
    const back = new THREE.Mesh(artGeo, backPlateMat);
    back.position.z = -GLASS_DEPTH * 0.5 + 0.004;
    back.rotation.y = Math.PI;
    back.renderOrder = idx * 4;
    card.add(back);

    // 2. Real product screenshot artwork layer
    const artMat = new THREE.MeshStandardMaterial({
      color: new THREE.Color('#221b1f'),
      roughness: 0.34,
      metalness: 0.06,
      envMapIntensity: 0.45,
    });
    artMaterials.push(artMat);
    const art = new THREE.Mesh(artGeo, artMat);
    art.position.z = GLASS_DEPTH * 0.5 - 0.001;
    art.renderOrder = idx * 4 + 1;
    card.add(art);

    // 3. Thick extruded beveled glass housing (caps = faceMat, extruded rim = edgeMat)
    const slab = new THREE.Mesh(slabGeo, [glassFaceMat, glassEdgeMat]);
    slab.renderOrder = idx * 4 + 2;
    card.add(slab);

    // 4. Diagonal soft reflection sheen across the front glass
    const sheen = new THREE.Mesh(sheenGeo, sheenMat);
    sheen.position.z = GLASS_DEPTH * 0.5 + BEVEL - 0.003;
    sheen.renderOrder = idx * 4 + 3;
    card.add(sheen);

    // 5. Crisp machined front & back edge highlights
    const frontRim = new THREE.LineLoop(frontEdgeGeo, def.featured ? accentEdgeMat : subtleEdgeMat);
    frontRim.renderOrder = idx * 4 + 3;
    card.add(frontRim);

    const backRim = new THREE.LineLoop(backEdgeGeo, backEdgeMat);
    backRim.renderOrder = idx * 4 + 3;
    card.add(backRim);

    fanGroup.add(card);
    cards.push({ group: card, def, sheen, phase: idx * 0.85 });
  });

  const syncTheme = (mode) => {
    const isLight = mode === 'light';
    if (isLight) {
      glassFaceMat.color.set('#ffffff');
      glassFaceMat.opacity = 0.14;
      glassEdgeMat.color.set('#9e8993');
      glassEdgeMat.emissive.set('#44162c');
      glassEdgeMat.emissiveIntensity = 0.25;
      glassEdgeMat.opacity = 0.72;
      backPlateMat.color.set('#2c2227');
      accentEdgeMat.color.set('#9e356b');
      accentEdgeMat.opacity = 0.9;
      subtleEdgeMat.color.set('#62565c');
      subtleEdgeMat.opacity = 0.52;
      backEdgeMat.color.set('#7a6a72');
      sheenMat.opacity = 0.28;
      glowMat.opacity = 0.3;
      rimLight.color.set('#9e356b');
      rimLight.intensity = 1.4;
      keyLight.intensity = 2.0;
    } else {
      glassFaceMat.color.set('#0f0b0d');
      glassFaceMat.opacity = 0.09;
      glassEdgeMat.color.set('#f0dce6');
      glassEdgeMat.emissive.set('#4a2939');
      glassEdgeMat.emissiveIntensity = 0.55;
      glassEdgeMat.opacity = 0.78;
      backPlateMat.color.set('#140f12');
      accentEdgeMat.color.set('#f2b5d4');
      accentEdgeMat.opacity = 0.96;
      subtleEdgeMat.color.set('#dfd0d8');
      subtleEdgeMat.opacity = 0.68;
      backEdgeMat.color.set('#9c8691');
      sheenMat.opacity = 0.24;
      glowMat.opacity = 0.8;
      rimLight.color.set('#f2b5d4');
      rimLight.intensity = 2.0;
      keyLight.intensity = 2.25;
    }
  };
  syncTheme(getTheme?.() || 'dark');

  let baseFanY = 0;
  const resize = () => {
    const w = canvas.parentElement?.clientWidth || window.innerWidth;
    const h = canvas.parentElement?.clientHeight || window.innerHeight;
    const aspect = w / Math.max(1, h);
    renderer.setSize(w, h, false);
    camera.aspect = aspect;
    camera.updateProjectionMatrix();

    // Place fan strictly in right half on desktop, or upper stage above text on mobile
    const halfSpanY = Math.tan(THREE.MathUtils.degToRad(camera.fov * 0.5)) * camera.position.z;
    const halfSpanX = halfSpanY * aspect;
    if (w < 860) {
      baseFanY = halfSpanY * 0.34;
      fanGroup.position.set(0, baseFanY, 0);
      fanGroup.scale.setScalar(Math.min(0.62, Math.max(0.46, (halfSpanX * 0.96) / 2.35)));
    } else {
      baseFanY = -0.04;
      const targetRightX = Math.min(2.65, halfSpanX * 0.56);
      const scale = Math.min(0.86, Math.max(0.66, (halfSpanX * 0.42) / 2.15));
      fanGroup.position.set(targetRightX, baseFanY, 0);
      fanGroup.scale.setScalar(scale);
    }
  };
  resize();

  let pointerX = 0;
  let pointerY = 0;
  const onPointerMove = (e) => {
    pointerX = (e.clientX / Math.max(1, window.innerWidth) - 0.5) * 2;
    pointerY = (e.clientY / Math.max(1, window.innerHeight) - 0.5) * 2;
  };
  window.addEventListener('pointermove', onPointerMove, { passive: true });
  window.addEventListener('resize', resize);

  // Lifecycle & off-screen pause (IntersectionObserver + visibilitychange)
  let inView = true;
  let pageVisible = !document.hidden;
  let disposed = false;
  let rafId = 0;
  let timerId = 0;
  let running = false;
  let lastT = performance.now();
  let elapsed = 0;

  // Frame telemetry accessible via data-fps for verification (no visible UI)
  let fpsFrames = 0;
  let fpsStart = performance.now();

  const renderFrame = (dt) => {
    elapsed += dt;
    const scrollP = Math.min(1, window.scrollY / Math.max(1, window.innerHeight));
    const isDesktop = window.innerWidth >= 860;

    // Gentle fan-wide breathing & pointer tilt
    const targetRotY = (isDesktop ? -0.22 : -0.1) + pointerX * 0.16 + scrollP * 0.18;
    const targetRotX = 0.04 + pointerY * 0.09 + Math.sin(elapsed * 0.42) * 0.025;
    fanGroup.rotation.y = THREE.MathUtils.damp(fanGroup.rotation.y, targetRotY, 4.5, dt);
    fanGroup.rotation.x = THREE.MathUtils.damp(fanGroup.rotation.x, targetRotX, 4.5, dt);
    fanGroup.position.y = baseFanY + Math.sin(elapsed * 0.55) * 0.05 - scrollP * 0.38;

    // Per-card subtle fan expansion on scroll + float offset
    const spread = 1 + scrollP * 0.24;
    for (let i = 0; i < cards.length; i += 1) {
      const c = cards[i];
      const { def, group, phase } = c;
      _targetPos.x = def.x * spread;
      _targetPos.y = def.y + Math.sin(elapsed * 0.72 + phase) * 0.032;
      _targetPos.z = def.z + (def.featured ? scrollP * 0.25 : 0);

      group.position.x = THREE.MathUtils.damp(group.position.x, _targetPos.x, 5.0, dt);
      group.position.y = THREE.MathUtils.damp(group.position.y, _targetPos.y, 5.0, dt);
      group.position.z = THREE.MathUtils.damp(group.position.z, _targetPos.z, 5.0, dt);
      group.rotation.y = THREE.MathUtils.damp(
        group.rotation.y,
        def.rotY * (1 + scrollP * 0.18) + pointerX * 0.05 * (i - 2),
        4.0,
        dt,
      );
    }

    renderer.render(scene, camera);

    fpsFrames += 1;
    const now = performance.now();
    if (now - fpsStart >= 1000) {
      canvas.setAttribute('data-hero-fps', String(Math.round((fpsFrames * 1000) / (now - fpsStart))));
      fpsFrames = 0;
      fpsStart = now;
    }
  };

  const scheduleNext = () => {
    if (disposed || !inView || !pageVisible) {
      running = false;
      return;
    }
    const gl = renderer.getContext();
    if (isSoftwareGl && typeof gl.fenceSync === 'function') {
      const sync = gl.fenceSync(gl.SYNC_GPU_COMMANDS_COMPLETE, 0);
      gl.flush();
      const poll = () => {
        if (disposed || !inView || !pageVisible) {
          gl.deleteSync(sync);
          running = false;
          return;
        }
        const status = gl.clientWaitSync(sync, 0, 0);
        if (status === gl.ALREADY_SIGNALED || status === gl.CONDITION_SATISFIED || status === gl.WAIT_FAILED) {
          gl.deleteSync(sync);
          timerId = window.setTimeout(tick, 80);
        } else {
          timerId = window.setTimeout(poll, 24);
        }
      };
      timerId = window.setTimeout(poll, 24);
    } else {
      rafId = requestAnimationFrame(tick);
    }
  };

  function tick() {
    if (disposed || !inView || !pageVisible) {
      running = false;
      return;
    }
    const now = performance.now();
    const dt = Math.min(0.05, Math.max(0.001, (now - lastT) / 1000));
    lastT = now;
    renderFrame(dt);
    scheduleNext();
  }

  const startLoop = () => {
    if (disposed || running || !inView || !pageVisible) return;
    running = true;
    lastT = performance.now();
    fpsFrames = 0;
    fpsStart = lastT;
    canvas.setAttribute('data-hero-state', 'ready');
    tick();
  };

  const stopLoop = () => {
    running = false;
    if (rafId) cancelAnimationFrame(rafId);
    if (timerId) clearTimeout(timerId);
    rafId = 0;
    timerId = 0;
    if (!disposed) {
      canvas.setAttribute('data-hero-state', 'paused');
    }
  };

  const observer = new IntersectionObserver(
    (entries) => {
      const entry = entries[0];
      inView = Boolean(entry?.isIntersecting);
      if (inView && pageVisible) {
        startLoop();
      } else {
        stopLoop();
      }
    },
    { threshold: 0.01 },
  );
  observer.observe(heroSection);

  const onVisChange = () => {
    pageVisible = !document.hidden;
    if (pageVisible && inView) startLoop();
    else stopLoop();
  };
  document.addEventListener('visibilitychange', onVisChange);

  onThemeHook?.((next) => {
    syncTheme(next);
    if (inView && pageVisible) renderFrame(0.001);
  });

  // Render initial frame right away, then swap in WebP textures as they load
  canvas.setAttribute('data-hero-cards', String(CARD_DEFS.length));
  if (!isSoftwareGl) renderer.compile(scene, camera);
  renderFrame(0.016);
  startLoop();

  // Fetch all 5 compressed textures in parallel
  const results = await Promise.allSettled(CARD_DEFS.map((d) => loadTex(d.src)));
  if (disposed) return null;

  let loadedCount = 0;
  results.forEach((res, idx) => {
    if (res.status === 'fulfilled') {
      const mat = artMaterials[idx];
      mat.map = res.value;
      mat.color.set('#ffffff');
      mat.roughness = 0.28;
      mat.metalness = 0.04;
      mat.needsUpdate = true;
      loadedCount += 1;
    }
  });
  canvas.setAttribute('data-hero-textures-loaded', String(loadedCount));
  if (inView && pageVisible) renderFrame(0.001);

  const dispose = () => {
    if (disposed) return;
    disposed = true;
    stopLoop();
    observer.disconnect();
    document.removeEventListener('visibilitychange', onVisChange);
    window.removeEventListener('pointermove', onPointerMove);
    window.removeEventListener('resize', resize);
    loadedTextures.forEach((t) => t.dispose());
    sheenTex.dispose();
    glowTex.dispose();
    envTex.dispose();
    slabGeo.dispose();
    artGeo.dispose();
    sheenGeo.dispose();
    frontEdgeGeo.dispose();
    backEdgeGeo.dispose();
    glowPlane.geometry.dispose();
    glassFaceMat.dispose();
    glassEdgeMat.dispose();
    backPlateMat.dispose();
    sheenMat.dispose();
    accentEdgeMat.dispose();
    subtleEdgeMat.dispose();
    backEdgeMat.dispose();
    glowMat.dispose();
    artMaterials.forEach((m) => m.dispose());
    renderer.dispose();
  };

  window.addEventListener('beforeunload', dispose, { once: true });
  return { dispose, syncTheme };
}
