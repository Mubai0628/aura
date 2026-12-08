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
 * opens into its canvas while the one around it rushes past; going out, the canvas closes into the
 * ball again. The ball's own graphite brightens into paper as it opens, and the paper darkens back
 * into it as it closes. The picture that was left is a finished one: it is only scaled and cut.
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
  const small = Math.max(6, from.r - 4);
  const large = Math.hypot(width, height) / 2 + 30;
  const steps = Array.from({ length: STEPS + 1 }, (_, k) => {
    const way = into ? k / STEPS : 1 - k / STEPS;
    const q = inOut(way);
    const radius = small * (large / small) ** q;
    const x = from.x + (middle.x - from.x) * q;
    const y = from.y + (middle.y - from.y) * q;
    const dark = 1 - smooth((way - 0.18) / 0.42);
    return { q, radius, x, y, dark, near: (radius / small) ** 0.55 };
  });
  const circle = (wider: number) =>
    steps.map(({ radius, x, y }) => ({
      clipPath: `circle(${radius + wider}px at ${x}px ${y}px)`,
    }));
  const past = steps.map(({ q, x, y, near }) => ({
    opacity: clamp(1 - q * 1.5),
    transform: `translate(${x - from.x}px, ${y - from.y}px) scale(${near})`,
  }));
  const timing = { duration: PASSAGE_MS, fill: 'backwards' } as const;
  const ring = document.createElement('div');
  ring.className = 'memory-passage-ring';
  const cover = document.createElement('div');
  cover.className = 'memory-passage-cover';
  // The circle lies over the canvas around it: what was left is under the canvas it opens into,
  // and over the one it closes into.
  layer.append(...(into ? [picture, ring] : [ring, picture, cover]));
  layer.dataset.way = into ? 'in' : 'out';
  const [inside, outside] = into ? [host, picture] : [picture, host];
  outside.style.transformOrigin = `${from.x}px ${from.y}px`;
  const played = [
    inside.animate(circle(0), timing),
    ring.animate(
      circle(2).map((step, k) => ({ ...step, opacity: clamp((1 - steps[k]!.q) * 4) })),
      timing,
    ),
    outside.animate(past, timing),
  ];
  if (into)
    played.push(
      host.animate(
        steps.map(({ dark }) => ({ opacity: dark })),
        { ...timing, pseudoElement: '::after' },
      ),
    );
  else
    played.push(
      cover.animate(
        circle(0).map((step, k) => ({ ...step, opacity: steps[k]!.dark })),
        timing,
      ),
      // The ball under it, with its light and its shade, takes over from the plain graphite.
      layer.animate(
        steps.map((_, k) => ({ opacity: 1 - smooth((k / STEPS - 0.85) / 0.15) })),
        timing,
      ),
    );
  const end = () => {
    for (const animation of played) animation.cancel();
    host.style.transformOrigin = '';
    layer.replaceChildren();
  };
  played[0]!.onfinish = () => {
    end();
    done();
  };
  return end;
}
