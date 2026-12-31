import {
  clamp,
  easeInOutCubic,
  easeOutBackSoft,
  easeOutCubic,
  lerp,
} from '../motion/pixel-contour';
import { SPLASH_FILL_MS, SPLASH_INTRO_MS } from '../startup-splash';
import { createSplashBackdrop } from './splash-backdrop';

const INTRO_S = SPLASH_INTRO_MS / 1000;
const FALLBACK_PATH_LEN = 5400;
const OBSIDIAN_BASE = '#222220';
const INK_COLOR = '#161615';
const SWEEP_START_S = 0.88;
const SWEEP_DUR_S = 2.5;
const SWEEP_HALF_SPAN = 250;
const WAIT_SWEEP_PERIOD_S = 3.95;
const WAIT_SWEEP_OFFSET_S = 0.15;
const FILL_SWEEP_MS = 560;

export interface SplashStage {
  resize(): void;
  frame(t: number, dt: number, leave: number, fillMs?: number): void;
  still(): void;
}

function lerpHex(hexA: string, hexB: string, t: number): string {
  const k = clamp(t);
  const a = parseInt(hexA.slice(1), 16);
  const b = parseInt(hexB.slice(1), 16);
  const r = Math.round(lerp((a >> 16) & 255, (b >> 16) & 255, k));
  const g = Math.round(lerp((a >> 8) & 255, (b >> 8) & 255, k));
  const bl = Math.round(lerp(a & 255, b & 255, k));
  return `#${((1 << 24) | (r << 16) | (g << 8) | bl).toString(16).slice(1)}`;
}

/**
 * Coordinates the splash wireframe icon trace, scale-up, wide obsidian diagonal sheen sweep,
 * geometric `AURA` wordmark reveal, adaptive waiting loader, diagonal ink fill on ready, and
 * pixel backdrop canvas.
 */
