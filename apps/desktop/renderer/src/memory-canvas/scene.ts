import type { GraphFacet, GraphLink, GraphNode } from '@aura/contracts/generated';
import { nodeKey, type GraphState } from './graph-store';
import type { Point } from './stage';

export interface SceneNode {
  readonly key: string;
  readonly node: GraphNode;
  readonly x: number;
  readonly y: number;
  /** Where the automatic layout has it, wherever it is shown. */
  readonly home: Point;
  /** How well linked it is next to the rest of this picture, from 0 to 1. */
  readonly rank: number;
  /** The user put it where it is. */
  readonly placed: boolean;
  /** The user fixed it there: dragging a linked memory does not move it. */
  readonly fixed: boolean;
  readonly pinRevision: string;
}

export interface SceneLink {
  readonly key: string;
  readonly link: GraphLink;
  readonly a: number;
  readonly b: number;
  /** 0 for explicit lines, which always show; 1–4 for automatic lines. */
  readonly tier: number;
  /** How many global–project associations a summary line stands for. */
  readonly aggregate: number | undefined;
  readonly automatic: boolean;
  readonly explicit: boolean;
  /** A wikilink the canvas can remove again (the managed `相关：` line). */
  readonly wikilink: boolean;
  readonly facets: readonly GraphFacet[];
  readonly strength: number;
}

export interface Scene {
  readonly version: number;
  readonly nodes: readonly SceneNode[];
  readonly index: ReadonlyMap<string, number>;
  readonly links: readonly SceneLink[];
  readonly adjacency: readonly (readonly number[])[];
  readonly grid: Grid;
  /** Node indices with the best linked first: the order names are given room in. */
  readonly order: readonly number[];
  /** The middle of the picture and the distance to its farthest circle. */
  readonly extent: { readonly x: number; readonly y: number; readonly reach: number };
}

const CELL = 256;

/** Uniform world grid over the circles' middles, for culling and hit tests. */
export class Grid {
  private readonly cells = new Map<string, number[]>();

  constructor(nodes: readonly SceneNode[]) {
    nodes.forEach((node, i) => {
      const cell = `${Math.floor(node.x / CELL)},${Math.floor(node.y / CELL)}`;
      const list = this.cells.get(cell);
      if (list) list.push(i);
      else this.cells.set(cell, [i]);
    });
  }

  private *cover(left: number, top: number, right: number, bottom: number): Generator<string> {
    const x0 = Math.floor(left / CELL);
    const y0 = Math.floor(top / CELL);
    const x1 = Math.floor(right / CELL);
    const y1 = Math.floor(bottom / CELL);
    // A very large rectangle has more empty cells than there are occupied ones.
    if ((x1 - x0 + 1) * (y1 - y0 + 1) > this.cells.size) {
      for (const key of this.cells.keys()) {
        const [x, y] = key.split(',').map(Number) as [number, number];
        if (x >= x0 && x <= x1 && y >= y0 && y <= y1) yield key;
      }
      return;
    }
    for (let y = y0; y <= y1; y++) for (let x = x0; x <= x1; x++) yield `${x},${y}`;
  }

  query(left: number, top: number, right: number, bottom: number): Set<number> {
    const found = new Set<number>();
    for (const cell of this.cover(left, top, right, bottom)) {
      for (const i of this.cells.get(cell) ?? []) found.add(i);
    }
    return found;
  }
}

/** Sizes are relative: the best linked memory in view is the largest, whatever its count. */
function rankOf(node: GraphNode, most: number): number {
  const rank = most > 0 ? Math.sqrt(node.neighbors_total / most) : 0.3;
  return node.id.kind === 'workspace' ? Math.max(0.65, rank) : rank;
}

const projections = new WeakMap<
  GraphState['nodes'],
  {
    readonly positions: GraphState['positions'];
    readonly links: GraphState['links'];
    readonly scene: Scene;
  }
>();

/** A layout-only transaction preserves node order, tiers, adjacency and label priority. */
function reposition(scene: Scene, state: GraphState): Scene | undefined {
  if (scene.nodes.length !== state.nodes.size) return undefined;
  const nodes = scene.nodes.slice();
  for (let i = 0; i < nodes.length; i++) {
    const entry = nodes[i]!;
    const position = state.positions.get(entry.key);
    if (!position) return undefined;
    const { x, y, home, placed, fixed, pin_revision: pinRevision } = position;
    if (
      entry.x !== x ||
      entry.y !== y ||
      entry.home !== home ||
      entry.placed !== placed ||
      entry.fixed !== fixed ||
      entry.pinRevision !== pinRevision
    ) {
      nodes[i] = { ...entry, x, y, home, placed, fixed, pinRevision };
    }
  }
  return {
    ...scene,
    version: state.version,
    nodes,
    grid: new Grid(nodes),
    extent: extentOf(nodes),
  };
}

export function buildScene(state: GraphState): Scene {
  const previous = projections.get(state.nodes);
  if (previous?.links === state.links && previous.positions === state.positions)
    return previous.scene;
  const updated = previous?.links === state.links ? reposition(previous.scene, state) : undefined;
  const scene = updated ?? project(state);
  projections.set(state.nodes, { scene, links: state.links, positions: state.positions });
  return scene;
}

