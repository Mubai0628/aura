import { ballRadius, ballSize } from './ball';
import { BLOCK, SPACING, type Size } from './camera';
import { block, position, type ViewState } from './render';
import type { Scene } from './scene';

interface Point {
  readonly x: number;
  readonly y: number;
}

export interface Label {
  readonly i: number;
  readonly text: string;
  /** Left and top of the words, in CSS pixels. */
  readonly x: number;
  readonly y: number;
  readonly width: number;
  readonly kind: 'project' | 'focus' | 'note' | 'faded';
}

/** A name and where it lies from the corner of its ball's middle block. */
interface Name {
  readonly i: number;
  readonly text: string;
  readonly width: number;
  readonly kind: Label['kind'];
  readonly side: number;
  readonly from: Point;
}

interface Box {
  readonly left: number;
  readonly top: number;
  readonly right: number;
  readonly bottom: number;
}

/** The names of one area, good for every view of it at the same zoom. */
interface Plan {
  readonly scene: Scene;
  readonly view: ViewState;
  /** In CSS pixels from the world's origin. */
  readonly area: Box;
  readonly names: readonly Name[];
}

export const LABEL_HEIGHT = 14;
/** With balls closer together than this, only the best linked memories are named. */
const CLOSE = 40;
const NAMED_FROM_AFAR = 24;
const FAR = 60;
/** How many memories are tried for a name at once. */
const TRIED = 900;
const TRIED_FROM_AFAR = 160;
/** The best linked memories are named even where the name has to lie over other balls. */
const LANDMARKS = 12;
/** Balls smaller than this go unnamed, in CSS pixels; in a picture of many, those smaller than
 * the second. From afar it is the ones small next to the picture's largest. */
const SMALL = [7, 10] as const;
const MANY = 80;
const SMALL_SHARE = 0.8;
/** How far around the window names are worked out: at first, and once it is being dragged. */
const AROUND = [120, 320] as const;
/** Names are worked out again before the window comes this close to where they end. */
const SPARE = 60;

/** The words cut to a width, with an ellipsis when some are left out. */
export function fitted(text: string, width: number, measure: (text: string) => number): string {
  if (measure(text) <= width) return text;
  const letters = [...text];
  let low = 1;
  let high = letters.length;
  while (low < high) {
    const middle = Math.ceil((low + high) / 2);
    if (measure(`${letters.slice(0, middle).join('')}…`) <= width) low = middle;
    else high = middle - 1;
  }
  return `${letters.slice(0, low).join('')}…`;
}

/** A name's words at most this wide, and the width they take. */
export type Fit = (
  title: string,
  width: number,
) => { readonly text: string; readonly width: number };

/**
 * The names beside the balls. A name goes under its ball, or where there is room above or beside
 * it. The selection, matches and projects come first, then the names already on screen, then
 * memories by how well linked they are; a name with no room is left out.
 *
 * Where a name lies depends on the zoom and the picture, not on which part of it is in the window,
 * on the pointer or on a ball being dragged, so none of those make the names jump.
 */
export class Names {
  private plan: Plan | undefined;
  private last: { readonly camera: Point; readonly size: Size } | undefined;

  /** Starts afresh, once the typeface the names are measured with has arrived. */
  forget(): void {
    this.plan = undefined;
  }

  place(scene: Scene, view: ViewState, size: Size, fit: Fit): Label[] {
    const { plan } = this;
    const same =
      plan !== undefined &&
      plan.scene === scene &&
      plan.view.camera.zoom === view.camera.zoom &&
      plan.view.selected === view.selected &&
      plan.view.selectedLink === view.selectedLink &&
      plan.view.matches === view.matches;
    if (!same || !holds(plan.area, around(view.camera, size, SPARE)))
      this.plan = this.work(scene, view, size, fit, same);
    this.last = { camera: view.camera, size };
    const shown: Label[] = [];
    for (const name of this.plan!.names) {
      const label = labelled(name, scene, view);
      if (meets(label, { left: 0, top: 0, right: size.width, bottom: size.height }))
        shown.push(label);
    }
    const { hovered } = view;
    if (hovered === undefined || hovered === view.selected || !scene.nodes[hovered]) return shown;
    const own = shown.find((label) => label.i === hovered);
    const side = this.plan!.names.find((name) => name.i === hovered)?.side ?? 0;
    const { text, width } = fit(scene.nodes[hovered].node.title, 340);
    const from = spots(scene, hovered, view.camera.zoom, width)[side]!;
    const over = labelled({ i: hovered, text, width, kind: 'focus', side, from }, scene, view);
    return [...shown.filter((label) => label !== own && !touch(label, over)), over];
  }

