import { expect, test } from 'vitest';
import { createOcean } from './ocean-scene';

function makeCanvas(width = 1000, height = 640) {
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
  } as unknown as CanvasRenderingContext2D;

  const canvas = document.createElement('canvas');
  canvas.getContext = (() => ctx) as unknown as typeof canvas.getContext;
  canvas.getBoundingClientRect = () => ({ left: 0, top: 0, width, height }) as DOMRect;
  return { canvas, filled, textCalls };
}

function seededRandom(seed: number) {
  let state = seed >>> 0;
  return () => {
    state = (state * 1664525 + 1013904223) >>> 0;
    return state / 4294967296;
  };
}

test('standard-density pixel wind renders rich fillRect output on frame 0 with zero fillText', () => {
  const { canvas, filled, textCalls } = makeCanvas();
  const scene = createOcean(canvas, {}, seededRandom(7))!;
  scene.frame(0);
  expect(textCalls).toEqual([]);
  expect(filled.length).toBeGreaterThan(400);
});

test('click ripple, pointer wake, and entrance gust render cleanly without throwing', () => {
  const { canvas, filled } = makeCanvas();
  const welcome = document.createElement('div');
  welcome.getBoundingClientRect = () =>
    ({ left: 360, top: 200, width: 280, height: 100 }) as DOMRect;
  const composer = document.createElement('div');
  composer.getBoundingClientRect = () =>
    ({ left: 160, top: 480, width: 680, height: 110 }) as DOMRect;

  const scene = createOcean(canvas, { welcome, composer }, seededRandom(11))!;
  const before = filled.length;
  scene.pointer({ x: 300, y: 260 });
  scene.poke({ x: 420, y: 310 });
  scene.triggerEntranceGust({ x: 500, y: 280 });
  scene.frame(0.016);
  expect(filled.length - before).toBeGreaterThan(400);

  scene.pointer(undefined);
  scene.frame(0.016);
  expect(filled.length - before).toBeGreaterThan(800);
});
