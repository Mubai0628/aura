import { afterEach, expect, test } from 'vitest';
import { SPLASH_FILL_MS, SPLASH_INTRO_MS } from '../startup-splash';
import { createSplashStage } from './splash-stage';

function createFixture() {
  const filled: { x: number; y: number; w: number; h: number }[] = [];
  const lineSegments: number[] = [];
  const textCalls: string[] = [];
  const ctx = {
    fillStyle: '',
    strokeStyle: '',
    lineWidth: 1,
    globalAlpha: 1,
    clearRect() {},
    setTransform() {},
    beginPath() {},
    moveTo() {},
    lineTo(x: number) {
      lineSegments.push(x);
    },
    stroke() {},
    drawImage() {},
    fillRect(x: number, y: number, w: number, h: number) {
      filled.push({ x, y, w, h });
    },
    fillText(text: string) {
      textCalls.push(text);
    },
  } as unknown as CanvasRenderingContext2D;

  const splash = document.createElement('div');
  splash.id = 'aura-splash';
  splash.innerHTML = `
    <canvas id="aura-splash-lake"></canvas>
    <div id="aura-splash-lockup">
      <div id="aura-splash-icon">
        <svg id="aura-splash-icon-svg" viewBox="0 0 1000 1000">
          <defs>
            <linearGradient id="aura-splash-diag-sheen" gradientUnits="userSpaceOnUse"></linearGradient>
            <linearGradient id="aura-splash-diag-edge" gradientUnits="userSpaceOnUse"></linearGradient>
            <linearGradient id="aura-splash-ink-diag" gradientUnits="userSpaceOnUse"></linearGradient>
            <linearGradient id="aura-splash-ink-finish" gradientUnits="userSpaceOnUse"></linearGradient>
          </defs>
          <path id="aura-splash-guide" d="M 0 0 L 10 10" />
          <path id="aura-splash-fill" d="M 0 0 L 10 10" opacity="0" />
          <path id="aura-splash-fill-sheen" d="M 0 0 L 10 10" opacity="0" />
          <path id="aura-splash-wire-echo" d="M 0 0 L 10 10" />
          <path id="aura-splash-wire-glint" d="M 0 0 L 10 10" opacity="0" />
          <path id="aura-splash-echo" d="M 0 0 L 10 10" />
          <path id="aura-splash-outline" d="M 0 0 L 10 10" />
          <path id="aura-splash-glint" d="M 0 0 L 10 10" opacity="0" />
          <path id="aura-splash-spec-edge" d="M 0 0 L 10 10" opacity="0" />
          <g id="aura-splash-nib"></g>
        </svg>
      </div>
      <div class="splash-wordmark">
        <g class="splash-wm-char"></g>
        <g class="splash-wm-char"></g>
        <g class="splash-wm-char"></g>
        <g class="splash-wm-char"></g>
      </div>
    </div>
    <div id="aura-splash-loading">
      <span class="splash-px-blk"></span>
      <span class="splash-px-blk"></span>
      <span class="splash-px-blk"></span>
    </div>
  `;
  const canvas = splash.querySelector('#aura-splash-lake') as HTMLCanvasElement;
  canvas.getContext = (() => ctx) as unknown as typeof canvas.getContext;
  canvas.getBoundingClientRect = () => ({ left: 0, top: 0, width: 1200, height: 800 }) as DOMRect;
  const outline = splash.querySelector('#aura-splash-outline') as SVGPathElement;
  outline.getTotalLength = () => 1000;
  outline.getPointAtLength = (len) => ({ x: len * 0.5, y: len * 0.3 }) as DOMPoint;
  document.body.append(splash);
  return { splash, canvas, outline, filled, lineSegments, textCalls };
}

afterEach(() => {
  document.getElementById('aura-splash')?.remove();
});

