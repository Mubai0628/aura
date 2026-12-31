import { SLACK, reachOf, type Reach } from './reach';
import type { Point } from './stage';
import type { Web } from './web';

const STEP = 1 / 240;
/** Speed-up for each unit a line is too long. */
const PULL = 110;
/** The same for one too short: soft while the hand moves, so that balls in front can be passed. */
const SOFT = 18;
const FIRM = 85;
/** The spring that brings a ball back to its place. */
const HOME = 140;
const DRAG = 26;
/** What it takes to get a resting ball going. */
const GRIP = 28;
/** Balls pulled along leave each other about as much room as the automatic layout does. */
const ROOM = 74;
const NEAR = ROOM + 14;
const APART = 420;
const GAP = 4;
const TOP_SPEED = 700;
/** In steps: a movement is over after a quarter of a second of quiet, or when it takes too long. */
const QUIET = 60;
const LONGEST = 720;

interface Body {
  readonly i: number;
  readonly r: number;
  readonly mass: number;
  readonly fixed: boolean;
  /** Where it rested before the drag. */
  readonly was: Point;
  x: number;
  y: number;
  vx: number;
  vy: number;
  px: number;
  py: number;
  /** Position immediately after force integration, before constraint projection. */
  cx: number;
  cy: number;
  /** Where it springs back to. A ball that goes along has no such place. */
  home: Point | undefined;
  tied: boolean;
}

interface Line {
  readonly a: Body;
  readonly b: Body;
  /** Distance past which the line starts pulling its ends together. */
  readonly pullAt: number;
  /** Distance below which a non-loose line starts pushing its ends apart. */
  readonly pushAt: number;
  /** It is never longer than this once the hand has let go. */
  readonly rest: number;
  /** Nor than this, however hard it is pulled. */
  readonly most: number;
}

/** A ball on the move when a drag begins. */
export interface Underway extends Point {
  readonly vx: number;
  readonly vy: number;
}

/**
 * One drag of a ball, as physics: lines pull on the balls they link and go back to their length,
 * and balls push each other aside. Only the balls near the drag take part.
 */
export class Pull {
  private readonly bodies = new Map<number, Body>();
  /** The same balls from left to right, or nearly so. */
  private readonly row: Body[] = [];
  private readonly lines: Line[] = [];
  private readonly reach: Reach;
  private readonly held: Body;
  private goal: Point;
  /** What is left between the hand and a ball caught on the move. */
  private slip: Point;
  /** Where the dragged ball is kept: by the hand, then where it was dropped. */
  private kept: Point;
  private dropped = false;
  private close: readonly (readonly [Body, Body])[] = [];
  private steps = 0;
  private push = FIRM;
  private quiet = 0;

  constructor(
    private readonly web: Web,
    held: number,
    /** The balls still under way from something else. */
    private readonly underway: ReadonlyMap<number, Underway> = new Map(),
  ) {
    this.reach = reachOf(web, held);
    this.held = this.body(held);
    const { x, y } = this.held;
    this.kept = this.goal = { x, y };
    const shown = this.reach.under(this.grip);
    this.slip = { x: x - shown.x, y: y - shown.y };
    for (const i of this.reach.along) this.body(i).home = undefined;
    for (const i of this.reach.along) this.tie(this.body(i));
    for (const i of underway.keys()) this.body(i);
  }

  /** The balls that take part, where they are now. */
  get places(): ReadonlyMap<number, Underway> {
    return this.bodies;
  }

  get holding(): boolean {
    return !this.dropped;
  }

  /** Where the hand has to be for the ball to be where it is. */
  get grip(): Point {
    return this.reach.over(this.held);
  }

  move(hand: Point): void {
    const { x, y } = this.reach.under(hand);
    this.goal = { x: x + this.slip.x, y: y + this.slip.y };
    this.slip = { x: this.slip.x * 0.9, y: this.slip.y * 0.9 };
    this.quiet = 0;
  }

