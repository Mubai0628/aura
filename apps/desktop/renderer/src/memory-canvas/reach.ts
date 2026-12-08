import type { Point } from './stage';
import type { Web } from './web';

/** How much longer than its length a line may stay, so that it does not stop a ball dead. */
export const SLACK = 1.12;
/** A ball this many times as heavy as the dragged one stays where it is. */
const HEAVIER = 1.5;
const HOPS = 3;
/** The furthest that lines can be stretched, for a moment, past where a ball can stay. */
const STRETCH = 90;
/** Balls linked through others go along until this share of the picture does. */
const SHARE = 0.45;
const MOST = 80;

interface Tie {
  readonly at: Point;
  readonly length: number;
}

/** How far one ball can be dragged, and which balls go along with it. */
export class Reach {
  constructor(
    private readonly r: number,
    /** With the dragged ball itself. */
    readonly along: ReadonlySet<number>,
    /** The linked balls that stay, each with the length of the lines that lead there. */
    private readonly ties: readonly Tie[],
  ) {}

  /** The place closest to `to` that the lines let the ball rest at. */
  nearest({ x, y }: Point): Point {
    for (let round = 0; round < 60; round++) {
      let out = false;
      for (const { at, length } of this.ties) {
        const d = Math.hypot(x - at.x, y - at.y);
        if (d <= length + 0.01) continue;
        out = true;
        x = at.x + ((x - at.x) * length) / d;
        y = at.y + ((y - at.y) * length) / d;
      }
      if (!out) break;
    }
    return { x, y };
  }

  /** Where the ball is for a hand at `to`. Past its reach it follows ever less, like rubber. */
  under(to: Point): Point {
    const near = this.nearest(to);
    const d = Math.hypot(to.x - near.x, to.y - near.y);
    if (d < 0.01) return near;
    const give = this.give(to);
    const s = (give * (1 - 1 / ((d * 0.8) / give + 1))) / d;
    return { x: near.x + (to.x - near.x) * s, y: near.y + (to.y - near.y) * s };
  }

  /** Where the hand is for a ball at `at`: the other way round. */
  over(at: Point): Point {
    const near = this.nearest(at);
    const d = Math.hypot(at.x - near.x, at.y - near.y);
    const out = (times: number) => ({
      x: near.x + (at.x - near.x) * times,
      y: near.y + (at.y - near.y) * times,
    });
    let [low, high] = [1, 30];
    for (let n = 0; d > 0.01 && n < 20; n++) {
      const times = (low + high) / 2;
      const shown = this.under(out(times));
      if (Math.hypot(shown.x - near.x, shown.y - near.y) < d) low = times;
      else high = times;
    }
    return out(low);
  }

  /** How far past its reach the ball can be stretched: further on long lines and for a large ball. */
  private give(to: Point): number {
    let all = 0;
    let sum = 0;
    for (const { at, length } of this.ties) {
      const over = Math.max(0, Math.hypot(to.x - at.x, to.y - at.y) - length);
      all += over;
      sum += over * length;
    }
    return this.r + Math.min(STRETCH, all ? (0.3 * sum) / all : 0);
  }
}

/**
 * Follows the lines outwards from a ball, the shortest way first. It depends on the picture alone
 * and not on where the drag is, so whatever can be reached is reached in one drag.
 */
export function reachOf(web: Web, held: number): Reach {
  const { r, rest } = web.balls[held]!;
  const most = Math.min(MOST, Math.max(6, Math.round(web.balls.length * SHARE)));
  const along = new Set<number>();
  const far = new Map([[held, { length: 0, hops: 0 }]]);
  const open = new Set([held]);
  while (open.size) {
    let i = held;
    let length = Infinity;
    for (const j of open) {
      const way = far.get(j)!.length;
      if (way < length) [i, length] = [j, way];
    }
    open.delete(i);
    const { hops } = far.get(i)!;
    if (along.size > (hops > 1 ? most : MOST)) continue;
    along.add(i);
    for (const strand of web.near[i]!) {
      const { to } = strand;
      const way = length + strand.length * Math.max(SLACK, strand.loose);
      if (along.has(to) || (far.get(to)?.length ?? Infinity) <= way) continue;
      far.set(to, { length: way, hops: hops + 1 });
      const ball = web.balls[to]!;
      if (!ball.fixed && ball.r ** 3 <= HEAVIER * r ** 3 && hops < HOPS) open.add(to);
      else open.delete(to);
    }
  }
  const ties: Tie[] = [];
  for (const [i, { length }] of far) {
    if (along.has(i)) continue;
    const at = web.balls[i]!.rest;
    // One already further away than its lines reach moves freely up to there while it is dragged.
    ties.push({ at, length: Math.max(length, Math.hypot(rest.x - at.x, rest.y - at.y)) });
  }
  return new Reach(r, along, ties);
}