function project(state: GraphState): Scene {
  let most = 0;
  for (const node of state.nodes.values())
    if (node.id.kind !== 'workspace') most = Math.max(most, node.neighbors_total);
  const nodes: SceneNode[] = [];
  const index = new Map<string, number>();
  for (const [key, node] of state.nodes) {
    const position = state.positions.get(key);
    if (!position) continue;
    index.set(key, nodes.length);
    nodes.push({
      key,
      node,
      x: position.x,
      y: position.y,
      rank: Math.min(1, rankOf(node, most)),
      home: position.home,
      placed: position.placed,
      fixed: position.fixed,
      pinRevision: position.pin_revision,
    });
  }
  const links: SceneLink[] = [];
  const adjacency = nodes.map(() => [] as number[]);
  for (const [key, link] of state.links) {
    const a = index.get(nodeKey(link.id.a));
    const b = index.get(nodeKey(link.id.b));
    if (a === undefined || b === undefined || a === b) continue;
    const facets = link.facets.map((f) => f.facet);
    // A summary line to a project circle always shows and is not one hideable pair.
    const aggregate = link.aggregate ?? undefined;
    const automatic = aggregate === undefined && facets.includes('association');
    const explicit = facets.some((f) => f !== 'association');
    links.push({
      key,
      link,
      a,
      b,
      tier: explicit || aggregate !== undefined ? 0 : (link.display_tier ?? 4),
      aggregate,
      automatic,
      explicit,
      wikilink: facets.includes('wikilink'),
      facets,
      strength: link.display_strength ?? link.q ?? 0.5,
    });
    adjacency[a]!.push(b);
    adjacency[b]!.push(a);
  }
  const order = nodes
    .map((_, i) => i)
    .sort((a, b) => nodes[b]!.rank - nodes[a]!.rank || (nodes[a]!.key < nodes[b]!.key ? -1 : 1));
  return {
    version: state.version,
    nodes,
    index,
    links,
    adjacency,
    grid: new Grid(nodes),
    order,
    extent: extentOf(nodes),
  };
}

export function emptyScene(): Scene {
  return {
    version: -1,
    nodes: [],
    index: new Map(),
    links: [],
    adjacency: [],
    grid: new Grid([]),
    order: [],
    extent: extentOf([]),
  };
}

function extentOf(nodes: readonly SceneNode[]): Scene['extent'] {
  if (!nodes.length) return { x: 0, y: 0, reach: 1 };
  const x = nodes.reduce((sum, node) => sum + node.x, 0) / nodes.length;
  const y = nodes.reduce((sum, node) => sum + node.y, 0) / nodes.length;
  const far = nodes.reduce((most, node) => Math.max(most, Math.hypot(node.x - x, node.y - y)), 0);
  return { x, y, reach: Math.max(1, far) };
}

// The list and search use the same numeric Chinese order. Constructing the
// collator with options for every comparison is expensive on large results.
const titles = new Intl.Collator('zh-CN', { numeric: true });
export function byTitle(scene: Scene, nodes: Iterable<number>): number[] {
  return [...nodes].sort((a, b) =>
    titles.compare(scene.nodes[a]!.node.title, scene.nodes[b]!.node.title),
  );
}

/** Sort only when a user steps through this particular search. Typing, hovering
 * and selecting an already ranked match do not sort the entire vault. */
export function titleCursor(scene: Scene, matches: ReadonlySet<number> | undefined) {
  let ordered: number[] | undefined;
  return (selected?: number) => {
    if (!matches?.size) return undefined;
    ordered ??= byTitle(scene, matches);
    const at = selected === undefined ? -1 : ordered.indexOf(selected);
    return ordered[(at + 1) % ordered.length];
  };
}

/** Whether a line belongs on screen at this tier, given the current selection. */
export function linkShown(link: SceneLink, tier: number, selected: number | undefined): boolean {
  if (link.tier <= tier) return true;
  return selected !== undefined && (link.a === selected || link.b === selected);
}

/** The neighbour in the direction of an arrow key, nearest by angle then distance. */
export function neighbourInDirection(
  scene: Scene,
  from: number,
  dx: number,
  dy: number,
): number | undefined {
  const origin = scene.nodes[from];
  if (!origin) return undefined;
  const candidates = scene.adjacency[from]!.length
    ? scene.adjacency[from]!
    : scene.nodes.map((_, i) => i);
  let best: number | undefined;
  let bestScore = Infinity;
  for (const i of candidates) {
    if (i === from) continue;
    const node = scene.nodes[i]!;
    const vx = node.x - origin.x;
    const vy = node.y - origin.y;
    const distance = Math.hypot(vx, vy);
    if (distance === 0) continue;
    const cos = (vx * dx + vy * dy) / distance;
    if (cos < 0.5) continue;
    const score = distance * (2 - cos);
    if (score < bestScore) {
      bestScore = score;
      best = i;
    }
  }
  return best;
}