  /**
   * Lets go. Where every ball that moved comes to rest is worked out at once; `advance` then shows
   * each of them springing there.
   */
  drop(): ReadonlyMap<number, Point> {
    this.dropped = true;
    this.kept = this.reach.nearest(this.held);
    this.held.vx = this.held.vy = 0;
    const before = new Map(this.row.map((body) => [body, { ...body }]));
    // Unlinked bystanders only give way if a settled dragged ball actually lands on their home.
    for (const body of this.row) {
      if (!body.home || body.fixed || this.linked(body)) continue;
      const blocked = this.row.some(
        (other) =>
          other !== body &&
          !other.home &&
          Math.hypot(body.was.x - other.x, body.was.y - other.y) < body.r + other.r + GAP + 4,
      );
      if (blocked) body.home = undefined;
    }
    this.quiet = 0;
    for (let n = 0; n < LONGEST && this.quiet < QUIET; n++) {
      this.push = this.firmer();
      this.giveIn();
      this.step();
    }
    const rests = new Map<number, Point>();
    for (const body of this.row) {
      const { i, x, y, was } = body;
      const rest = { x: Math.round(x * 10) / 10, y: Math.round(y * 10) / 10 };
      const minMove = body === this.held ? 0.5 : 2.0;
      if (Math.hypot(x - was.x, y - was.y) > minMove) rests.set(i, rest);
      body.home = rests.get(i) ?? was;
      const now = before.get(body) ?? { ...was, vx: 0, vy: 0 };
      Object.assign(body, { x: now.x, y: now.y, vx: now.vx, vy: now.vy });
    }
    return rests;
  }

  /** Breaks the drag off: everything goes back to where it was. */
  cancel(): void {
    this.dropped = true;
    for (const body of this.row) body.home = body.was;
  }

  /** Moves on by so many seconds. False once everything rests. */
  advance(seconds: number): boolean {
    const steps = Math.max(1, Math.round(Math.min(0.04, seconds) / STEP));
    if (this.dropped) return this.spring(steps);
    const { x, y } = this.held;
    const dx = (this.goal.x - x) / steps;
    const dy = (this.goal.y - y) / steps;
    const by = Math.hypot(dx, dy);
    for (let n = 1; n <= steps; n++) {
      this.kept = { x: x + dx * n, y: y + dy * n };
      this.push = by / STEP > 60 ? SOFT : this.firmer();
      this.step();
    }
    return this.quiet < QUIET;
  }

  /** Shows at once where the movement leads. */
  skip(): void {
    if (this.dropped) this.row.forEach(arrive);
    else for (let n = 0; n < 40 && this.advance(0.04); n++);
  }

  private spring(steps: number): boolean {
    let moving = false;
    for (const body of this.row) {
      const home = body.home!;
      for (let n = 0; n < steps; n++) {
        body.vx += ((home.x - body.x) * HOME - body.vx * DRAG) * STEP;
        body.vy += ((home.y - body.y) * HOME - body.vy * DRAG) * STEP;
        body.x += body.vx * STEP;
        body.y += body.vy * STEP;
      }
      const off = Math.hypot(home.x - body.x, home.y - body.y);
      if (off > 0.5 || Math.hypot(body.vx, body.vy) > 10) moving = true;
      else arrive(body);
    }
    return moving;
  }

  private firmer(): number {
    return this.push + (FIRM - this.push) * 0.02;
  }

  /**
   * Once a ball it pulled along can follow no further, the dragged ball comes back as far as the
   * line between them needs.
   */
  private giveIn(): void {
    const { held } = this;
    let { x, y } = this.kept;
    for (const { a, b, rest } of this.lines) {
      if (a !== held && b !== held) continue;
      const other = a === held ? b : a;
      const d = Math.hypot(other.x - x, other.y - y);
      const over = d - rest;
      if (over <= 0 || Math.hypot(other.vx, other.vy) > 5) continue;
      if (over > 0.5) this.quiet = 0;
      x += ((other.x - x) / d) * over * 0.03;
      y += ((other.y - y) / d) * over * 0.03;
    }
    // Balls give way to it, but not a fixed one.
    for (const body of this.row) {
      const least = held.r + body.r + GAP;
      const d = Math.hypot(x - body.x, y - body.y) || 0.01;
      if (!body.fixed || body === held || d >= least) continue;
      x = body.x + ((x - body.x) * least) / d;
      y = body.y + ((y - body.y) * least) / d;
    }
    this.kept = { x, y };
  }

