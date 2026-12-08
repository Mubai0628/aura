import type { Scene } from './scene';

/**
 * How the picture lights up when a canvas is opened: a ring of dots runs outwards, the memories
 * come up behind it, lines grow from the inner memory to the outer one and names unroll last.
 * Every part has its own start, so memories that arrive while it runs join in where it is.
 */
export const ENTRANCE_MS = 1250;

/** How long the ring takes to reach the picture's edge. */
const WAVE_MS = 560;

const clamp = (t: number) => Math.min(1, Math.max(0, t));
const cubic = (t: number) => 1 - (1 - t) ** 3;
const quint = (t: number) => 1 - (1 - t) ** 5;

const reached = new WeakMap<Scene, Float32Array>();

/** When the ring reaches each memory. */
export function arrivals(scene: Scene): Float32Array {
  let found = reached.get(scene);
  if (!found) {
    const { x, y, reach } = scene.extent;
    found = Float32Array.from(
      scene.nodes,
      (node) => WAVE_MS * (Math.hypot(node.x - x, node.y - y) / reach) ** 0.9,
    );
    reached.set(scene, found);
  }
  return found;
}

/** How much of a dot shows; `far` is its distance from the middle, 1 at the window's corner. */
export const dotIn = (entered: number, far: number): number => clamp((entered - 520 * far) / 360);

/** A ball's share of its size, a little past it before it rests, and how solid it is. */
export function ballIn(entered: number, reached: number): { scale: number; alpha: number } {
  const t = clamp((entered - reached) / 480);
  if (t === 0) return { scale: 0, alpha: 0 };
  return { scale: 1 + 1.9 * (t - 1) ** 3 + 0.9 * (t - 1) ** 2, alpha: clamp(t * 3) };
}

/** How far along a line has grown, and how brightly its end shines. */
export function lineIn(entered: number, reached: number): { along: number; shine: number } {
  const t = clamp((entered - reached - 90) / 460);
  return { along: cubic(t), shine: t < 1 ? 1 : 1 - clamp((entered - reached - 550) / 200) };
}

/** How much of a name has unrolled. */
export const nameIn = (entered: number, reached: number): number =>
  quint(clamp((entered - reached - 260) / 420));
