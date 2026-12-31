import {
  clamp,
  drawPixelContourRing,
  easeOutCubic,
  PIXEL_STEP,
  snapPixel,
} from '../motion/pixel-contour';

const GRID_STEP = 12;
const CROSS_STEP = 96;
const TRAIL_LEN = 15;
const RIBBON_COUNT = 92;
const RIPPLE_LIFE = 1.45;
const BUCKETS = 4;
const BUCKET_ALPHAS = [0.085, 0.16, 0.27, 0.42] as const;
const BASE_VX = Math.cos(-0.244);
const BASE_VY = Math.sin(-0.244);

export interface OceanObstacles {
  welcome?: HTMLElement | null | undefined;
  composer?: HTMLElement | null | undefined;
}

export interface OceanScene {
  /** Fits the canvas to its box, re-bakes the static lattice, and re-measures obstacles. */
  resize(): void;
  /** Re-measures DOM obstacles so wind streams part smoothly around title and composer. */
  measureObstacles(): void;
  /** Advances physics by `dt` seconds (0 for a static frame) and renders crisp pixel blocks. */
  frame(dt: number): void;
  pointer(at: { x: number; y: number } | undefined): void;
  /** Creates a pixel-stepped contour ripple and radial impulse at `at`. */
  poke(
    at: { x: number; y: number },
    options?: { maxR?: number; alpha?: number; strength?: number },
  ): void;
  /** Transfers splash-exit momentum outward from `at` (viewport coords) into the wind field. */
  triggerEntranceGust(at?: { x: number; y: number }): void;
}

interface Ribbon {
  xs: Float32Array;
  ys: Float32Array;
  head: number;
  filled: number;
  age: number;
  life: number;
  speed: number;
  tone: number;
  spark: boolean;
  glyphKind: 0 | 1 | 2;
}

interface Ripple {
  x: number;
  y: number;
  age: number;
  seed: number;
  maxR: number;
  alpha: number;
  strength: number;
}

interface Box {
  cx: number;
  cy: number;
  rx: number;
  ry: number;
}

/**
 * Standard-density pixel wind field behind the empty conversation. Physics runs continuously at
 * display refresh while all ink strokes quantize onto a 4px lattice drawn with batched `fillRect`
 * calls and zero `fillText` overhead.
 */