  private body(i: number): Body {
    const known = this.bodies.get(i);
    if (known) return known;
    const { rest, r, fixed } = this.web.balls[i]!;
    const { x, y, vx, vy } = this.underway.get(i) ?? { ...rest, vx: 0, vy: 0 };
    const body: Body = {
      ...{ i, r, fixed, mass: r ** 3, was: rest, home: rest },
      ...{ x, y, vx, vy, px: x, py: y, cx: x, cy: y, tied: false },
    };
    this.bodies.set(i, body);
    this.row.push(body);
    return body;
  }

  /** Whether a line leads from here to a ball that goes along. */
  private linked(body: Body): boolean {
    return this.web.near[body.i]!.some(({ to }) => this.reach.along.has(to));
  }

  /** Brings the lines of a ball without a place into play, with the balls at their other ends. */
  private tie(body: Body): void {
    if (body.tied) return;
    body.tied = true;
    for (const strand of this.web.near[body.i]!) {
      const other = this.body(strand.to);
      if (other.tied) continue;
      const loose = strand.loose > 1;
      // Never too short for the two to lie side by side.
      const length = Math.max(strand.length, body.r + other.r + 2 * GAP) * strand.loose;
      const dx = other.was.x - body.was.x;
      const dy = other.was.y - body.was.y;
      const d = Math.hypot(dx, dy) || 0.01;
      const usual = loose ? length : length * SLACK;
      // Deadzone starts at or beyond the initial distance so force is identically zero at rest.
      const pullAt = Math.max(loose ? length : length * 1.03, d);
      const pushAt = loose ? 0 : Math.min(length * 0.92, Math.max(body.r + other.r + GAP, d));
      // A ball put much further away is not called back by every drag.
      const rest = Math.max(usual, d);
      const most = Math.max(length * (loose ? 1.1 : 1.24) + (body.r + other.r) * 0.35, d);
      this.lines.push({ a: body, b: other, pullAt, pushAt, rest, most });
    }
  }

  private still(body: Body): boolean {
    return body === this.held || body.fixed;
  }

  /** Once the hand has let go, lines no longer draw a ball from its place. */
  private firm(body: Body): boolean {
    return this.still(body) || (this.dropped && !!body.home);
  }

  private step(): void {
    for (const { a, b, pullAt, pushAt } of this.lines) {
      const d = Math.hypot(b.x - a.x, b.y - a.y) || 0.01;
      const s = strain(d, pullAt, pushAt, this.push);
      if (s === 0) continue;
      const f = s / d;
      const x = (b.x - a.x) * f;
      const y = (b.y - a.y) * f;
      const [pa, pb] = shares(a, b, this.firm(a), this.firm(b));
      a.vx += x * pa * STEP;
      a.vy += y * pa * STEP;
      b.vx -= x * pb * STEP;
      b.vy -= y * pb * STEP;
    }
    this.go();
    for (const body of this.row) {
      body.cx = body.x;
      body.cy = body.y;
    }
    if (this.steps++ % 4 === 0) {
      this.meet();
      this.close = this.pairs();
    }
    const { close } = this;
    for (const [a, b] of close) {
      const d = Math.hypot(b.x - a.x, b.y - a.y) || 0.01;
      const room = roomFor(a, b);
      if (d >= room) continue;
      const f = (-APART * (1 - d / room) * STEP) / d;
      const [pa, pb] = shares(a, b, this.firm(a), this.firm(b));
      a.vx += (b.x - a.x) * f * pa;
      a.vy += (b.y - a.y) * f * pa;
      b.vx -= (b.x - a.x) * f * pb;
      b.vy -= (b.y - a.y) * f * pb;
    }
    for (let round = 0; round < 4; round++) {
      for (const { a, b, most } of this.lines) {
        const d = Math.hypot(b.x - a.x, b.y - a.y);
        if (d > most) this.shift(a, b, (d - most) / d);
      }
      for (const [a, b] of close) {
        const d = Math.hypot(b.x - a.x, b.y - a.y) || 0.01;
        // They may brush past each other, and settle with gentle clearance instead of jumping apart.
        const minClear = a.r + b.r + GAP;
        const least = this.dropped
          ? Math.max(minClear, Math.min(roomFor(a, b) * 0.72, minClear + 10))
          : minClear;
        if (d < least) this.shift(a, b, ((d - least) / d) * 0.5);
      }
    }
    let fastest = 0;
    for (const body of this.row) {
      const dx = body.x - body.cx;
      const dy = body.y - body.cy;
      body.vx += (dx / STEP) * 0.18;
      body.vy += (dy / STEP) * 0.18;
      const v = Math.hypot(body.vx, body.vy);
      if (v > TOP_SPEED) {
        const s = TOP_SPEED / v;
        body.vx *= s;
        body.vy *= s;
      }
      const speed = Math.max(v, Math.hypot(body.x - body.px, body.y - body.py) / STEP);
      fastest = Math.max(fastest, speed);
    }
    this.quiet = fastest > 2 ? 0 : this.quiet + 1;
  }