  private work(scene: Scene, view: ViewState, size: Size, fit: Fit, dragged: boolean): Plan {
    const { zoom } = view.camera;
    const area = around(view.camera, size, AROUND[dragged ? 1 : 0]);
    const window = around(view.camera, size, 0);
    const near = scene.grid.query(
      area.left / zoom,
      area.top / zoom,
      area.right / zoom,
      area.bottom / zoom,
    );
    const { selected } = view;
    const related = new Set(selected === undefined ? [] : scene.adjacency[selected]);
    const chosen = view.selectedLink === undefined ? undefined : scene.links[view.selectedLink];
    if (chosen) for (const end of [chosen.a, chosen.b]) related.add(end);
    const dimming = selected !== undefined || chosen !== undefined;
    const bright = new Set(selected === undefined ? related : [selected, ...related]);
    const project = (i: number) => scene.nodes[i]!.node.id.kind === 'workspace';
    const room = SPACING * zoom;
    const close = room < CLOSE;
    // In steps, so that a slow zoom does not cut every name anew in every frame.
    const usual = Math.round(Math.min(200, Math.max(96, room * 1.15)) / 12) * 12;
    const balls = new Balls(scene, near, zoom);
    const taken = new Taken();
    const names: Name[] = [];
    const before = this.sides(scene);
    const place = (i: number, over: boolean) => {
      const focus = i === selected;
      const { text, width } = fit(scene.nodes[i]!.node.title, focus ? 340 : usual);
      const kind = focus
        ? 'focus'
        : dimming && !related.has(i)
          ? 'faded'
          : project(i)
            ? 'project'
            : 'note';
      const ball = corner(scene, i, zoom);
      const places = spots(scene, i, zoom, width);
      const order = [0, 1, 2, 3];
      // A name stays on the side it has for as long as there is room.
      const kept = before.get(i);
      if (kept) order.sort((a, b) => Number(b === kept) - Number(a === kept));
      const at = (side: number) => ({ x: ball.x + places[side]!.x, y: ball.y + places[side]!.y });
      const free = (side: number) => !taken.meets(at(side), width);
      const lit = dimming && kind !== 'faded';
      const side =
        (dragged ? kept : undefined) ??
        order.find((to) => free(to) && !balls.under(i, at(to), width)) ??
        // Beside a selection a name may cover the dimmed balls, not the ones it is about.
        (lit
          ? order.find((to) => free(to) && !balls.under(i, at(to), width, bright))
          : undefined) ??
        (over && (!lit || kind === 'focus') ? order.find(free) : undefined);
      if (side === undefined) return false;
      taken.add(at(side), width);
      names.push({ i, text, width, kind, side, from: places[side]! });
      return true;
    };
    const named = new Set<number>();
    let tries = close ? TRIED_FROM_AFAR : TRIED;
    const first = (which: (i: number) => boolean) => {
      for (const i of scene.order) {
        if (tries <= 0) return;
        if (named.has(i) || !near.has(i) || !which(i)) continue;
        named.add(i);
        tries--;
        place(i, true);
      }
    };
    if (selected !== undefined) first((i) => i === selected);
    if (related.size) first((i) => related.has(i));
    if (view.matches?.size) first((i) => view.matches!.has(i));
    first(project);
    // So many for the window and as many again for each window's worth around it.
    const windows =
      ((area.right - area.left) * (area.bottom - area.top)) / (size.width * size.height);
    const shares = (count: number) => [count, count * (windows - 1)];
    const left = close ? shares(NAMED_FROM_AFAR) : [Infinity, Infinity];
    const landmarks = shares(LANDMARKS);
    const small = SMALL[scene.nodes.length > MANY ? 1 : 0];
    const largest = scene.nodes[scene.order[0] ?? -1]?.rank ?? 1;
    const least = Math.min(small, SMALL_SHARE * ballSize(largest, zoom));
    const big = (i: number) => ballSize(scene.nodes[i]!.rank, zoom) >= least;
    // A dragged window keeps every name it shows, and gets new ones only from outside.
    const decided = dragged && this.last && around(this.last.camera, this.last.size, 0);
    tries = Math.max(tries, TRIED_FROM_AFAR);
    for (const onScreen of before.size ? [true, false] : [false])
      for (const [rank, i] of scene.order.entries()) {
        if (tries <= 0) break;
        if (named.has(i) || !near.has(i) || (onScreen && !before.has(i)) || !big(i)) continue;
        const ball = { ...corner(scene, i, zoom), width: BLOCK };
        const outside = Number(!meets(ball, window));
        if (!(decided && onScreen) && (left[outside]! <= 0 || (decided && meets(ball, decided))))
          continue;
        named.add(i);
        tries--;
        // From afar each part of a large picture has its own landmarks.
        if (place(i, room < FAR ? landmarks[outside]!-- > 0 : rank < LANDMARKS)) left[outside]!--;
      }
    return { scene, view, area, names };
  }

