import { describe, expect, it } from 'vitest';
import type { GraphLink, GraphNode, GraphNodeId } from '@aura/contracts/generated';
import { ballRadius } from './ball';
import { BLOCK, SPACING, fitPoints, visibleTier, zoomAbout } from './camera';
import { emptyGraph, linkKey, nodeKey, type GraphState } from './graph-store';
import { Flow, streams } from './flow';
import { LABEL_HEIGHT, Names, fitted, type Fit, type Label } from './labels';
import { at } from './memory-page.test-support';
import { palette as readPalette } from './palette';
import { PixelBuffer } from './raster';
import { block, drawScene, hitLink, hitNode, type ViewState } from './render';
import {
  buildScene,
  byTitle,
  titleCursor,
  linkShown,
  neighbourInDirection,
  type Scene,
} from './scene';

const id = (n: number): GraphNodeId => ({
  kind: 'global',
  memory_id: `mem_${String(n).padStart(26, '0')}`,
});
const node = (n: number, extra: Partial<GraphNode> = {}): GraphNode => ({
  id: id(n),
  title: `note ${n}`,
  dimmed: false,
  neighbors_drawn: 0,
  neighbors_total: 0,
  neighbors_visible: 0,
  offline: false,
  pending: false,
  radius: 10,
  standing: false,
  ...extra,
});

function graph(): GraphState {
  const nodes = [node(1), node(2), node(3, { status: 'superseded' })];
  const links: GraphLink[] = [
    {
      id: { a: id(1), b: id(2) },
      drawn: true,
      facets: [{ facet: 'association' }],
      display_tier: 1,
      q: 0.9,
    },
    {
      id: { a: id(2), b: id(3) },
      drawn: true,
      facets: [{ facet: 'association' }],
      display_tier: 4,
      q: 0.6,
    },
    { id: { a: id(1), b: id(3) }, drawn: true, facets: [{ facet: 'wikilink', from: id(1) }] },
  ];
  return {
    ...emptyGraph({ subscription_id: 'art_s', scope_epoch: '1' }),
    revision: '1',
    nodes: new Map(nodes.map((n) => [nodeKey(n.id), n])),
    links: new Map(links.map((l) => [linkKey(l.id), l])),
    positions: new Map([
      [nodeKey(id(1)), at(0, 0)],
      [nodeKey(id(2)), at(200, 0)],
      [nodeKey(id(3)), at(0, 200)],
    ]),
  };
}

/** Memories at given places, each with a number of links, and lines between some of them. */
function placed(
  places: readonly (readonly [x: number, y: number, links?: number])[],
  lines: readonly (readonly [number, number])[] = [],
): Scene {
  const nodes = places.map(([, , links = 0], i) => node(i, { neighbors_total: links }));
  return buildScene({
    ...emptyGraph({ subscription_id: 'art_s', scope_epoch: '1' }),
    nodes: new Map(nodes.map((n) => [nodeKey(n.id), n])),
    positions: new Map(nodes.map((n, i) => [nodeKey(n.id), at(places[i]![0], places[i]![1])])),
    links: new Map(
      lines.map(([a, b]) => {
        const link: GraphLink = {
          id: { a: id(a), b: id(b) },
          drawn: true,
          facets: [{ facet: 'association' }],
          display_tier: 1,
          q: 0.9,
        };
        return [linkKey(link.id), link];
      }),
    ),
  });
}

const palette = readPalette(document.createElement('div'));
const letters = (text: string) => [...text].length * 8;
const fit: Fit = (title, width) => {
  const text = fitted(title, width, letters);
  return { text, width: letters(text) };
};

/** Whether a name lies over a memory's ball. */
function covers(label: Label, scene: Scene, view: ViewState, i: number): boolean {
  const { x, y } = scene.nodes[i]!;
  const [cx, cy] = block(view.camera, x, y).map((at) => at * BLOCK + 1) as [number, number];
  const dx = cx - Math.max(label.x, Math.min(cx, label.x + label.width));
  const dy = cy - Math.max(label.y, Math.min(cy, label.y + LABEL_HEIGHT));
  return Math.hypot(dx, dy) < ballRadius(scene.nodes[i]!, view.camera.zoom) * BLOCK;
}

