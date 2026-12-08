import { describe, expect, it } from 'vitest';
import type { GraphNode, GraphNodeId } from '@aura/contracts/generated';
import { ballRadius } from './ball';
import { BLOCK, SPACING } from './camera';
import { emptyGraph, nodeKey } from './graph-store';
import { Names, fitted, type Fit, type Label } from './labels';
import { at } from './memory-page.test-support';
import { block, position, type ViewState } from './render';
import { buildScene, type Scene } from './scene';

const id = (n: number): GraphNodeId => ({
  kind: 'global',
  memory_id: `mem_${String(n).padStart(26, '0')}`,
});

/** Memories at given places, each with a number of links. */
function placed(places: readonly (readonly [x: number, y: number, links: number])[]): Scene {
  const nodes = places.map(([, , links], i): GraphNode => ({
    id: id(i),
    title: `第 ${i} 条记忆的名称`,
    dimmed: false,
    neighbors_drawn: 0,
    neighbors_total: links,
    neighbors_visible: 0,
    offline: false,
    pending: false,
    radius: 10,
    standing: false,
  }));
  return buildScene({
    ...emptyGraph({ subscription_id: 'art_s', scope_epoch: '1' }),
    nodes: new Map(nodes.map((n) => [nodeKey(n.id), n])),
    positions: new Map(nodes.map((n, i) => [nodeKey(n.id), at(places[i]![0], places[i]![1])])),
  });
}

/** An uneven field of memories, `across` in a row, some much better linked than others. */
const field = (count: number, across: number) =>
  placed(
    Array.from({ length: count }, (_, i) => [
      (i % across) * SPACING + 37 * Math.sin(i),
      Math.floor(i / across) * SPACING * 0.8 + 37 * Math.cos(3 * i),
      (i * 7) % 23,
    ]),
  );

const letters = (text: string) => [...text].length * 11;
const fit: Fit = (title, width) => {
  const text = fitted(title, width, letters);
  return { text, width: letters(text) };
};
const size = { width: 900, height: 600 };

/** Where a name lies from its ball, and the name itself. */
const beside = (scene: Scene, view: ViewState, label: Label) => {
  const at = position(scene, view, label.i);
  const [cx, cy] = block(view.camera, at.x, at.y);
  return `${label.x - cx * BLOCK},${label.y - cy * BLOCK} ${label.text}`;
};
const inside = (label: Label) =>
  label.x > 0 && label.x + label.width < size.width && label.y > 0 && label.y + 14 < size.height;

describe('names while the canvas is dragged', () => {
  it.each([0.3, 0.55, 0.8, 1])('stay where they are beside their balls, at zoom %s', (zoom) => {
    const scene = field(900, 30);
    const names = new Names();
    let before = new Map<number, string>();
    for (let step = 0; step < 240; step++) {
      const camera = { x: 80 - step * 3.4, y: 60 - step * 1.7, zoom };
      const view: ViewState = { camera, tier: 3 };
      const all = names.place(scene, view, size, fit);
      const now = new Map(all.map((label) => [label.i, beside(scene, view, label)]));
      for (const label of all)
        if (before.has(label.i)) expect(now.get(label.i)).toBe(before.get(label.i));
      // One that is in full view was not just put there, nor does it vanish before it leaves.
      if (step > 0)
        for (const label of all.filter(inside)) {
          const margin = Math.min(
            label.x,
            label.y,
            size.width - label.x - label.width,
            size.height - label.y - 14,
          );
          if (margin > 8) expect(before.has(label.i)).toBe(true);
        }
      before = now;
    }
  });

  it('stay put while the pointer passes over other balls, and while one is dragged past them', () => {
    const scene = field(60, 10);
    const names = new Names();
    const camera = { x: 60, y: 60, zoom: 0.7 };
    const still = names.place(scene, { camera, tier: 3 }, size, fit);
    const usual = new Map(
      still.map((label) => [label.i, beside(scene, { camera, tier: 3 }, label)]),
    );
    for (const i of scene.nodes.keys()) {
      const from = scene.nodes[0]!;
      const to = scene.nodes[i]!;
      const views: ViewState[] = [
        { camera, tier: 3, hovered: i },
        { camera, tier: 3, moved: new Map([[0, { x: to.x + 9, y: to.y + from.y }]]) },
      ];
      for (const view of views) {
        const all = names.place(scene, view, size, fit);
        for (const label of all)
          if (label.kind !== 'focus') expect(beside(scene, view, label)).toBe(usual.get(label.i));
        if (view.hovered !== undefined)
          expect(all.find((label) => label.i === i)).toMatchObject({ kind: 'focus' });
      }
    }
  });
});

describe('names of small balls', () => {
  const least = (scene: Scene, zoom: number) => {
    const view: ViewState = { camera: { x: 60, y: 60, zoom }, tier: 3 };
    const all = new Names().place(scene, view, size, fit);
    expect(all.length).toBeGreaterThan(5);
    return Math.min(...all.map((label) => ballRadius(scene.nodes[label.i]!, zoom)));
  };
  const smallest = (scene: Scene, zoom: number) =>
    Math.min(...scene.nodes.map((node) => ballRadius(node, zoom)));

  it('are left out from afar and among many, and given close up', () => {
    const few = field(30, 6);
    const many = field(300, 15);
    expect(least(few, 1)).toBe(smallest(few, 1));
    expect(least(many, 1)).toBe(smallest(many, 1));
    expect(smallest(few, 0.45)).toBeLessThan(4);
    expect(least(few, 0.45)).toBeGreaterThanOrEqual(4);
    expect(smallest(many, 0.65)).toBeLessThan(5);
    expect(least(many, 0.65)).toBeGreaterThanOrEqual(5);
    expect(least(many, 0.25)).toBeGreaterThan(smallest(many, 0.25));
  });

  it('are given in a small picture where none is better linked than another', () => {
    const scene = placed([
      [0, 0, 0],
      [SPACING, 0, 0],
      [0, SPACING, 0],
    ]);
    const view: ViewState = { camera: { x: 200, y: 200, zoom: 0.3 }, tier: 1 };
    expect(new Names().place(scene, view, size, fit)).toHaveLength(3);
  });
});