  /** The names that were on screen, by memory, with the side each was on. */
  private sides(scene: Scene): Map<number, number> {
    const sides = new Map<number, number>();
    if (!this.plan || !this.last) return sides;
    const { plan, last } = this;
    const { zoom } = plan.view.camera;
    const window = around(last.camera, last.size, BLOCK);
    for (const name of plan.names) {
      const ball = corner(plan.scene, name.i, zoom);
      const at = { x: ball.x + name.from.x, y: ball.y + name.from.y, width: name.width };
      const i = meets(at, window) ? scene.index.get(plan.scene.nodes[name.i]!.key) : undefined;
      if (i !== undefined) sides.set(i, name.side);
    }
    return sides;
  }
}

/** The window and so much around it, in CSS pixels from the world's origin. */
const around = (camera: Point, { width, height }: Size, reach: number): Box => ({
  left: -camera.x - reach,
  top: -camera.y - reach,
  right: width - camera.x + reach,
  bottom: height - camera.y + reach,
});

const holds = (outer: Box, inner: Box) =>
  outer.left <= inner.left &&
  outer.top <= inner.top &&
  outer.right >= inner.right &&
  outer.bottom >= inner.bottom;

const meets = (at: Point & { readonly width: number }, box: Box) =>
  at.x < box.right &&
  at.x + at.width > box.left &&
  at.y < box.bottom &&
  at.y + LABEL_HEIGHT > box.top;

/** Whether two names are too close to be read apart. */
const touch = (a: Point & { readonly width: number }, b: Point & { readonly width: number }) =>
  a.x < b.x + b.width + 8 && b.x < a.x + a.width + 8 && Math.abs(a.y - b.y) < LABEL_HEIGHT + 2;

/** The corner of the block in a ball's middle, in CSS pixels from the world's origin. */
function corner(scene: Scene, i: number, zoom: number): Point {
  const { x, y } = scene.nodes[i]!;
  const [cx, cy] = block({ x: 0, y: 0, zoom }, x, y);
  return { x: cx * BLOCK, y: cy * BLOCK };
}

/** Where a name can go, from that corner: under its ball, above it, to its right, to its left. */
function spots(scene: Scene, i: number, zoom: number, width: number): Point[] {
  const away = (ballRadius(scene.nodes[i]!, zoom) + 3) * BLOCK;
  const middle = 1 - LABEL_HEIGHT / 2;
  const x = Math.round(1 - width / 2);
  return [
    { x, y: away },
    { x, y: 1 - away - LABEL_HEIGHT },
    { x: away + 3, y: middle },
    { x: -away - 1 - width, y: middle },
  ];
}

function labelled(name: Name, scene: Scene, view: ViewState): Label {
  const { i, text, width, kind, from } = name;
  const at = position(scene, view, i);
  const [cx, cy] = block(view.camera, at.x, at.y);
  return { i, text, width, kind, x: cx * BLOCK + from.x, y: cy * BLOCK + from.y };
}

/** The names given so far, by row. */
class Taken {
  private readonly rows = new Map<number, (Point & { readonly width: number })[]>();

  add(at: Point, width: number): void {
    const row = Math.floor(at.y / ROW);
    const names = this.rows.get(row);
    if (names) names.push({ ...at, width });
    else this.rows.set(row, [{ ...at, width }]);
  }

  meets({ x, y }: Point, width: number): boolean {
    const at = { x, y, width };
    const row = Math.floor(y / ROW);
    for (let near = row - 1; near <= row + 1; near++)
      if (this.rows.get(near)?.some((name) => touch(name, at))) return true;
    return false;
  }
}

const ROW = LABEL_HEIGHT + 2;
const CELL = 64;

/** The balls by where they are, to keep names off them. */
class Balls {
  private readonly cells = new Map<number, { i: number; x: number; y: number; r: number }[]>();

  constructor(scene: Scene, near: Iterable<number>, zoom: number) {
    for (const i of near) {
      const at = corner(scene, i, zoom);
      const r = (ballRadius(scene.nodes[i]!, zoom) + 1) * BLOCK;
      const ball = { i, x: at.x + 1, y: at.y + 1, r };
      const key = this.key(cellOf(ball.x), cellOf(ball.y));
      const cell = this.cells.get(key);
      if (cell) cell.push(ball);
      else this.cells.set(key, [ball]);
    }
  }

  private key(column: number, row: number): number {
    return row * 67_108_864 + column;
  }

  /** Whether a name at a spot would lie over another memory's ball, or over one of `only`. */
  under(own: number, at: Point, width: number, only?: ReadonlySet<number>): boolean {
    const reach = 36;
    for (let row = cellOf(at.y - reach); row <= cellOf(at.y + LABEL_HEIGHT + reach); row++)
      for (let column = cellOf(at.x - reach); column <= cellOf(at.x + width + reach); column++)
        for (const { i, x, y, r } of this.cells.get(this.key(column, row)) ?? []) {
          if (i === own || (only && !only.has(i))) continue;
          const dx = x - Math.max(at.x, Math.min(x, at.x + width));
          const dy = y - Math.max(at.y, Math.min(y, at.y + LABEL_HEIGHT));
          if (dx * dx + dy * dy < r * r) return true;
        }
    return false;
  }
}

const cellOf = (at: number) => Math.floor(at / CELL);