describe('scene', () => {
  it('walks the filtered list in numeric title order, wrapping and restarting on a new result set', () => {
    const values = [
      node(1, { title: '笔记 20' }),
      node(2, { title: '笔记 3' }),
      node(3, { title: '笔记 12' }),
    ];
    const scene = buildScene({ ...graph(), nodes: new Map(values.map((n) => [nodeKey(n.id), n])) });
    const all = values.map((n) => scene.index.get(nodeKey(n.id))!);
    const [twenty, three, twelve] = all;
    expect(byTitle(scene, all)).toEqual([three, twelve, twenty]);
    const next = titleCursor(scene, new Set(all));
    expect([next(), next(three), next(twelve), next(twenty)]).toEqual([
      three,
      twelve,
      twenty,
      three,
    ]);
    const narrowed = titleCursor(scene, new Set([twenty!, twelve!]));
    expect(narrowed(three)).toBe(twelve);
    expect(narrowed(twelve)).toBe(twenty);
    expect(titleCursor(scene, undefined)()).toBeUndefined();
  });
  it('keeps topology and updates hit locations for a layout-only transaction', () => {
    const state = graph();
    const before = buildScene(state);
    const positions = new Map(state.positions);
    positions.set(nodeKey(id(1)), at(2000, -2000, '1'));
    const next = buildScene({ ...state, positions, version: 2 });
    expect(next.links).toBe(before.links);
    expect(next.adjacency).toBe(before.adjacency);
    expect(next.nodes[1]).toBe(before.nodes[1]);
    expect(next.grid.query(1999, -2001, 2001, -1999).has(0)).toBe(true);
    expect(next.grid.query(-1, -1, 1, 1).has(0)).toBe(false);
    expect(before.nodes[0]?.x).toBe(0);
  });

  it('shows automatic lines tier by tier and explicit lines at every zoom', () => {
    const scene = buildScene(graph());
    const [strong, weak, manual] = scene.links;
    expect(manual!.tier).toBe(0);
    expect(manual!.wikilink).toBe(true);
    expect(linkShown(strong!, visibleTier(0.05), undefined)).toBe(true);
    expect(linkShown(weak!, visibleTier(0.05), undefined)).toBe(false);
    expect(linkShown(weak!, visibleTier(4), undefined)).toBe(true);
    expect(linkShown(manual!, visibleTier(0.05), undefined)).toBe(true);
    // A selected node shows all of its lines regardless of zoom.
    expect(linkShown(weak!, 1, scene.index.get(nodeKey(id(2))))).toBe(true);
  });

  it('marks a fixed ball at its upper right, unless another memory is in focus', () => {
    const plain = placed([
      [0, 0],
      [200, 0],
    ]);
    const nodes = plain.nodes.map((node, i) => ({ ...node, fixed: i === 0 }));
    const draw = (scene: Scene, selected?: number) => {
      const buffer = new PixelBuffer(200, 100);
      drawScene(buffer, scene, { camera: { x: 100, y: 100, zoom: 1 }, tier: 4, selected }, palette);
      return buffer.data;
    };
    const changed = (selected?: number) => {
      const before = draw(plain, selected);
      return [...draw({ ...plain, nodes }, selected)].flatMap((color, i) =>
        color === before[i] ? [] : [{ x: (i % 200) - 50, y: Math.floor(i / 200) - 50 }],
      );
    };
    const mark = changed();
    expect(mark.length).toBeGreaterThan(6);
    expect(mark.every(({ x, y }) => x > 0 && x < 16 && y < 0 && y > -16)).toBe(true);
    expect(changed(1)).toEqual([]);
  });

  it('hits the node and line it drew, on the same blocks', () => {
    const scene = buildScene(graph());
    const view: ViewState = { camera: { x: 100, y: 100, zoom: 1 }, tier: 4 };
    const buffer = new PixelBuffer(200, 200);
    const frame = drawScene(buffer, scene, view, palette);
    expect(frame.links).toHaveLength(3);
    const first = scene.index.get(nodeKey(id(1)))!;
    expect(hitNode(scene, view, frame, 100, 100)).toBe(first);
    expect(hitNode(scene, view, frame, 100 + 12 * BLOCK, 100)).toBeUndefined();
    const line = hitLink(scene, view, frame, 200, 100);
    expect(scene.links[line!]!.key).toBe(linkKey({ a: id(1), b: id(2) }));
  });

  it('catches a ball too small to aim at, and leaves the canvas between balls to be dragged', () => {
    const scene = placed([
      [0, 0],
      [SPACING, 0],
    ]);
    const view: ViewState = { camera: { x: 100, y: 100, zoom: 0.3 }, tier: 1 };
    const frame = drawScene(new PixelBuffer(200, 200), scene, view, palette);
    expect(ballRadius(scene.nodes[0]!, 0.3)).toBeLessThanOrEqual(3);
    expect(hitNode(scene, view, frame, 100, 107)).toBe(0);
    expect(hitNode(scene, view, frame, 100 + (SPACING * 0.3) / 2, 100)).toBeUndefined();
  });

  it('sizes balls by how well linked they are next to each other, not by the count', () => {
    const few = placed([
      [0, 0, 1],
      [SPACING, 0, 4],
    ]);
    const many = placed([
      [0, 0, 100],
      [SPACING, 0, 400],
    ]);
    const sizes = (scene: Scene, zoom: number) => scene.nodes.map((n) => ballRadius(n, zoom));
    for (const zoom of [0.1, 0.5, 1, 3]) expect(sizes(many, zoom)).toEqual(sizes(few, zoom));
    const [small, large] = sizes(few, 1) as [number, number];
    expect(large).toBeGreaterThan(small);
    // However far the view zooms in, two neighbours stay apart; from afar a memory is a dot.
    for (const zoom of [0.05, 0.3, 1, 5])
      expect(2 * sizes(few, zoom)[1]! * BLOCK).toBeLessThan(SPACING * zoom);
    expect(sizes(few, 0.05)[0]).toBe(0);
  });
});

