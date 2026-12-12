import { afterEach, beforeEach, expect, test } from 'vitest';
import { play } from './passage';

type Played = { on: Element; pseudo: string | undefined; steps: Record<string, unknown>[] };
let played: Played[] = [];
const animate = Element.prototype.animate;

beforeEach(() => {
  played = [];
  Element.prototype.animate = function (this: Element, steps, timing) {
    const { pseudoElement } = timing as KeyframeAnimationOptions;
    played.push({ on: this, pseudo: pseudoElement ?? undefined, steps: steps as Played['steps'] });
    return { cancel: () => undefined } as unknown as Animation;
  };
});
afterEach(() => {
  Element.prototype.animate = animate;
});

function go(into: boolean) {
  const layer = document.createElement('div');
  const host = document.createElement('div');
  Object.defineProperties(host, { clientWidth: { value: 1600 }, clientHeight: { value: 900 } });
  const picture = document.createElement('canvas');
  const end = play(
    { picture, door: { x: 400, y: 300, r: 16 }, into, started: 0 },
    layer,
    host,
    () => undefined,
  );
  return { layer, host, picture, end };
}
const opacities = (found: Played | undefined) => found!.steps.map((step) => Number(step.opacity));

test('the project and tint share one zoom-independent circular window both ways', () => {
  for (const into of [true, false]) {
    played = [];
    const { layer, host, end } = go(into);
    const clips = played.filter(({ steps }) => steps.some((s) => s.clipPath));
    expect(clips).toHaveLength(1);
    expect(clips[0]!.on).toBe(into ? host : layer);
    expect(clips[0]!.steps.every((s) => String(s.clipPath).includes('at 25% 33.33'))).toBe(true);
    end();
  }
});

test('going out, the canvas turns into its ball’s graphite before the ball takes its place', () => {
  const { layer, picture, end } = go(false);
  const cover = layer.querySelector('.memory-passage-cover')!;
  expect(picture.compareDocumentPosition(cover) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  const dark = opacities(played.find(({ on }) => on === cover));
  expect(dark[0]).toBe(0);
  // It darkens in many small steps, not all at once.
  expect(Math.max(...dark.map((value, k) => value - (dark[k - 1] ?? 0)))).toBeLessThan(0.2);
  const solid = dark.indexOf(1);
  expect(solid).toBeGreaterThan(0);
  // Only then does the whole layer give way to the ball under it.
  const shown = opacities(played.find(({ on }) => on === layer));
  expect(shown.slice(0, solid + 1).every((value) => value === 1)).toBe(true);
  expect(shown.at(-1)).toBe(0);
  end();
  expect(layer.childElementCount).toBe(0);
});

test('going in, the ball’s graphite brightens into the canvas', () => {
  const { layer, host } = go(true);
  expect(layer.querySelector('.memory-passage-cover')).toBeNull();
  const dark = opacities(played.find(({ on, pseudo }) => on === host && pseudo === '::after'));
  expect([dark[0], dark.at(-1)]).toEqual([1, 0]);
});
