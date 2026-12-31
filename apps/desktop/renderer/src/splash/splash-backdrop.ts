import {
  clamp,
  drawPixelContourRing,
  easeInOutCubic,
  easeOutCubic,
  lerp,
  snapPixel,
} from '../motion/pixel-contour';

const TAU = Math.PI * 2;
const GRID_STEP = 24;

interface ResonanceRing {
  age: number;
  life: number;
  minR: number;
  maxR: number;
  alpha: number;
  seed: number;
  block: number;
  step: number;
}

interface PixelMote {
  x: number;
  y: number;
  vx: number;
  vy: number;
  age: number;
  life: number;
  size: number;
}

export interface SplashBackdrop {
  resize(): void;
  frame(dt: number, t: number, leave: number, cx: number, cy: number): void;
  spawnClosureRings(): void;
  spawnBreathRing(nowT: number): void;
  spawnInkSealRing(): void;
  spawnMote(x: number, y: number): void;
  still(): void;
}

/**
 * Draws the subtle architectural grid, corner brackets, pixel-stepped contour rings, and ink motes
 * behind the wireframe splash emblem. Uses cached offscreen grid art and integer `fillRect` blocks
 * for sub-millisecond high-refresh frames.
 */
export function createSplashBackdrop(canvas: HTMLCanvasElement): SplashBackdrop | undefined {
  const context = canvas.getContext('2d');
  if (!context) return undefined;
  const ctx = context;

  const datumCanvas = document.createElement('canvas');
  const datumCtx = datumCanvas.getContext('2d');

  let w = 1;
  let h = 1;
  let dpr = 1;
  const rings: ResonanceRing[] = [];
  const motes: PixelMote[] = [];
  let lastBreathRingT = 0;

  function drawDatumOn(target: CanvasRenderingContext2D) {
    // Subtle 24px lattice harmonizes with the empty conversation's 12px grid and draws on frame 1.
    target.strokeStyle = 'rgba(28, 28, 27, 0.028)';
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

    const pad = Math.min(34, Math.max(18, Math.min(w, h) * 0.045));
    const arm = 16;
    target.strokeStyle = 'rgba(28, 28, 27, 0.16)';
    target.lineWidth = 1;
    target.beginPath();
    target.moveTo(pad, pad + arm);
    target.lineTo(pad, pad);
    target.lineTo(pad + arm, pad);
    target.moveTo(w - pad - arm, pad);
    target.lineTo(w - pad, pad);
    target.lineTo(w - pad, pad + arm);
    target.moveTo(pad, h - pad - arm);
    target.lineTo(pad, h - pad);
    target.lineTo(pad + arm, h - pad);
    target.moveTo(w - pad - arm, h - pad);
    target.lineTo(w - pad, h - pad);
    target.lineTo(w - pad, h - pad - arm);

    const cx = Math.round(w * 0.5) + 0.5;
    const cy = Math.round(h * 0.44) + 0.5;
    const span = Math.min(w, h) * 0.34;
    const tick = 10;
    target.moveTo(cx - span, cy);
    target.lineTo(cx - span + tick, cy);
    target.moveTo(cx + span - tick, cy);
    target.lineTo(cx + span, cy);
    target.moveTo(cx, cy - span * 0.72);
    target.lineTo(cx, cy - span * 0.72 + tick);
    target.moveTo(cx, cy + span * 0.72 - tick);
    target.lineTo(cx, cy + span * 0.72);
    target.stroke();
  }

  function bakeDatum() {
    if (!datumCtx) return;
    datumCanvas.width = Math.round(w * dpr);
    datumCanvas.height = Math.round(h * dpr);
    datumCtx.setTransform(dpr, 0, 0, dpr, 0, 0);
    datumCtx.clearRect(0, 0, w, h);
    drawDatumOn(datumCtx);
  }

  function paintDatum() {
    if (datumCtx && typeof ctx.drawImage === 'function') {
      ctx.drawImage(datumCanvas, 0, 0, w, h);
    } else {
      drawDatumOn(ctx);
    }
  }

  const backdrop: SplashBackdrop = {
    resize() {
      const box = canvas.getBoundingClientRect();
      dpr = Math.min(2, window.devicePixelRatio || 1);
      w = Math.max(1, box.width);
      h = Math.max(1, box.height);
      canvas.width = Math.round(w * dpr);
      canvas.height = Math.round(h * dpr);
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      bakeDatum();
    },

    spawnClosureRings() {
      for (let i = 0; i < 3; i++) {
        rings.push({
          age: -i * 0.14,
          life: 1.55,
          minR: Math.min(w, h) * 0.088,
          maxR: Math.min(w, h) * (0.34 + i * 0.095),
          alpha: 0.32 - i * 0.07,
          seed: 1.7 + i * 2.3,
          block: i === 2 ? 2 : 3,
          step: i === 2 ? 15 : 11,
        });
      }
    },

    spawnBreathRing(nowT: number) {
      if (nowT - lastBreathRingT < 2.5) return;
      lastBreathRingT = nowT;
      rings.push({
        age: 0,
        life: 2.3,
        minR: Math.min(w, h) * 0.115,
        maxR: Math.min(w, h) * 0.36,
        alpha: 0.16,
        seed: nowT * 0.9,
        block: 2,
        step: 16,
      });
    },

    spawnInkSealRing() {
      rings.push({
        age: 0,
        life: 1.05,
        minR: Math.min(w, h) * 0.095,
        maxR: Math.min(w, h) * 0.32,
        alpha: 0.24,
        seed: 4.1,
        block: 3,
        step: 12,
      });
    },

    spawnMote(x: number, y: number) {
      if (motes.length > 44) return;
      const ang = Math.random() * TAU;
      const spd = 10 + Math.random() * 22;
      motes.push({
        x,
        y,
        vx: Math.cos(ang) * spd,
        vy: Math.sin(ang) * spd - 6,
        age: 0,
        life: 0.52 + Math.random() * 0.45,
        size: Math.random() > 0.65 ? 3 : 2,
      });
    },

    frame(dt: number, t: number, leave: number, cx: number, cy: number) {
      ctx.clearRect(0, 0, w, h);
      const fadeOut = 1 - easeOutCubic(leave * 1.18);
      if (fadeOut <= 0.002) return;

      const datumIn = easeOutCubic(t / 0.28);
      const datumHold = t < 1.15 ? 1 : lerp(1, 0.42, clamp((t - 1.15) / 0.65));
      ctx.globalAlpha = datumIn * datumHold * fadeOut;
      paintDatum();

      // Pixel-dotted arc guide behind the icon while tracing.
      if (t < 1.05) {
        const p = clamp(t / 0.85);
        const r = Math.min(w, h) * 0.14;
        const dots = Math.floor(32 * easeInOutCubic(p));
        ctx.globalAlpha = Math.sin(p * Math.PI) * 0.15 * fadeOut;
        ctx.fillStyle = '#1c1c1b';
        for (let i = 0; i < dots; i++) {
          const ang = -Math.PI * 0.5 + (i / 32) * TAU;
          ctx.fillRect(
            snapPixel(cx + Math.cos(ang) * r) - 1,
            snapPixel(cy + Math.sin(ang) * r) - 1,
            2,
            2,
          );
        }
      }

      for (let i = rings.length - 1; i >= 0; i--) {
        const rg = rings[i]!;
        rg.age += dt;
        if (rg.age >= rg.life) {
          rings.splice(i, 1);
          continue;
        }
        if (rg.age < 0) continue;
        const p = rg.age / rg.life;
        const radBase = lerp(rg.minR, rg.maxR, easeOutCubic(p)) * (1 + leave * 0.18);
        const alpha = Math.sin(p * Math.PI) * rg.alpha * fadeOut;
        if (alpha < 0.01) continue;
        ctx.globalAlpha = alpha;
        ctx.fillStyle = '#1c1c1b';
        drawPixelContourRing(ctx, cx, cy, radBase, 0.78, t + rg.seed, rg.seed, rg.block, rg.step);
      }

      for (let i = motes.length - 1; i >= 0; i--) {
        const m = motes[i]!;
        m.age += dt;
        if (m.age >= m.life) {
          motes.splice(i, 1);
          continue;
        }
        m.x += m.vx * dt;
        m.y += m.vy * dt;
        m.vx *= 0.96;
        m.vy *= 0.96;
        const p = m.age / m.life;
        ctx.globalAlpha = (1 - p) * 0.45 * fadeOut;
        ctx.fillStyle = '#1c1c1b';
        ctx.fillRect(Math.round(m.x) - 1, Math.round(m.y) - 1, m.size, m.size);
      }

      ctx.globalAlpha = 1;
    },

    still() {
      ctx.clearRect(0, 0, w, h);
      ctx.globalAlpha = 0.7;
      paintDatum();
      ctx.globalAlpha = 0.16;
      ctx.fillStyle = '#1c1c1b';
      drawPixelContourRing(ctx, w * 0.5, h * 0.44, Math.min(w, h) * 0.24, 0.78, 1.76, 1.7, 2, 14);
      ctx.globalAlpha = 1;
    },
  };

  backdrop.resize();
  return backdrop;
}