describe('colours', () => {
  it('lights balls from the same side in a dark theme, and keeps the chosen name readable', () => {
    const element = document.createElement('div');
    for (const [name, value] of Object.entries({
      canvas: '#202329',
      surface: '#262a31',
      'surface-muted': '#292d35',
      'surface-selected': '#374457',
      'line-strong': '#747e89',
      faint: '#8b95a1',
      ink: '#e9ecef',
      accent: '#9bbdff',
      'on-accent': '#ffffff',
    }))
      element.style.setProperty(`--${name}`, value);
    document.body.append(element);
    const dark = readPalette(element);
    element.remove();
    const brightness = (color: number) =>
      (color & 255) + ((color >>> 8) & 255) + ((color >>> 16) & 255);
    for (const colors of [palette, dark])
      for (const { light, shade } of [colors.global, colors.project, colors.workspace])
        expect(brightness(light)).toBeGreaterThan(brightness(shade));
    // The chosen name is written in the paper's colour on the ink's.
    expect([dark.ink, dark.paper]).toEqual(['#e9ecef', '#202329']);
    expect(dark).not.toHaveProperty('onInk');
  });
});

describe('names', () => {
  const field = placed(
    Array.from({ length: 400 }, (_, i) => [
      (i % 20) * SPACING + 37 * Math.sin(i),
      Math.floor(i / 20) * SPACING + 37 * Math.cos(3 * i),
      (i * 7) % 23,
    ]),
  );
  const named = (view: ViewState, scene = field) =>
    new Names().place(scene, view, { width: 1200, height: 800 }, fit);

  it('names every memory that has room, and from afar only the best linked', () => {
    const near: ViewState = { camera: { x: 100, y: 100, zoom: 1 }, tier: 4 };
    expect(named(near, buildScene(graph()))).toHaveLength(3);
    const far = named({ camera: { x: 100, y: 60, zoom: 0.3 }, tier: 2 });
    expect(far.length).toBeGreaterThan(8);
    expect(far.length).toBeLessThanOrEqual(24);
    const ranks = far.map((label) => field.nodes[label.i]!.rank);
    expect(Math.min(...ranks)).toBeGreaterThan(0.8);
  });

  it('keeps names off one another and off other balls', () => {
    const view: ViewState = { camera: { x: 60, y: 60, zoom: 0.9 }, tier: 3 };
    const frame = drawScene(new PixelBuffer(600, 400), field, view, palette);
    const all = named(view);
    expect(all.length).toBeGreaterThan(40);
    const landmarks = new Set(field.order.slice(0, 12));
    for (const label of all) {
      for (const other of all)
        if (other !== label)
          expect(
            label.x < other.x + other.width &&
              other.x < label.x + label.width &&
              Math.abs(label.y - other.y) < LABEL_HEIGHT,
          ).toBe(false);
      if (!landmarks.has(label.i))
        expect(frame.nodes.filter((i) => i !== label.i && covers(label, field, view, i))).toEqual(
          [],
        );
    }
  });

  it('beside a selection covers none of the balls the selection is about', () => {
    // Nine memories close around the selected one, seen from far enough to be crowded.
    const ring = Array.from({ length: 9 }, (_, i): [number, number, number] => [
      SPACING * Math.cos((i * 2 * Math.PI) / 9),
      SPACING * Math.sin((i * 2 * Math.PI) / 9),
      2,
    ]);
    const scene = placed(
      [[0, 0, 9], ...ring],
      ring.map((_, i) => [0, i + 1] as const),
    );
    const view: ViewState = { camera: { x: 400, y: 300, zoom: 0.5 }, tier: 2, selected: 0 };
    const all = named(view, scene);
    expect(all[0]).toMatchObject({ i: 0, kind: 'focus' });
    expect(all.length).toBeGreaterThan(3);
    for (const label of all.slice(1))
      for (const i of scene.nodes.keys())
        if (i !== label.i) expect(covers(label, scene, view, i)).toBe(false);
  });

  it('cuts a long name with an ellipsis', () => {
    expect(fitted('记忆画布的布局', 200, letters)).toBe('记忆画布的布局');
    expect(fitted('记忆画布的布局', 40, letters)).toBe('记忆画布…');
  });
});