export function createOcean(
  canvas: HTMLCanvasElement,
  obstacles: OceanObstacles = {},
  random = Math.random,
): OceanScene | undefined {
  const context = canvas.getContext('2d');
  if (!context) return undefined;
  const ctx = context;

  const gridCanvas = document.createElement('canvas');
  const gridCtx = gridCanvas.getContext('2d');

  let w = 1;
  let h = 1;
  let dpr = 1;
  let simTime = 0;

  const welcomeBox: Box = { cx: 0, cy: 0, rx: 160, ry: 72 };
  const composerBox: Box = { cx: 0, cy: 0, rx: 390, ry: 82 };
  const pointer = { active: false, x: 0, y: 0, tx: 0, ty: 0, vx: 0, vy: 0 };
  const gust = { active: false, x: 0, y: 0, age: 0, life: 1.05 };
  const ripples: Ripple[] = [];
  const ribbons: Ribbon[] = [];
  const heads: number[] = [];
  const microGlyphs: number[] = [];

  function resetRibbon(r: Ribbon, randomizePos: boolean) {
    let sx: number;
    let sy: number;
    if (randomizePos) {
      sx = random() * (w + 120) - 60;
      sy = random() * (h + 80) - 40;
    } else if (random() < 0.78) {
      sx = -20 - random() * 90;
      sy = random() * (h + 120) - 20;
    } else {
      sx = random() * w * 0.78;
      sy = h + 20 + random() * 60;
    }
    r.xs.fill(sx);
    r.ys.fill(sy);
    r.head = 0;
    r.filled = 1;
    r.age = randomizePos ? random() * r.life * 0.85 : 0;
    r.life = 4.2 + random() * 5.0;
    r.speed = 50 + random() * 48;
  }

  function drawGridOn(target: CanvasRenderingContext2D) {
    target.strokeStyle = 'rgba(28, 28, 27, 0.036)';
    target.lineWidth = 1;
    target.beginPath();
    for (let x = 0.5; x < w; x += GRID_STEP) {
      target.moveTo(x, 0);
      target.lineTo(x, h);
    }
    for (let y = 0.5; y < h; y += GRID_STEP) {
      target.moveTo(0, y);
      target.lineTo(w, y);
    }
    target.stroke();

    target.fillStyle = 'rgba(28, 28, 27, 0.14)';
    for (let x = CROSS_STEP; x < w; x += CROSS_STEP) {
      for (let y = CROSS_STEP; y < h; y += CROSS_STEP) {
        target.fillRect(x - 1, y, 3, 1);
        target.fillRect(x, y - 1, 1, 3);
      }
    }
  }

  function bakeGrid() {
    if (!gridCtx) return;
    gridCanvas.width = Math.round(w * dpr);
    gridCanvas.height = Math.round(h * dpr);
    gridCtx.setTransform(dpr, 0, 0, dpr, 0, 0);
    gridCtx.clearRect(0, 0, w, h);
    drawGridOn(gridCtx);
  }

  function paintGrid() {
    if (gridCtx && typeof ctx.drawImage === 'function') {
      ctx.drawImage(gridCanvas, 0, 0, w, h);
    } else {
      drawGridOn(ctx);
    }
  }

  function measureRect(
    el: HTMLElement | null | undefined,
    target: Box,
    padX: number,
    padY: number,
  ) {
    if (!el) return;
    const cRect = canvas.getBoundingClientRect();
    const oRect = el.getBoundingClientRect();
    if (oRect.width <= 0 || oRect.height <= 0) return;
    target.cx = oRect.left - cRect.left + oRect.width * 0.5;
    target.cy = oRect.top - cRect.top + oRect.height * 0.5;
    target.rx = oRect.width * 0.5 + padX;
    target.ry = oRect.height * 0.5 + padY;
  }

  function measureObstacles() {
    measureRect(obstacles.welcome, welcomeBox, 28, 22);
    measureRect(obstacles.composer, composerBox, 32, 30);
  }

  function applyBoxDeflect(x: number, y: number, box: Box, strength: number) {
    if (box.rx <= 0 || box.ry <= 0) return null;
    const idx = (x - box.cx) / box.rx;
    const idy = (y - box.cy) / box.ry;
    const d2 = idx * idx + idy * idy;
    if (d2 < 2.25 && d2 > 0.001) {
      const d = Math.sqrt(d2);
      const falloff = Math.exp(-(d - 0.72) * (d - 0.72) * 2.2);
      const push = falloff * (d < 1.0 ? strength : strength * 0.45);
      return { x: (idx / d) * push * 0.65, y: (idy / d) * push * 1.45 };
    }
    return null;
  }

  function sampleVelocity(x: number, y: number, t: number) {
    const p1 = x * 0.0038 + y * 0.0019 - t * 0.24;
    const p2 = -x * 0.0026 + y * 0.0061 + t * 0.19;
    const p3 = (x - y) * 0.0029 + t * 0.14;

    let vx = BASE_VX + 0.17 * Math.cos(p1) + 0.42 * Math.cos(p2) - 0.22 * Math.sin(p3);
    let vy = BASE_VY - 0.34 * Math.cos(p1) + 0.18 * Math.cos(p2) - 0.22 * Math.sin(p3);

    const dw = applyBoxDeflect(x, y, welcomeBox, 1.85);
    if (dw) {
      vx += dw.x;
      vy += dw.y;
    }
    const dc = applyBoxDeflect(x, y, composerBox, 2.35);
    if (dc) {
      vx += dc.x;
      vy += dc.y;
    }

    if (gust.active) {
      const p = gust.age / gust.life;
      const dx = x - gust.x;
      const dy = y - gust.y;
      const dist = Math.hypot(dx, dy) || 1;
      const front = 36 + easeOutCubic(p) * Math.max(w, h) * 0.6;
      const band = dist - front;
      if (Math.abs(band) < 110) {
        const force = Math.exp(-(band * band) / 3800) * (1 - p) * 2.5;
        vx += (dx / dist) * force;
        vy += (dy / dist) * force;
      }
    }

    if (pointer.active) {
      const dx = x - pointer.x;
      const dy = y - pointer.y;
      const dist2 = dx * dx + dy * dy;
      if (dist2 < 24000 && dist2 > 4) {
        const dist = Math.sqrt(dist2);
        const infl = Math.pow(1 - dist / 155, 2);
        const inv = 1 / dist;
        vx += (dx * inv * 0.95 - dy * inv * 0.32) * infl * 1.55 + pointer.vx * infl * 0.008;
        vy += (dy * inv * 0.95 + dx * inv * 0.32) * infl * 1.55 + pointer.vy * infl * 0.008;
      }
    }

    for (let i = 0; i < ripples.length; i++) {
      const rp = ripples[i]!;
      const p = rp.age / RIPPLE_LIFE;
      const frontR = 16 + p * rp.maxR;
      const dx = x - rp.x;
      const dy = (y - rp.y) / 0.72;
      const dist = Math.hypot(dx, dy);
      const band = dist - frontR;
      if (Math.abs(band) < 42 && dist > 1) {
        const wave = Math.exp(-(band * band) / 520) * (1 - p) * rp.strength;
        vx += (dx / dist) * wave;
        vy += ((y - rp.y) / dist) * wave * 0.72;
      }
    }

    const mag = Math.hypot(vx, vy) || 1;
    const targetMag = Math.min(2.3, Math.max(0.65, mag));
    return { x: (vx / mag) * targetMag, y: (vy / mag) * targetMag };
  }

  function updatePhysics(dt: number, advanceAge: boolean) {
    if (pointer.active) {
      const k = Math.min(1, dt * 18);
      const nvx = (pointer.tx - pointer.x) / Math.max(0.008, dt);
      const nvy = (pointer.ty - pointer.y) / Math.max(0.008, dt);
      pointer.vx += (nvx - pointer.vx) * k;
      pointer.vy += (nvy - pointer.vy) * k;
      pointer.x += (pointer.tx - pointer.x) * k;
      pointer.y += (pointer.ty - pointer.y) * k;
    }

    if (advanceAge) {
      if (gust.active) {
        gust.age += dt;
        if (gust.age >= gust.life) gust.active = false;
      }
      for (let i = ripples.length - 1; i >= 0; i--) {
        ripples[i]!.age += dt;
        if (ripples[i]!.age >= RIPPLE_LIFE) ripples.splice(i, 1);
      }
    }

    for (let i = 0; i < ribbons.length; i++) {
      const r = ribbons[i]!;
      const px = r.xs[r.head]!;
      const py = r.ys[r.head]!;
      const vel = sampleVelocity(px, py, simTime);
      const nx = px + vel.x * r.speed * dt;
      const ny = py + vel.y * r.speed * dt;

      r.head = (r.head + 1) % TRAIL_LEN;
      r.xs[r.head] = nx;
      r.ys[r.head] = ny;
      if (r.filled < TRAIL_LEN) r.filled++;

      if (advanceAge) {
        r.age += dt;
        if (r.age >= r.life || nx > w + 120 || nx < -140 || ny < -120 || ny > h + 120) {
          resetRibbon(r, false);
        }
      }
    }
    simTime += dt;
  }

  const scene: OceanScene = {
    resize() {
      const box = canvas.getBoundingClientRect();
      dpr = Math.min(2, window.devicePixelRatio || 1);
      w = Math.max(1, box.width);
      h = Math.max(1, box.height);
      canvas.width = Math.round(w * dpr);
      canvas.height = Math.round(h * dpr);
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      bakeGrid();
      measureObstacles();

      if (ribbons.length === 0) {
        for (let i = 0; i < RIBBON_COUNT; i++) {
          const r: Ribbon = {
            xs: new Float32Array(TRAIL_LEN),
            ys: new Float32Array(TRAIL_LEN),
            head: 0,
            filled: 1,
            age: 0,
            life: 4.5 + random() * 5.0,
            speed: 52 + random() * 44,
            tone: Math.floor(random() * BUCKETS),
            spark: i % 4 === 0,
            glyphKind: i % 11 === 0 ? 1 : i % 17 === 0 ? 2 : 0,
          };
          resetRibbon(r, true);
          ribbons.push(r);
        }
        // Pre-warm trails so frame 0 immediately displays flowing currents.
        for (let step = 0; step < TRAIL_LEN - 2; step++) updatePhysics(0.032, false);
      }
    },

    measureObstacles,

    frame(dt: number) {
      if (dt > 0) updatePhysics(dt, true);

      ctx.clearRect(0, 0, w, h);
      paintGrid();

      heads.length = 0;
      microGlyphs.length = 0;

      for (let bucket = 0; bucket < BUCKETS; bucket++) {
        const bucketAlpha = BUCKET_ALPHAS[bucket]!;
        ctx.fillStyle = `rgba(28, 28, 27, ${bucketAlpha.toFixed(3)})`;

        for (let i = 0; i < ribbons.length; i++) {
          const r = ribbons[i]!;
          if (r.tone !== bucket || r.filled < 2) continue;
          const lifeFade = Math.sin(clamp(r.age / r.life) * Math.PI);
          if (lifeFade < 0.08) continue;

          const len = Math.max(2, Math.round(r.filled * (0.55 + 0.45 * lifeFade)));
          const startIdx = (r.head - len + 1 + TRAIL_LEN) % TRAIL_LEN;
          let prevQx = -9999;
          let prevQy = -9999;

          for (let k = 0; k < len; k++) {
            const idx = (startIdx + k) % TRAIL_LEN;
            const qx = snapPixel(r.xs[idx]!);
            const qy = snapPixel(r.ys[idx]!);
            const sz = k > len * 0.55 ? 3 : 2;
            if (qx !== prevQx || qy !== prevQy) {
              if (
                prevQx !== -9999 &&
                (Math.abs(qx - prevQx) > PIXEL_STEP || Math.abs(qy - prevQy) > PIXEL_STEP)
              ) {
                const mx = snapPixel((prevQx + qx) * 0.5);
                const my = snapPixel((prevQy + qy) * 0.5);
                ctx.fillRect(mx - 1, my - 1, 2, 2);
              }
              ctx.fillRect(qx - 1, qy - 1, sz, sz);
              prevQx = qx;
              prevQy = qy;
            }
          }

          const hx = snapPixel(r.xs[r.head]!);
          const hy = snapPixel(r.ys[r.head]!);
          heads.push(hx, hy, lifeFade * bucketAlpha, r.spark ? 1 : 0);
          if (r.glyphKind !== 0 && lifeFade > 0.3) {
            microGlyphs.push(hx, hy, r.glyphKind, lifeFade * bucketAlpha);
          }
        }
      }

      for (let i = 0; i < heads.length; i += 4) {
        const hx = heads[i]!;
        const hy = heads[i + 1]!;
        const a = Math.min(0.76, heads[i + 2]! * 1.45);
        ctx.fillStyle = `rgba(28, 28, 27, ${a.toFixed(3)})`;
        ctx.fillRect(hx - 2, hy - 2, 4, 4);
        if (heads[i + 3] === 1) ctx.fillRect(hx + 4, hy - 4, 2, 2);
      }

      for (let i = 0; i < microGlyphs.length; i += 4) {
        const gx = microGlyphs[i]!;
        const gy = microGlyphs[i + 1]!;
        const kind = microGlyphs[i + 2]!;
        const a = Math.min(0.55, microGlyphs[i + 3]! * 1.35);
        ctx.fillStyle = `rgba(28, 28, 27, ${a.toFixed(3)})`;
        if (kind === 1) {
          const ox = gx - 8;
          const oy = gy - 8;
          ctx.fillRect(ox - 1, oy, 3, 1);
          ctx.fillRect(ox, oy - 1, 1, 3);
        } else {
          const ox = gx - 10;
          const oy = gy + 6;
          ctx.fillRect(ox, oy, 5, 1);
          ctx.fillRect(ox, oy + 4, 5, 1);
          ctx.fillRect(ox, oy + 1, 1, 3);
          ctx.fillRect(ox + 4, oy + 1, 1, 3);
        }
      }

      for (let i = 0; i < ripples.length; i++) {
        const rp = ripples[i]!;
        const p = rp.age / RIPPLE_LIFE;
        const fade = Math.pow(1 - p, 1.45);
        for (let ring = 0; ring < 2; ring++) {
          const delayed = clamp((p - ring * 0.14) / (1 - ring * 0.14));
          if (delayed <= 0) continue;
          const baseR = 14 + easeOutCubic(delayed) * (rp.maxR - ring * 38);
          const alpha = fade * (ring === 0 ? rp.alpha : rp.alpha * 0.56);
          if (alpha < 0.015) continue;
          ctx.fillStyle = `rgba(28, 28, 27, ${Math.min(0.68, alpha).toFixed(3)})`;
          drawPixelContourRing(
            ctx,
            rp.x,
            rp.y,
            baseR,
            0.74,
            simTime + rp.seed + ring * 0.6,
            rp.seed + ring,
            ring === 0 ? 3 : 2,
            ring === 0 ? 9 : 11,
          );
        }
      }
    },

    pointer(at) {
      if (!at) {
        pointer.active = false;
        pointer.vx = 0;
        pointer.vy = 0;
        return;
      }
      if (!pointer.active) {
        pointer.x = at.x;
        pointer.y = at.y;
        pointer.vx = 0;
        pointer.vy = 0;
      }
      pointer.tx = at.x;
      pointer.ty = at.y;
      pointer.active = true;
    },

    poke(at, options) {
      ripples.push({
        x: at.x,
        y: at.y,
        age: 0,
        seed: random() * 10,
        maxR: options?.maxR ?? 152,
        alpha: options?.alpha ?? 0.36,
        strength: options?.strength ?? 2.1,
      });
      if (ripples.length > 8) ripples.shift();
    },

    triggerEntranceGust(at) {
      const rect = canvas.getBoundingClientRect();
      const lx = at ? at.x - rect.left : w * 0.5;
      const ly = at ? at.y - rect.top : h * 0.44;
      gust.active = true;
      gust.x = lx;
      gust.y = ly;
      gust.age = 0;
      scene.poke({ x: lx, y: ly }, { maxR: Math.min(w, h) * 0.54, alpha: 0.28, strength: 2.2 });
    },
  };

  scene.resize();
  return scene;
}