export function createSplashStage(
  splash: HTMLElement,
  canvas: HTMLCanvasElement,
): SplashStage | undefined {
  const rawBackdrop = createSplashBackdrop(canvas);
  if (!rawBackdrop) return undefined;
  const backdrop = rawBackdrop;

  const lockup = splash.querySelector<HTMLElement>('#aura-splash-lockup');
  const iconWrap = splash.querySelector<HTMLElement>('#aura-splash-icon');
  const iconSvg = splash.querySelector<SVGSVGElement>('#aura-splash-icon-svg');
  const guide = splash.querySelector<SVGPathElement>('#aura-splash-guide');
  const auraFill = splash.querySelector<SVGPathElement>('#aura-splash-fill');
  const auraFillSheen = splash.querySelector<SVGPathElement>('#aura-splash-fill-sheen');
  const wireEcho = splash.querySelector<SVGPathElement>('#aura-splash-wire-echo');
  const wireGlint = splash.querySelector<SVGPathElement>('#aura-splash-wire-glint');
  const echo = splash.querySelector<SVGPathElement>('#aura-splash-echo');
  const outline = splash.querySelector<SVGPathElement>('#aura-splash-outline');
  const glint = splash.querySelector<SVGPathElement>('#aura-splash-glint');
  const specEdge = splash.querySelector<SVGPathElement>('#aura-splash-spec-edge');
  const nib = splash.querySelector<SVGGElement>('#aura-splash-nib');
  const diagSheenGrad = splash.querySelector<SVGLinearGradientElement>('#aura-splash-diag-sheen');
  const diagEdgeGrad = splash.querySelector<SVGLinearGradientElement>('#aura-splash-diag-edge');
  const inkDiagGrad = splash.querySelector<SVGLinearGradientElement>('#aura-splash-ink-diag');
  const inkFinishGrad = splash.querySelector<SVGLinearGradientElement>('#aura-splash-ink-finish');
  const loading = splash.querySelector<HTMLElement>('#aura-splash-loading');
  const chars = Array.from(splash.querySelectorAll<SVGGElement>('.splash-wm-char'));
  const blocks = Array.from(splash.querySelectorAll<HTMLElement>('.splash-px-blk'));

  const totalLen =
    outline && typeof outline.getTotalLength === 'function'
      ? outline.getTotalLength()
      : FALLBACK_PATH_LEN;

  if (outline) {
    outline.style.strokeDasharray = `${totalLen} ${totalLen}`;
    outline.style.strokeDashoffset = `${totalLen}`;
    outline.setAttribute('stroke', OBSIDIAN_BASE);
  }
  if (echo) {
    echo.style.strokeDasharray = `${totalLen} ${totalLen}`;
    echo.style.strokeDashoffset = `${totalLen}`;
  }

  let closureFired = false;
  let moteAccum = 0;
  let fillCaptured = false;
  let fillStartBreath = 1;
  let fillStartLoadingOp = 0;
  let fillStartGlintOp = 0;
  let fillStartOutlineSw = 13.5;
  let inkSealFired = false;

  function iconCenter() {
    const sRect = splash.getBoundingClientRect();
    const iRect = iconWrap?.getBoundingClientRect();
    if (iRect && iRect.width > 0 && iRect.height > 0) {
      return {
        x: iRect.left - sRect.left + iRect.width * 0.5,
        y: iRect.top - sRect.top + iRect.height * 0.5,
      };
    }
    const cRect = canvas.getBoundingClientRect();
    return { x: cRect.width * 0.5, y: cRect.height * 0.44 };
  }

  function applyWordmark(t: number) {
    for (let i = 0; i < chars.length; i++) {
      const start = 1.08 + i * 0.055;
      const e = easeOutCubic((t - start) / 0.42);
      const dx = (i - 1.5) * 4 * (1 - e);
      const dy = (1 - e) * 10;
      chars[i]!.style.opacity = e.toFixed(3);
      chars[i]!.style.transform = `translate3d(${dx.toFixed(2)}px, ${dy.toFixed(2)}px, 0)`;
    }
  }

  function updatePixelLoader(waitT: number) {
    const count = blocks.length;
    if (count === 0) return;
    const head = (waitT * 5.2) % count;
    for (let i = 0; i < count; i++) {
      let dist = Math.abs(i - head);
      dist = Math.min(dist, count - dist);
      const lit = Math.max(0, 1 - dist / 2.2);
      blocks[i]!.style.opacity = (0.14 + lit * 0.78).toFixed(2);
    }
  }

  function hideSheenLayers() {
    glint?.setAttribute('opacity', '0');
    wireGlint?.setAttribute('opacity', '0');
    specEdge?.setAttribute('opacity', '0');
  }

  function updateDiagonalSweep(t: number, waiting: boolean, leaving: boolean) {
    let sweepP = -1;
    let strength = 1;

    if (t > SWEEP_START_S && t < SWEEP_START_S + SWEEP_DUR_S) {
      sweepP = (t - SWEEP_START_S) / SWEEP_DUR_S;
      strength = 1;
    } else if (waiting) {
      const cycleT = (t - INTRO_S) % WAIT_SWEEP_PERIOD_S;
      if (cycleT > WAIT_SWEEP_OFFSET_S && cycleT < WAIT_SWEEP_OFFSET_S + SWEEP_DUR_S) {
        sweepP = (cycleT - WAIT_SWEEP_OFFSET_S) / SWEEP_DUR_S;
        strength = 0.86;
      }
    }

    if (sweepP > 0 && sweepP < 1 && !leaving) {
      const eased = lerp(sweepP, easeInOutCubic(sweepP), 0.45);
      const center = lerp(-220, 1220, eased);
      const p1 = (center - SWEEP_HALF_SPAN).toFixed(1);
      const p2 = (center + SWEEP_HALF_SPAN).toFixed(1);
      diagSheenGrad?.setAttribute('x1', p1);
      diagSheenGrad?.setAttribute('y1', p1);
      diagSheenGrad?.setAttribute('x2', p2);
      diagSheenGrad?.setAttribute('y2', p2);
      diagEdgeGrad?.setAttribute('x1', p1);
      diagEdgeGrad?.setAttribute('y1', p1);
      diagEdgeGrad?.setAttribute('x2', p2);
      diagEdgeGrad?.setAttribute('y2', p2);

      const mainOp = Math.min(1, Math.sin(sweepP * Math.PI) * 1.15 * strength);
      glint?.setAttribute('opacity', mainOp.toFixed(3));
      wireGlint?.setAttribute('opacity', (mainOp * 0.45).toFixed(3));
      specEdge?.setAttribute('opacity', (mainOp * 0.92).toFixed(3));
    } else {
      hideSheenLayers();
    }
  }

  function updateInkFill(ms: number) {
    const pourP = clamp(ms / FILL_SWEEP_MS);
    const easedPour = lerp(pourP, easeInOutCubic(pourP), 0.55);
    const front = lerp(170, 930, easedPour);
    const hf = 75;
    const p1 = (front - hf).toFixed(1);
    const p2 = (front + hf).toFixed(1);
    inkDiagGrad?.setAttribute('x1', p1);
    inkDiagGrad?.setAttribute('y1', p1);
    inkDiagGrad?.setAttribute('x2', p2);
    inkDiagGrad?.setAttribute('y2', p2);

    auraFill?.setAttribute('fill', 'url(#aura-splash-ink-diag)');
    auraFill?.setAttribute('opacity', clamp(ms / 65).toFixed(3));

    wireEcho?.setAttribute('opacity', (0.16 * (1 - easedPour)).toFixed(3));
    outline?.setAttribute('stroke-width', lerp(fillStartOutlineSw, 8.5, easedPour).toFixed(2));
    outline?.setAttribute('stroke', lerpHex(OBSIDIAN_BASE, INK_COLOR, easedPour));

    const finP = clamp((ms - 360) / 400);
    if (finP > 0 && finP < 1) {
      const center = lerp(-120, 1120, easeInOutCubic(finP));
      const half = 135;
      const q1 = (center - half).toFixed(1);
      const q2 = (center + half).toFixed(1);
      inkFinishGrad?.setAttribute('x1', q1);
      inkFinishGrad?.setAttribute('y1', q1);
      inkFinishGrad?.setAttribute('x2', q2);
      inkFinishGrad?.setAttribute('y2', q2);
      auraFillSheen?.setAttribute('opacity', (Math.sin(finP * Math.PI) * 0.85).toFixed(3));
    } else {
      auraFillSheen?.setAttribute('opacity', '0');
    }

    if (pourP >= 0.82 && !inkSealFired) {
      inkSealFired = true;
      backdrop.spawnInkSealRing();
    }

    if (loading && fillStartLoadingOp > 0) {
      const hideLoad = easeOutCubic(ms / 220);
      loading.style.opacity = (fillStartLoadingOp * (1 - hideLoad)).toFixed(3);
      loading.style.transform = `translate3d(0, ${(hideLoad * 6).toFixed(2)}px, 0)`;
    }

    const glintLeft = fillStartGlintOp * (1 - clamp(ms / 150));
    glint?.setAttribute('opacity', glintLeft.toFixed(3));
    wireGlint?.setAttribute('opacity', (glintLeft * 0.45).toFixed(3));
    specEdge?.setAttribute('opacity', (glintLeft * 0.92).toFixed(3));
  }

  function lockFilledInk() {
    auraFill?.setAttribute('fill', INK_COLOR);
    auraFill?.setAttribute('opacity', '1');
    auraFillSheen?.setAttribute('opacity', '0');
    hideSheenLayers();
    wireEcho?.setAttribute('opacity', '0');
    outline?.setAttribute('stroke-width', '8.5');
    outline?.setAttribute('stroke', INK_COLOR);
    if (loading) loading.style.opacity = '0';
  }

  return {
    resize() {
      backdrop.resize();
    },

    frame(t: number, dt: number, leave: number, fillMs?: number) {
      const leaving = leave > 0;
      const filling = fillMs !== undefined && !leaving;
      const ready = splash.dataset.ready === 'true';

      if (fillMs !== undefined && !fillCaptured) {
        fillCaptured = true;
        fillStartBreath = t > INTRO_S ? 1 + Math.sin((t - INTRO_S) * 2.1) * 0.011 : 1;
        fillStartLoadingOp = parseFloat(loading?.style.opacity || '0') || 0;
        fillStartGlintOp = parseFloat(glint?.getAttribute('opacity') || '0') || 0;
        fillStartOutlineSw = parseFloat(outline?.getAttribute('stroke-width') || '13.5') || 13.5;
      }

      // Contour line-draw settles immediately once filling or leaving begins.
      const drawP = filling || leaving ? 1 : easeInOutCubic(t / 0.88);
      const drawnLen = drawP * totalLen;
      if (outline) {
        outline.style.opacity = '1';
        outline.style.strokeDashoffset = (totalLen - drawnLen).toFixed(2);
      }

      if (guide) {
        const guideIn = easeOutCubic(t / 0.22);
        const guideOut = 1 - clamp((t - 0.62) / 0.28);
        guide.setAttribute(
          'opacity',
          filling || leaving ? '0' : (0.095 * guideIn * guideOut).toFixed(3),
        );
      }

      if (echo) {
        const echoP = easeInOutCubic((t - 0.05) / 0.88);
        echo.style.strokeDashoffset = (totalLen - echoP * totalLen).toFixed(2);
        const echoAlpha =
          !filling && !leaving && t < 0.88 ? Math.sin(clamp(t / 0.88) * Math.PI) * 0.28 : 0;
        echo.setAttribute('opacity', echoAlpha.toFixed(3));
      }

      if (nib) {
        if (
          t < 0.89 &&
          !filling &&
          !leaving &&
          outline &&
          typeof outline.getPointAtLength === 'function'
        ) {
          const pt = outline.getPointAtLength(drawnLen);
          nib.setAttribute('transform', `translate(${pt.x.toFixed(1)} ${pt.y.toFixed(1)})`);
          const nibFade = clamp(t / 0.1) * (1 - clamp((t - 0.78) / 0.11));
          nib.setAttribute('opacity', nibFade.toFixed(3));

          moteAccum += dt;
          if (moteAccum >= 0.036 && drawP > 0.03 && drawP < 0.96 && iconSvg) {
            moteAccum = 0;
            const svgRect = iconSvg.getBoundingClientRect();
            const splashRect = splash.getBoundingClientRect();
            if (svgRect.width > 0 && svgRect.height > 0) {
              const mx = svgRect.left - splashRect.left + (pt.x / 1000) * svgRect.width;
              const my = svgRect.top - splashRect.top + (pt.y / 1000) * svgRect.height;
              backdrop.spawnMote(mx, my);
            }
          }
        } else {
          nib.setAttribute('opacity', '0');
        }
      }

      if (t >= 0.85 && !closureFired) {
        closureFired = true;
        backdrop.spawnClosureRings();
      }

      const scaleP = clamp((t - 0.82) / 0.56);
      const baseScale = t < 0.82 ? 0.76 : lerp(0.76, 1.0, easeOutBackSoft(scaleP));
      const baseY = t < 0.82 ? 14 : lerp(14, -10, easeOutCubic(scaleP));
      let breath = 1;
      if (filling && fillMs < SPLASH_FILL_MS) {
        const bBlend = easeOutCubic(fillMs / 240);
        const curBreath = lerp(fillStartBreath, 1, bBlend);
        const sealPulse =
          Math.sin(clamp((fillMs / SPLASH_FILL_MS - 0.52) / 0.48) * Math.PI) * 0.022;
        breath = curBreath * (1 + sealPulse);
      } else if (!filling && !leaving && t > INTRO_S) {
        breath = 1 + Math.sin((t - INTRO_S) * 2.1) * 0.011;
      }
      if (iconWrap) {
        iconWrap.style.transform = `translate3d(0, ${baseY.toFixed(2)}px, 0) scale(${(baseScale * breath).toFixed(4)})`;
      }

      if (!filling && !leaving) {
        if (outline) {
          const sw = lerp(17, 13.5, easeOutCubic((t - 0.84) / 0.34));
          outline.setAttribute('stroke-width', sw.toFixed(2));
        }
        if (wireEcho) {
          wireEcho.setAttribute('opacity', (0.16 * easeOutCubic((t - 0.86) / 0.42)).toFixed(3));
        }
      }

      applyWordmark(t);

      const waiting = t >= INTRO_S && !filling && !leaving && !ready;
      if (fillMs !== undefined) {
        if (leaving || fillMs >= SPLASH_FILL_MS) {
          lockFilledInk();
        } else {
          updateInkFill(fillMs);
        }
      } else {
        updateDiagonalSweep(t, waiting, leaving);
      }

      if (loading) {
        if (waiting) {
          const waitT = t - INTRO_S;
          const waitFade = easeOutCubic(waitT / 0.36);
          loading.classList.add('is-waiting');
          loading.style.opacity = waitFade.toFixed(3);
          loading.style.transform = `translate3d(0, ${((1 - waitFade) * 8).toFixed(2)}px, 0)`;
          updatePixelLoader(waitT);
          backdrop.spawnBreathRing(t);
        } else if (leaving && fillMs === undefined) {
          const hideP = easeOutCubic(leave * 2.4);
          const current = parseFloat(loading.style.opacity || '0');
          loading.style.opacity = (current * (1 - hideP)).toFixed(3);
        } else if (!filling && !leaving) {
          loading.classList.remove('is-waiting');
          loading.style.opacity = '0';
        }
      }

      if (lockup) {
        if (leaving) {
          const lockP = easeOutCubic(leave / 0.66);
          lockup.style.opacity = (1 - lockP).toFixed(3);
          lockup.style.transform = `translate3d(0, ${(-24 * lockP).toFixed(2)}px, 0) scale(${lerp(1, 1.045, lockP).toFixed(4)})`;
        } else {
          lockup.style.opacity = '1';
          lockup.style.transform = 'translate3d(0, 0, 0) scale(1)';
        }
      }

      const ic = iconCenter();
      backdrop.frame(dt, t, leave, ic.x, ic.y);
    },

    still() {
      if (outline) {
        outline.style.opacity = '1';
        outline.style.strokeDashoffset = '0';
        outline.setAttribute('stroke-width', '13.5');
        outline.setAttribute('stroke', OBSIDIAN_BASE);
      }
      if (wireEcho) wireEcho.setAttribute('opacity', '0.16');
      if (auraFill) auraFill.setAttribute('opacity', '0');
      if (auraFillSheen) auraFillSheen.setAttribute('opacity', '0');
      if (echo) echo.setAttribute('opacity', '0');
      if (guide) guide.setAttribute('opacity', '0');
      hideSheenLayers();
      if (nib) nib.setAttribute('opacity', '0');
      if (iconWrap) iconWrap.style.transform = 'translate3d(0, -10px, 0) scale(1)';
      if (lockup) {
        lockup.style.opacity = '1';
        lockup.style.transform = 'translate3d(0, 0, 0) scale(1)';
      }
      for (const char of chars) {
        char.style.opacity = '1';
        char.style.transform = 'translate3d(0, 0, 0)';
      }
      backdrop.still();
    },
  };
}