describe('the light along the lines', () => {
  const scene = placed(
    [
      [0, 0, 3],
      [4 * SPACING, 0, 1],
    ],
    [[0, 1]],
  );
  const look = (zoom: number) => {
    const view: ViewState = { camera: { x: 60, y: 60, zoom }, tier: 4 };
    const buffer = new PixelBuffer(600, 60);
    const frame = drawScene(buffer, scene, view, palette);
    return { buffer, view, lines: streams(buffer, scene, view, frame, palette) };
  };
  const gleam = (flow: Flow, { buffer, lines }: ReturnType<typeof look>, seconds: number) => {
    const layer = new Uint32Array(buffer.width * buffer.height);
    flow.draw(layer, lines, seconds);
    return [...layer.keys()].filter((i) => layer[i] !== 0);
  };

  it('runs from the better linked end, on the line only', () => {
    const near = look(1);
    const [line] = near.lines;
    const open = new Set([...line!.path].filter((i) => i >= 0));
    expect(open.size).toBeGreaterThan(100);
    const balls = [0, 1].map((i) => block(near.view.camera, scene.nodes[i]!.x, 0)[0]);
    for (const i of open) {
      expect(i % 600).toBeGreaterThan(balls[0]! + ballRadius(scene.nodes[0]!, 1) - 1);
      expect(i % 600).toBeLessThan(balls[1]! - ballRadius(scene.nodes[1]!, 1) + 1);
    }
    const flow = new Flow();
    const heads: number[] = [];
    for (let step = 0; step < 400; step++) {
      const lit = gleam(flow, near, step * 0.034);
      expect(lit.every((i) => open.has(i))).toBe(true);
      if (lit.length === 18) heads.push(Math.max(...lit));
    }
    expect(heads.length).toBeGreaterThan(20);
    const back = heads.filter((head, i) => i > 0 && head < heads[i - 1]!).length;
    // It only ever goes back to set off again.
    expect(back).toBeLessThan(6);
  });

  it('stays at the same share of its line when the view zooms', () => {
    const flow = new Flow();
    const share = (at: ReturnType<typeof look>, seconds: number) => {
      const lit = gleam(flow, at, seconds);
      return lit.length ? at.lines[0]!.path.indexOf(Math.max(...lit)) : undefined;
    };
    const [one, two] = [look(1), look(1.5)];
    let seconds = 0;
    const middle = one.lines[0]!.path.length / 2;
    while ((share(one, seconds) ?? 0) < middle && seconds < 60) seconds += 0.034;
    const before = share(one, seconds)! / one.lines[0]!.path.length;
    const after = share(two, seconds)! / two.lines[0]!.path.length;
    expect(Math.abs(after - before)).toBeLessThan(0.2);
  });
});

describe('moving the selection', () => {
  it('moves the selection along arrow directions through neighbours', () => {
    const scene = buildScene(graph());
    const first = scene.index.get(nodeKey(id(1)))!;
    expect(neighbourInDirection(scene, first, 1, 0)).toBe(scene.index.get(nodeKey(id(2))));
    expect(neighbourInDirection(scene, first, 0, 1)).toBe(scene.index.get(nodeKey(id(3))));
    expect(neighbourInDirection(scene, first, -1, 0)).toBeUndefined();
  });
});

describe('camera', () => {
  it('fits every circle inside the room the cards leave, and says when that is impossible', () => {
    const size = { width: 400, height: 300 };
    const insets = { left: 20, right: 120, top: 30, bottom: 10 };
    const points = [
      { x: -500, y: 0 },
      { x: 700, y: 90 },
    ];
    const { camera, clipped } = fitPoints(points, size, insets)!;
    expect(clipped).toBe(false);
    for (const { x, y } of points) {
      expect(x * camera.zoom + camera.x).toBeGreaterThanOrEqual(20 - 1e-6);
      expect(x * camera.zoom + camera.x).toBeLessThanOrEqual(280 + 1e-6);
      expect(y * camera.zoom + camera.y).toBeGreaterThanOrEqual(30);
      expect(y * camera.zoom + camera.y).toBeLessThanOrEqual(290);
    }
    const far = [points[0]!, { x: 1e9, y: 0 }];
    expect(fitPoints(far, size, insets)!.clipped).toBe(true);
    expect(fitPoints([], size, insets)).toBeUndefined();
  });

  it('zooms about the anchor', () => {
    const camera = zoomAbout({ x: 0, y: 0, zoom: 1 }, 2, { x: 50, y: 50 });
    expect(camera).toEqual({ x: -50, y: -50, zoom: 2 });
  });
});
