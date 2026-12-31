import { ballSize } from './ball';
import type { Scene } from './scene';
import type { Point } from './stage';

export interface Ball {
  /** Where it stays when nothing pulls on it. */
  readonly rest: Point;
  readonly r: number;
  /** The user fixed it there; no line moves it. */
  readonly fixed: boolean;
}

export interface Strand {
  readonly to: number;
  /** What the line goes back to after it was stretched. */
  readonly length: number;
  /** A weak line hangs loose: it does nothing until it is this many times its length. */
  readonly loose: number;
}

/** By tier. A ball's strongest lines are taut, so the few that count give a drag its feel. */
const LOOSE = [1, 1, 1.65, 2.1, 2.6];
const CELL = 128;

/** The balls of a picture and the lines that pull on them, as a drag finds them. */
export class Web {
  private readonly cells = new Map<string, number[]>();

  constructor(
    readonly balls: readonly Ball[],
    readonly near: readonly (readonly Strand[])[],
  ) {
    balls.forEach(({ rest }, i) => {
      const cell = `${Math.floor(rest.x / CELL)},${Math.floor(rest.y / CELL)}`;
      const list = this.cells.get(cell);
      if (list) list.push(i);
      else this.cells.set(cell, [i]);
    });
  }

  /** The balls that rest within `reach` of a point. */
  *around({ x, y }: Point, reach: number): Generator<number> {
    for (let cy = Math.floor((y - reach) / CELL); cy * CELL <= y + reach; cy++)
      for (let cx = Math.floor((x - reach) / CELL); cx * CELL <= x + reach; cx++)
        for (const i of this.cells.get(`${cx},${cy}`) ?? []) {
          const { rest } = this.balls[i]!;
          if (Math.hypot(rest.x - x, rest.y - y) <= reach) yield i;
        }
  }
}

/**
 * A line's length is the distance the automatic layout keeps between its ends. It does not follow
 * where the balls are dragged, so no number of drags makes a line longer.
 */
export function webOf(scene: Scene, rest: (i: number) => Point): Web {
  const near = scene.nodes.map((): Strand[] => []);
  for (const { a, b, tier } of scene.links) {
    const from = scene.nodes[a]!.home;
    const to = scene.nodes[b]!.home;
    const length = Math.max(1, Math.hypot(from.x - to.x, from.y - to.y));
    const loose = LOOSE[tier] ?? 1;
    near[a]!.push({ to: b, length, loose });
    near[b]!.push({ to: a, length, loose });
  }
  const balls = scene.nodes.map(({ rank, fixed }, i) => {
    const { x, y } = rest(i);
    return { rest: { x, y }, r: ballSize(rank, 1), fixed };
  });
  return new Web(balls, near);
}
