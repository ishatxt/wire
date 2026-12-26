/* ═══════════════════════════════════════════════════════════════
   wire — Flagship Showcase Choreography & Interactive Telemetry
   GSAP 3 + ScrollTrigger + Lenis (with graceful offline fallback)
   ═══════════════════════════════════════════════════════════════ */

(() => {
  "use strict";

  document.body.classList.remove("no-js");

  const prefersReduced =
    window.matchMedia &&
    window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  const hasGsap = typeof window.gsap !== "undefined";
  const hasST = typeof window.ScrollTrigger !== "undefined";
  const hasLenis = typeof window.Lenis !== "undefined";

  if (hasGsap && hasST) {
    window.gsap.registerPlugin(window.ScrollTrigger);
  }

  // Update footer year dynamically
  const yearEl = document.getElementById("yearNow");
  if (yearEl) yearEl.textContent = String(new Date().getFullYear());

  // ── 1. Lenis Smooth Scroll synced cleanly with GSAP ────────────
  let lenis = null;
  if (hasLenis && !prefersReduced) {
    lenis = new window.Lenis({
      duration: 1.08,
      easing: (t) => Math.min(1, 1.001 - Math.pow(2, -10 * t)),
      smoothWheel: true,
    });

    if (hasGsap && hasST) {
      lenis.on("scroll", window.ScrollTrigger.update);
      window.gsap.ticker.add((time) => {
        lenis.raf(time * 1000);
      });
      window.gsap.ticker.lagSmoothing(0);
    } else {
      const raf = (time) => {
        lenis.raf(time);
        requestAnimationFrame(raf);
      };
      requestAnimationFrame(raf);
    }
  }

  // Smooth anchor jumps across nav links
  document.querySelectorAll('a[href^="#"]').forEach((link) => {
    link.addEventListener("click", (e) => {
      const href = link.getAttribute("href");
      if (!href || href === "#") return;
      const target = document.querySelector(href);
      if (!target) return;
      e.preventDefault();

      // Optional tab jump helper (e.g. BUILD FROM SOURCE button)
      if (link.dataset.jumpTab) {
        activateDownloadTab(link.dataset.jumpTab);
      }

      closeMobileDrawer();
      if (lenis) {
        lenis.scrollTo(target, { offset: -54 });
      } else {
        target.scrollIntoView({ behavior: prefersReduced ? "auto" : "smooth" });
      }
    });
  });

  // ── 2. Mobile Nav Drawer ──────────────────────────────────────
  const burger = document.getElementById("navBurger");
  const drawer = document.getElementById("mobileDrawer");

  function closeMobileDrawer() {
    if (!burger || !drawer) return;
    burger.setAttribute("aria-expanded", "false");
    drawer.classList.remove("is-open");
    drawer.setAttribute("aria-hidden", "true");
  }

  if (burger && drawer) {
    burger.addEventListener("click", () => {
      const open = burger.getAttribute("aria-expanded") !== "true";
      burger.setAttribute("aria-expanded", String(open));
      drawer.classList.toggle("is-open", open);
      drawer.setAttribute("aria-hidden", String(!open));
    });
  }

  // ── 3. Top Scroll Progress Hairline ───────────────────────────
  const progressBar = document.getElementById("scrollProgress");
  if (progressBar) {
    if (hasGsap && hasST && !prefersReduced) {
      window.gsap.to(progressBar, {
        scaleX: 1,
        ease: "none",
        scrollTrigger: {
          trigger: document.documentElement,
          start: "top top",
          end: "bottom bottom",
          scrub: 0.15,
        },
      });
    } else {
      const updateBar = () => {
        const doc = document.documentElement;
        const max = Math.max(1, doc.scrollHeight - doc.clientHeight);
        progressBar.style.transform = `scaleX(${Math.min(1, Math.max(0, doc.scrollTop / max))})`;
      };
      window.addEventListener("scroll", updateBar, { passive: true });
      updateBar();
    }
  }

  // ── 4. Magnetic Buttons (gsap.quickTo) ────────────────────────
  if (hasGsap && !prefersReduced && window.matchMedia("(pointer: fine)").matches) {
    document.querySelectorAll("[data-magnetic]").forEach((el) => {
      const xTo = window.gsap.quickTo(el, "x", { duration: 0.35, ease: "power3.out" });
      const yTo = window.gsap.quickTo(el, "y", { duration: 0.35, ease: "power3.out" });
      el.addEventListener("pointermove", (e) => {
        const r = el.getBoundingClientRect();
        const relX = (e.clientX - (r.left + r.width / 2)) / (r.width / 2);
        const relY = (e.clientY - (r.top + r.height / 2)) / (r.height / 2);
        xTo(relX * 6);
        yTo(relY * 5);
      });
      el.addEventListener("pointerleave", () => {
        xTo(0);
        yTo(0);
      });
    });
  }

  // ── 5. Copy-to-Clipboard with Animated Feedback ───────────────
  function copyText(text, btn) {
    const done = () => {
      if (btn.classList.contains("copy-cmd-pill")) {
        const badge = btn.querySelector(".copy-badge");
        btn.classList.add("is-copied");
        if (badge) badge.textContent = "COPIED \u2713";
        window.setTimeout(() => {
          btn.classList.remove("is-copied");
          if (badge) badge.textContent = "COPY";
        }, 1600);
      } else {
        const orig = btn.textContent;
        btn.classList.add("is-copied");
        btn.textContent = "COPIED \u2713";
        window.setTimeout(() => {
          btn.classList.remove("is-copied");
          btn.textContent = orig;
        }, 1600);
      }
    };

    if (navigator.clipboard && navigator.clipboard.writeText) {
      navigator.clipboard.writeText(text).then(done).catch(() => fallbackCopy(text, done));
    } else {
      fallbackCopy(text, done);
    }
  }

  function fallbackCopy(text, cb) {
    const ta = document.createElement("textarea");
    ta.value = text;
    ta.style.position = "fixed";
    ta.style.opacity = "0";
    document.body.appendChild(ta);
    ta.select();
    try {
      document.execCommand("copy");
    } catch (_) {
      // Ignore clipboard failures in restricted sandboxes
    }
    document.body.removeChild(ta);
    cb();
  }

  document.querySelectorAll("[data-copy]").forEach((btn) => {
    btn.addEventListener("click", () => copyText(btn.dataset.copy, btn));
  });

  // ── 6. Hero Entrance Choreography ─────────────────────────────
  if (hasGsap && !prefersReduced) {
    const tl = window.gsap.timeline({ defaults: { ease: "power4.out" } });
    tl.from(".hero-title .line-inner", {
      clipPath: "inset(0 0 100% 0)",
      yPercent: 48,
      duration: 0.9,
      stagger: 0.09,
    })
      .from(".hero-sub", { opacity: 0, y: 18, duration: 0.6 }, "-=0.45")
      .from(".hero-cta-row > *", { opacity: 0, y: 14, duration: 0.5, stagger: 0.06 }, "-=0.35")
      .from(".spec-ticker .ticker-cell", { opacity: 0, y: 10, duration: 0.4, stagger: 0.05 }, "-=0.3")
      .from(".conduit-panel", { opacity: 0, y: 18, duration: 0.55 }, "-=0.25");
  }

  // ── 7. Interactive Hero Signal Conduit ────────────────────────
  const PRESETS = {
    run_shell: {
      nodeLabel: "WARM SHELL",
      latency: "3.1ms",
      req: JSON.stringify(
        {
          jsonrpc: "2.0",
          id: 42,
          method: "tools/call",
          params: {
            name: "run_shell",
            arguments: { command: "git status --short" },
          },
        },
        null,
        2
      ),
      res: JSON.stringify(
        {
          jsonrpc: "2.0",
          id: 42,
          result: {
            exit_code: 0,
            shell: "warm_pipe",
            latency_ms: 3.1,
            stdout: "M  crates/wire-daemon/src/admin.rs\n",
          },
        },
        null,
        2
      ),
    },
    search_files: {
      nodeLabel: "RIPGREP ENGINE",
      latency: "4.6ms",
      req: JSON.stringify(
        {
          jsonrpc: "2.0",
          id: 43,
          method: "tools/call",
          params: {
            name: "search_files",
            arguments: { query: "MetricsHistory", path: "crates/" },
          },
        },
        null,
        2
      ),
      res: JSON.stringify(
        {
          jsonrpc: "2.0",
          id: 43,
          result: {
            matches: 4,
            skipped_secrets: 2,
            latency_ms: 4.6,
            files: ["metrics.rs:24", "state.rs:22", "admin.rs:1"],
          },
        },
        null,
        2
      ),
    },
    edit_file: {
      nodeLabel: "ATOMIC + UNDO",
      latency: "2.4ms",
      req: JSON.stringify(
        {
          jsonrpc: "2.0",
          id: 44,
          method: "tools/call",
          params: {
            name: "edit_file",
            arguments: {
              path: "src/config.rs",
              old_str: "MAX_BODY = 4MB",
              new_str: "MAX_BODY = 16MB",
            },
          },
        },
        null,
        2
      ),
      res: JSON.stringify(
        {
          jsonrpc: "2.0",
          id: 44,
          result: {
            status: "applied",
            snapshot_id: "snap_019a",
            latency_ms: 2.4,
            diff: "- MAX_BODY = 4MB\n+ MAX_BODY = 16MB",
          },
        },
        null,
        2
      ),
    },
  };

  const conduitReq = document.getElementById("conduitReq");
  const conduitRes = document.getElementById("conduitRes");
  const conduitLat = document.getElementById("conduitLatency");
  const conduitRespLat = document.getElementById("conduitRespLat");
  const conduitTargetName = document.getElementById("conduitTargetName");
  const conduitPacket = document.getElementById("conduitPacket");
  const conduitFill = document.getElementById("conduitFill");
  const conduitNodes = Array.from(document.querySelectorAll(".c-node"));

  function runConduitPreset(key) {
    const p = PRESETS[key];
    if (!p) return;

    document.querySelectorAll(".preset-btn").forEach((b) => {
      b.classList.toggle("active", b.dataset.preset === key);
    });

    if (conduitReq) conduitReq.textContent = p.req;
    if (conduitRes) conduitRes.textContent = p.res;
    if (conduitTargetName) conduitTargetName.textContent = p.nodeLabel;
    if (conduitLat) conduitLat.textContent = p.latency;
    if (conduitRespLat) conduitRespLat.textContent = p.latency;

    if (!conduitPacket || !conduitFill || prefersReduced || !hasGsap) {
      if (conduitPacket) conduitPacket.style.left = "100%";
      if (conduitFill) conduitFill.style.transform = "scaleX(1)";
      conduitNodes.forEach((n) => n.classList.add("is-hit"));
      return;
    }

    conduitNodes.forEach((n, idx) => n.classList.toggle("is-hit", idx === 0));
    window.gsap.killTweensOf([conduitPacket, conduitFill]);

    const state = { pct: 0 };
    conduitPacket.style.left = "0%";
    conduitFill.style.transform = "scaleX(0)";

    window.gsap.to(state, {
      pct: 100,
      duration: 0.92,
      ease: "power2.inOut",
      onUpdate: () => {
        conduitPacket.style.left = `${state.pct.toFixed(2)}%`;
        conduitFill.style.transform = `scaleX(${(state.pct / 100).toFixed(4)})`;
        if (state.pct >= 32) conduitNodes[1].classList.add("is-hit");
        if (state.pct >= 65) conduitNodes[2].classList.add("is-hit");
        if (state.pct >= 96) conduitNodes[3].classList.add("is-hit");
      },
    });
  }

  document.querySelectorAll(".preset-btn").forEach((btn) => {
    btn.addEventListener("click", () => runConduitPreset(btn.dataset.preset));
  });

  runConduitPreset("run_shell");

  // ── 8. Pinned Scroll-Story (4 Chapters) ───────────────────────
  const chapterCopies = Array.from(document.querySelectorAll(".chapter-copy"));
  const stagePanels = Array.from(document.querySelectorAll(".stage-panel"));
  const chapterDots = Array.from(document.querySelectorAll(".ch-dot"));
  const chapterCounter = document.getElementById("chapterCounter");
  const chapterRailFill = document.getElementById("chapterRailFill");
  let activeChapter = -1;

  function setChapter(idx) {
    const clamped = Math.max(0, Math.min(3, idx));
    if (clamped === activeChapter) return;
    activeChapter = clamped;

    chapterCopies.forEach((el, i) => el.classList.toggle("is-active", i === clamped));
    stagePanels.forEach((el, i) => el.classList.toggle("is-active", i === clamped));
    chapterDots.forEach((el, i) => el.classList.toggle("is-active", i === clamped));

    if (chapterCounter) {
      chapterCounter.innerHTML = `0${clamped + 1} <span class="ch-slash">/</span> 04`;
    }
    if (chapterRailFill) {
      chapterRailFill.style.transform = `scaleX(${(clamped + 1) / 4})`;
    }
  }

  setChapter(0);

  chapterDots.forEach((btn) => {
    btn.addEventListener("click", () => {
      const idx = Number(btn.dataset.chJump || 0);
      setChapter(idx);
    });
  });

  const storyPinWrap = document.getElementById("storyPinWrap");
  if (hasGsap && hasST && !prefersReduced && storyPinWrap) {
    const mm = window.gsap.matchMedia();
    mm.add("(min-width: 1081px)", () => {
      const st = window.ScrollTrigger.create({
        trigger: storyPinWrap,
        start: "top top+=56",
        end: "+=260%",
        pin: true,
        scrub: 0.35,
        anticipatePin: 1,
        onUpdate: (self) => {
          const idx = Math.min(3, Math.floor(self.progress * 3.999));
          setChapter(idx);
        },
      });
      return () => st.kill();
    });
  }

  // Interactive Stage 1: Simulate ../.env Attack
  const simAttackBtn = document.getElementById("simAttackBtn");
  const attackPrompt = document.getElementById("attackPrompt");
  const attackVerdict = document.getElementById("attackVerdict");
  const jailStatusBadge = document.getElementById("jailStatusBadge");
  let attackAttempt = 0;

  const ATTACKS = [
    {
      cmd: 'mcp.call("read_file", { path: "../../etc/passwd" })',
      verdict: "[BLOCKED 403] Path escape rejected after fs::canonicalize() — outside jail root.",
    },
    {
      cmd: 'mcp.call("read_file", { path: "../.env.production" })',
      verdict: "[BLOCKED 403] Strict Secret Guard matched pattern '.env*' — zero bytes leaked.",
    },
    {
      cmd: 'mcp.call("read_file", { path: "keys/id_rsa" })',
      verdict: "[BLOCKED 403] Strict Secret Guard blocked private key path ('id_rsa').",
    },
  ];

  if (simAttackBtn) {
    simAttackBtn.addEventListener("click", () => {
      const probe = ATTACKS[attackAttempt % ATTACKS.length];
      attackAttempt += 1;
      if (attackPrompt) attackPrompt.textContent = probe.cmd;
      if (attackVerdict) {
        attackVerdict.className = "ac-line ac-blocked";
        attackVerdict.textContent = probe.verdict;
      }
      if (jailStatusBadge) {
        jailStatusBadge.textContent = "INTRUSION BLOCKED";
      }
      if (hasGsap && !prefersReduced) {
        window.gsap.fromTo(
          "#attackConsole",
          { x: -4 },
          { x: 0, duration: 0.35, ease: "elastic.out(1, 0.3)" }
        );
      }
    });
  }

  // Interactive Stage 3: Rollback Diff Toggle
  const rollbackToggleBtn = document.getElementById("rollbackToggleBtn");
  const diffOld = document.getElementById("diffLineOld");
  const diffNew = document.getElementById("diffLineNew");
  const undoBadge = document.getElementById("undoStateBadge");
  const undoFooter = document.getElementById("undoFooter");
  let isRolledBack = false;

  if (rollbackToggleBtn) {
    rollbackToggleBtn.addEventListener("click", () => {
      isRolledBack = !isRolledBack;
      const lbl = rollbackToggleBtn.querySelector(".btn-label");

      if (isRolledBack) {
        if (diffOld) diffOld.className = "diff-row is-restored-on";
        if (diffNew) diffNew.className = "diff-row is-reverted";
        if (undoBadge) undoBadge.textContent = "RESTORED OK";
        if (lbl) lbl.textContent = "RE-APPLY EDIT";
        if (undoFooter) {
          undoFooter.innerHTML =
            '<span>Status: <strong class="c-ok">Atomically restored snap_019a</strong></span><span class="c-dim">0.8ms write</span>';
        }
      } else {
        if (diffOld) diffOld.className = "diff-row is-del";
        if (diffNew) diffNew.className = "diff-row is-add";
        if (undoBadge) undoBadge.textContent = "SNAPSHOT READY";
        if (lbl) lbl.textContent = "ROLLBACK DIFF";
        if (undoFooter) {
          undoFooter.innerHTML =
            '<span>Status: <strong>Modified by edit_file</strong></span><span class="c-dim">Atomic restore ready</span>';
        }
      }
    });
  }

  // ── 9. Benchmark Bars & Tabular Counter Animations ────────────
  function animateBenchCard(card) {
    if (card.dataset.animated === "true") return;
    card.dataset.animated = "true";

    card.querySelectorAll(".b-fill").forEach((bar) => {
      const targetW = `${bar.dataset.width || 0}%`;
      if (hasGsap && !prefersReduced) {
        window.gsap.to(bar, {
          width: targetW,
          duration: 1.05,
          ease: "power3.out",
        });
      } else {
        bar.style.width = targetW;
      }
    });

    card.querySelectorAll(".b-num").forEach((numEl) => {
      const target = Number(numEl.dataset.count || 0);
      const decimals = Number(numEl.dataset.decimals || 0);
      const suffix = numEl.dataset.suffix || "";

      if (hasGsap && !prefersReduced) {
        const obj = { val: 0 };
        window.gsap.to(obj, {
          val: target,
          duration: 1.05,
          ease: "power3.out",
          onUpdate: () => {
            numEl.textContent = `${obj.val.toFixed(decimals)}${suffix}`;
          },
        });
      } else {
        numEl.textContent = `${target.toFixed(decimals)}${suffix}`;
      }
    });
  }

  const benchCards = document.querySelectorAll("[data-bench]");
  if (hasGsap && hasST && !prefersReduced) {
    benchCards.forEach((card) => {
      window.ScrollTrigger.create({
        trigger: card,
        start: "top 84%",
        once: true,
        onEnter: () => animateBenchCard(card),
      });
    });
  } else if ("IntersectionObserver" in window) {
    const io = new IntersectionObserver(
      (entries) => {
        entries.forEach((entry) => {
          if (entry.isIntersecting) {
            animateBenchCard(entry.target);
            io.unobserve(entry.target);
          }
        });
      },
      { threshold: 0.25 }
    );
    benchCards.forEach((c) => io.observe(c));
  } else {
    benchCards.forEach(animateBenchCard);
  }

  // ── 10. Download Center Tabs ──────────────────────────────────
  const dlTabs = Array.from(document.querySelectorAll(".dl-tab"));
  const dlPanels = Array.from(document.querySelectorAll(".dl-panel"));

  function activateDownloadTab(tabKey) {
    dlTabs.forEach((t) => {
      const active = t.dataset.tab === tabKey;
      t.classList.toggle("is-active", active);
      t.setAttribute("aria-selected", String(active));
    });
    dlPanels.forEach((p) => {
      p.classList.toggle("is-active", p.dataset.panel === tabKey);
    });
  }

  dlTabs.forEach((tab) => {
    tab.addEventListener("click", () => activateDownloadTab(tab.dataset.tab));
  });
})();
