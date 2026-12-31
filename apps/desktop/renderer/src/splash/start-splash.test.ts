import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { SPLASH_FILL_MS, SPLASH_INTRO_MS, SPLASH_LEAVE_MS } from '../startup-splash';
import { startSplashLake } from './start-splash';

let frames: ((now: number) => void)[];
let clock: number;

function makeMockContext() {
  const filled: { x: number; y: number; w: number; h: number }[] = [];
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
    lineTo() {},
    stroke() {},
    drawImage() {},
    fillRect(x: number, y: number, w: number, h: number) {
      filled.push({ x, y, w, h });
    },
    fillText(text: string) {
      textCalls.push(text);
    },
  };
  return { ctx: ctx as unknown as CanvasRenderingContext2D, filled, textCalls };
}

function mountSplash() {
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
      <div id="aura-splash-caption">正在启动</div>
      <span class="splash-px-blk"></span>
      <span class="splash-px-blk"></span>
    </div>
  `;
  const canvas = splash.querySelector('#aura-splash-lake') as HTMLCanvasElement;
  const mock = makeMockContext();
  canvas.getContext = (() => mock.ctx) as unknown as typeof canvas.getContext;
  canvas.getBoundingClientRect = () => ({ left: 0, top: 0, width: 1000, height: 600 }) as DOMRect;
  document.body.append(splash);
  return { splash, filled: mock.filled, textCalls: mock.textCalls };
}

function prefersLessMotion(less: boolean) {
  vi.stubGlobal('matchMedia', (query: string) => ({ matches: less && query.includes('reduce') }));
}

function next(ms = 40) {
  clock += ms;
  const frame = frames.shift();
  expect(frame).toBeDefined();
  frame!(clock);
}

beforeEach(() => {
  frames = [];
  clock = 2000;
  vi.stubGlobal(
    'requestAnimationFrame',
    vi.fn((callback: (now: number) => void) => frames.push(callback)),
  );
  vi.stubGlobal('cancelAnimationFrame', vi.fn());
});
afterEach(() => {
  document.getElementById('aura-splash')?.remove();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

test('starts immediately, records introEnds once, fills icon, fades out on leave, and stops when removed', () => {
  prefersLessMotion(false);
  const { splash, textCalls } = mountSplash();
  startSplashLake(document, () => clock);
  expect(requestAnimationFrame).toHaveBeenCalledTimes(1);

  next();
  expect(splash.dataset.introEnds).toBe(String(2040 + SPLASH_INTRO_MS));
  const outline = splash.querySelector('#aura-splash-outline') as SVGPathElement;
  const fill = splash.querySelector('#aura-splash-fill') as SVGPathElement;
  const chars = Array.from(splash.querySelectorAll('.splash-wm-char')) as HTMLElement[];
  const lockup = splash.querySelector('#aura-splash-lockup') as HTMLElement;
  expect(outline.style.opacity).toBe('1');
  expect(chars.every((c) => Number(c.style.opacity) === 0)).toBe(true);

  next(SPLASH_INTRO_MS);
  expect(splash.dataset.introEnds).toBe(String(2040 + SPLASH_INTRO_MS));
  expect(chars.every((c) => Number(c.style.opacity) === 1)).toBe(true);
  expect(textCalls).toEqual([]);

  splash.classList.add('is-filling');
  next();
  expect(fill.getAttribute('fill')).toBe('url(#aura-splash-ink-diag)');
  next(SPLASH_FILL_MS);
  expect(fill.getAttribute('fill')).toBe('#161615');
  expect(Number(fill.getAttribute('opacity'))).toBe(1);

  splash.classList.add('is-leaving');
  next();
  next(SPLASH_LEAVE_MS / 2);
  expect(Number(lockup.style.opacity)).toBeLessThan(1);

  splash.remove();
  next();
  expect(frames).toEqual([]);
});

test('fast start (dataset.ready=true) keeps waiting indicator hidden past intro', () => {
  prefersLessMotion(false);
  const { splash } = mountSplash();
  splash.dataset.ready = 'true';
  startSplashLake(document, () => clock);
  next();
  next(SPLASH_INTRO_MS + 300);
  const loading = splash.querySelector('#aura-splash-loading') as HTMLElement;
  expect(loading.classList.contains('is-waiting')).toBe(false);
  expect(Number(loading.style.opacity)).toBe(0);
});

test('slow start reveals waiting indicator and pixel scanner after intro', () => {
  prefersLessMotion(false);
  const { splash } = mountSplash();
  startSplashLake(document, () => clock);
  next();
  next(SPLASH_INTRO_MS + 400);
  const loading = splash.querySelector('#aura-splash-loading') as HTMLElement;
  expect(loading.classList.contains('is-waiting')).toBe(true);
  expect(Number(loading.style.opacity)).toBeGreaterThan(0.5);
});

test('hidden window draws nothing until shown again', () => {
  prefersLessMotion(false);
  const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(true);
  mountSplash();
  startSplashLake(document, () => clock);
  expect(requestAnimationFrame).not.toHaveBeenCalled();
  hidden.mockReturnValue(false);
  document.dispatchEvent(new Event('visibilitychange'));
  expect(requestAnimationFrame).toHaveBeenCalledTimes(1);
});

test('for reduced motion it settles immediately without scheduling rAF', () => {
  prefersLessMotion(true);
  const { splash, filled } = mountSplash();
  startSplashLake(document, () => clock);
  expect(requestAnimationFrame).not.toHaveBeenCalled();
  const outline = splash.querySelector('#aura-splash-outline') as SVGPathElement;
  const chars = Array.from(splash.querySelectorAll('.splash-wm-char')) as HTMLElement[];
  expect(outline.style.strokeDashoffset).toBe('0');
  expect(chars.every((c) => c.style.opacity === '1')).toBe(true);
  expect(filled.length).toBeGreaterThan(20);
});

test('a page without the startup screen starts nothing', () => {
  prefersLessMotion(false);
  startSplashLake(document, () => clock);
  expect(requestAnimationFrame).not.toHaveBeenCalled();
});
