import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { emptyScene } from './scene';
import { Stage } from './stage';

vi.mock('../motion/still', () => ({ still: () => false }));
vi.mock('./painter', () => ({
  Painter: class {
    fading = false;
    resize = () => undefined;
    forgetWidths = () => undefined;
    paint = () => ({ links: [], nodes: [], faded: 0 });
    prepareLight = () => true;
    shine = () => false;
  },
}));

beforeEach(() => {
  vi.useFakeTimers({
    toFake: ['requestAnimationFrame', 'cancelAnimationFrame', 'performance', 'setTimeout'],
  });
});
afterEach(() => {
  vi.useRealTimers();
});

function running() {
  const scene = emptyScene();
  const stage = new Stage();
  const layers = [0, 1, 2].map(() => document.createElement('canvas'));
  stage.attach(document.createElement('div'), [layers[0]!, layers[1]!, layers[2]!], () => ({
    scene,
    dragged: new Map(),
    advance: () => false,
    view: {
      selected: undefined,
      selectedLink: undefined,
      hovered: undefined,
      hoveredLink: undefined,
      matches: undefined,
      preview: undefined,
    },
  }));
  stage.resize({ width: 800, height: 600 });
  vi.advanceTimersByTime(100);
  return stage;
}

// The page keeps where the canvas was heading when the hand let go, and opens there again.
test('a thrown view comes to rest exactly where it was heading', () => {
  const stage = running();
  stage.throw({ x: 900, y: -300 });
  const heading = stage.heading;
  expect(heading.x).toBeGreaterThan(100);
  vi.advanceTimersByTime(100);
  expect(stage.camera.x).toBeGreaterThan(0);
  expect(stage.camera.x).toBeLessThan(heading.x);
  vi.advanceTimersByTime(3000);
  expect(stage.camera.x).toBeCloseTo(heading.x, 6);
  expect(stage.camera.y).toBeCloseTo(heading.y, 6);
});