test('traces outline, settles obsidian wireframe echo, and sweeps wide 45deg diagonal sheen', () => {
  const { splash, canvas, outline, textCalls, filled, lineSegments } = createFixture();
  const stage = createSplashStage(splash, canvas)!;
  const wireEcho = splash.querySelector('#aura-splash-wire-echo') as SVGPathElement;
  const wireGlint = splash.querySelector('#aura-splash-wire-glint') as SVGPathElement;
  const glint = splash.querySelector('#aura-splash-glint') as SVGPathElement;
  const specEdge = splash.querySelector('#aura-splash-spec-edge') as SVGPathElement;
  const diagSheen = splash.querySelector('#aura-splash-diag-sheen') as SVGLinearGradientElement;
  const nib = splash.querySelector('#aura-splash-nib') as SVGGElement;
  const chars = Array.from(splash.querySelectorAll('.splash-wm-char')) as HTMLElement[];

  expect(outline.getAttribute('stroke')).toBe('#222220');

  // Mid trace
  stage.frame(0.44, 0.016, 0);
  expect(Number(outline.style.strokeDashoffset)).toBeCloseTo(500, 0);
  expect(Number(nib.getAttribute('opacity'))).toBeGreaterThan(0.5);
  expect(Number(glint.getAttribute('opacity'))).toBe(0);

  // Mid slow diagonal sweep (0.88 -> 3.38s): wide band spans 500 user units along 45 degrees
  stage.frame(2.13, 0.016, 0);
  expect(Number(outline.style.strokeDashoffset)).toBe(0);
  expect(Number(wireEcho.getAttribute('opacity'))).toBeGreaterThan(0.1);
  expect(Number(glint.getAttribute('opacity'))).toBeGreaterThan(0.9);
  expect(Number(wireGlint.getAttribute('opacity'))).toBeGreaterThan(0.35);
  expect(Number(specEdge.getAttribute('opacity'))).toBeGreaterThan(0.8);
  const x1 = Number(diagSheen.getAttribute('x1'));
  const y1 = Number(diagSheen.getAttribute('y1'));
  const x2 = Number(diagSheen.getAttribute('x2'));
  const y2 = Number(diagSheen.getAttribute('y2'));
  expect(x1).toBeCloseTo(y1, 1);
  expect(x2).toBeCloseTo(y2, 1);
  expect(x2 - x1).toBeCloseTo(500, 1);
  expect(chars.every((c) => Number(c.style.opacity) === 1)).toBe(true);

  // Backdrop renders via grid lines and fillRect only, never fillText
  expect(textCalls).toEqual([]);
  expect(filled.length + lineSegments.length).toBeGreaterThan(20);
});

test('repeats calm diagonal sheen sweep while waiting past intro', () => {
  const { splash, canvas } = createFixture();
  const stage = createSplashStage(splash, canvas)!;
  const glint = splash.querySelector('#aura-splash-glint') as SVGPathElement;

  const waitT = SPLASH_INTRO_MS / 1000 + 1.4;
  stage.frame(waitT, 0.016, 0);
  expect(Number(glint.getAttribute('opacity'))).toBeGreaterThan(0.7);
});

test('fills interior diagonally with deep ink before locking solid on leave', () => {
  const { splash, canvas, outline } = createFixture();
  const stage = createSplashStage(splash, canvas)!;
  const auraFill = splash.querySelector('#aura-splash-fill') as SVGPathElement;
  const fillSheen = splash.querySelector('#aura-splash-fill-sheen') as SVGPathElement;
  const inkDiag = splash.querySelector('#aura-splash-ink-diag') as SVGLinearGradientElement;
  const wireEcho = splash.querySelector('#aura-splash-wire-echo') as SVGPathElement;

  const introS = SPLASH_INTRO_MS / 1000;
  stage.frame(introS, 0.016, 0, 0);
  expect(auraFill.getAttribute('fill')).toBe('url(#aura-splash-ink-diag)');
  const startX1 = Number(inkDiag.getAttribute('x1'));

  stage.frame(introS + 0.28, 0.016, 0, 280);
  const midX1 = Number(inkDiag.getAttribute('x1'));
  expect(midX1).toBeGreaterThan(startX1);
  expect(Number(auraFill.getAttribute('opacity'))).toBe(1);
  expect(Number(wireEcho.getAttribute('opacity'))).toBeLessThan(0.12);

  stage.frame(introS + 0.56, 0.016, 0, 560);
  expect(Number(inkDiag.getAttribute('x1'))).toBeGreaterThan(midX1);
  expect(Number(fillSheen.getAttribute('opacity'))).toBeGreaterThan(0.5);
  expect(outline.getAttribute('stroke')).toBe('#161615');
  expect(Number(outline.getAttribute('stroke-width'))).toBeCloseTo(8.5, 1);

  stage.frame(introS + SPLASH_FILL_MS / 1000, 0.016, 0, SPLASH_FILL_MS);
  expect(auraFill.getAttribute('fill')).toBe('#161615');
  expect(Number(auraFill.getAttribute('opacity'))).toBe(1);
  expect(Number(fillSheen.getAttribute('opacity'))).toBe(0);

  stage.frame(introS + SPLASH_FILL_MS / 1000 + 0.2, 0.016, 0.35, SPLASH_FILL_MS + 200);
  expect(auraFill.getAttribute('fill')).toBe('#161615');
  expect(Number(auraFill.getAttribute('opacity'))).toBe(1);
});