  /** Puts two balls closer together, or apart, at once. */
  private shift(a: Body, b: Body, f: number): void {
    const [pa, pb] = shares(a, b, this.still(a), this.still(b));
    const x = (b.x - a.x) * f;
    const y = (b.y - a.y) * f;
    a.x += x * pa;
    a.y += y * pa;
    b.x -= x * pb;
    b.y -= y * pb;
  }

  private go(): void {
    for (const body of this.row) {
      body.px = body.x;
      body.py = body.y;
      if (body === this.held) Object.assign(body, this.kept);
      if (this.still(body)) continue;
      const { home } = body;
      if (home) {
        body.vx += (home.x - body.x) * HOME * STEP;
        body.vy += (home.y - body.y) * HOME * STEP;
      }
      const v = Math.hypot(body.vx, body.vy) || 1;
      const slow = Math.max(0, 1 - DRAG * STEP - (GRIP * STEP) / v);
      body.x += (body.vx *= slow) * STEP;
      body.y += (body.vy *= slow) * STEP;
    }
  }

  /** Takes in the balls that one on the move may touch. */
  private meet(): void {
    for (const body of [...this.row])
      if (body === this.held || Math.hypot(body.vx, body.vy) > 2)
        for (const i of this.web.around(body, NEAR)) this.body(i);
  }

  /** The pairs of balls that may touch or want more room in the next few steps. */
  private pairs(): [Body, Body][] {
    const { row } = this;
    // Nearly in order from the step before.
    for (let n = 1; n < row.length; n++) {
      const body = row[n]!;
      let m = n;
      for (; m > 0 && row[m - 1]!.x > body.x; m--) row[m] = row[m - 1]!;
      row[m] = body;
    }
    const pairs: [Body, Body][] = [];
    for (let n = 0; n < row.length; n++) {
      const a = row[n]!;
      for (let m = n + 1; m < row.length && row[m]!.x - a.x < NEAR; m++)
        if (Math.abs(row[m]!.y - a.y) < NEAR) pairs.push([a, row[m]!]);
    }
    return pairs;
  }
}

/** The room two balls want between their middles; balls in their places keep what they have. */
function roomFor(a: Body, b: Body): number {
  if (a.home && b.home) return 0;
  return Math.min(ROOM, Math.hypot(b.was.x - a.was.x, b.was.y - a.was.y));
}

/** How hard a line draws its ends together, or below zero apart. */
function strain(d: number, pullAt: number, pushAt: number, push: number): number {
  if (d > pullAt) return PULL * (d - pullAt);
  if (pushAt > 0 && d < pushAt) return push * (d - pushAt);
  return 0;
}

function arrive(body: Body): void {
  Object.assign(body, body.home, { vx: 0, vy: 0 });
}

/** How much of what happens between two balls each takes, by their weight. */
function shares(a: Body, b: Body, stillA: boolean, stillB: boolean): [number, number] {
  const all = a.mass + b.mass;
  return [stillA ? 0 : stillB ? 1 : b.mass / all, stillB ? 0 : stillA ? 1 : a.mass / all];
}
