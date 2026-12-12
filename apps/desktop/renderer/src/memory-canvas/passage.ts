import { still } from '../motion/still';
import type { CanvasHandle } from './MemoryCanvas';
import type { Point } from './stage';

/** A project's ball in the window, through which its memories are entered and left. */
export interface Door extends Point {
  readonly r: number;
}

export interface Passage {
  /** The canvas that was left, as it was. */
  readonly picture: HTMLCanvasElement;
  readonly door: Door | undefined;
  readonly into: boolean;
  readonly started: number;
}

const PASSAGE_MS = 900;
/** The memories inside light up while their project is still opening. */
export const LIGHT_UP_MS = 330;
const STEPS = 32;

const clamp = (t: number) => Math.min(1, Math.max(0, t));
const inOut = (t: number) => (t < 0.5 ? 8 * t ** 4 : 1 - (-2 * t + 2) ** 4 / 2);
const smooth = (t: number) => clamp(t) ** 2 * (3 - 2 * clamp(t));

/** Sets off from the canvas in view; undefined when there is nothing to show of the way. */
export function setOff(
  canvas: CanvasHandle | null,
  door: Door | undefined,
  into: boolean,
): Passage | undefined {
  if (still() || typeof Element.prototype.animate !== 'function') return undefined;
  const picture = canvas?.picture();
  return picture && { picture, door, into, started: performance.now() };
}

/**
 * Plays the way between two canvases and answers how to break it off; `done` is only told when it
 * has run its course. Going in, the project's ball
 * opens onto the project view; going out, the canvas closes into the
 * ball again. The ball's own graphite brightens into paper as it opens, and the paper darkens back
 * into it as it closes. The outgoing picture stays aligned with its original canvas.
 */
export function play(
  { picture, door, into }: Passage,
  layer: HTMLElement,
  host: HTMLElement,
  done: () => void,
): () => void {
  const { clientWidth: width, clientHeight: height } = host;
  const middle = { x: width / 2, y: height / 2 };
  const from = door ?? { ...middle, r: 16 };
  if (!width || !height) {
    done();
    return () => {};
  }
  // Chromium can composite pixel-valued clip paths and scaled snapshots in
  // different spaces at page zoom. A single percentage clip also clips the tint.
  const small = Math.max(1, from.r);
  const large = Math.hypot(Math.max(from.x, width - from.x), Math.max(from.y, height - from.y)) + 2;
  const center = `${(100 * from.x) / width}% ${(100 * from.y) / height}%`;
  const reference = Math.hypot(width, height) / Math.SQRT2;
  const steps = Array.from({ length: STEPS + 1 }, (_, k) => {
    const way = into ? k / STEPS : 1 - k / STEPS;
    const q = inOut(way);
    const radius = small + (large - small) * q;
    return {
      clipPath: `circle(${(100 * radius) / reference}% at ${center})`,
      opacity: 1 - smooth((way - 0.17) / 0.55),
    };
  });
  const timing = { duration: PASSAGE_MS, fill: 'both' } as const;
  const cover = document.createElement('div');
  cover.className = 'memory-passage-cover';
  layer.append(picture);
  layer.dataset.way = into ? 'in' : 'out';
  if (!into) layer.append(cover);
  const played = [
    (into ? host : layer).animate(
      steps.map(({ clipPath }, k) =>
        into ? { clipPath } : { clipPath, opacity: 1 - smooth((k / STEPS - 0.9) / 0.1) },
      ),
      timing,
    ),
    (into ? host : cover).animate(
      steps.map(({ opacity }) => ({ opacity })),
      into ? { ...timing, pseudoElement: '::after' } : timing,
    ),
  ];
  const end = () => {
    for (const animation of played) animation.cancel();
    layer.replaceChildren();
  };
  played[0]!.onfinish = () => {
    end();
    done();
  };
  return end;
}
