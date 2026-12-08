import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, test, vi } from 'vitest';
import type { GraphPlaceRequest } from '@aura/contracts/generated';
import { MemorySettings } from '../memory-settings/MemorySettings';
import { nodeKey } from './graph-store';
import {
  at,
  backend,
  ok,
  pair,
  refused,
  withDetails,
  type Graph,
} from './memory-page.test-support';
import * as drawing from './render';

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

/**
 * Core as far as places go: it takes a drop whole when it names every memory's present revision.
 * The canvas is never told of the new places, as in the moment before the next pull.
 */
function core() {
  const revisions = new Map<string, number>();
  /** Where the dragged memory was put, one after another. */
  const places: [number, number][] = [];
  /** Where each memory is, by title; those put back are left out. */
  const now = new Map<string, { x: number; y: number; fixed: boolean }>();
  /** The titles each request names. */
  const requests: string[][] = [];
  const waiting: (() => void)[] = [];
  let held = false;
  let refusing = false;
  const take = ({ session, places: asked }: GraphPlaceRequest) => {
    const titled = asked.map((place) => ({
      ...place,
      title: pair.nodes.find(({ id }) => nodeKey(id) === nodeKey(place.node))!.title,
    }));
    requests.push(titled.map(({ title }) => title));
    const current = titled.every(
      ({ title, expected_pin_revision }) =>
        expected_pin_revision === String(revisions.get(title) ?? 0),
    );
    if (refusing || !current) return refused('memory.canvas_pin_conflict', '位置已变');
    const answers = titled.map(({ title, node, at: to, fixed }) => {
      const revision = (revisions.get(title) ?? 0) + 1;
      revisions.set(title, revision);
      if (to) now.set(title, { ...to, fixed });
      else now.delete(title);
      if (to && title === '构建约定') places.push([to.x, to.y]);
      const { x, y } = to ?? { x: 0, y: 0 };
      return { node, position: { ...at(x, y, `${revision}`), placed: !!to, fixed } };
    });
    return ok({ session, places: answers });
  };
  return {
    places,
    now,
    requests,
    refuse: () => (refusing = true),
    hold: () => (held = true),
    release: () => {
      held = false;
      waiting.splice(0).forEach((next) => next());
    },
    answer: async (command: string, input: never) => {
      if (command !== 'memory.canvas.place') return undefined;
      if (held) await new Promise<void>((next) => waiting.push(next));
      return take(input);
    },
  };
}

async function open(answer: (command: string, input: never) => unknown, graph: Graph = pair) {
  vi.stubGlobal('PointerEvent', MouseEvent);
  const invoke = backend(() => graph, withDetails(answer));
  render(<MemorySettings coreReady />);
  const surface = await screen.findByRole('application', { name: '记忆画布' });
  await waitFor(() =>
    expect(surface.closest('.memory-stage')?.hasAttribute('aria-busy')).toBe(false),
  );
  Object.assign(surface, { setPointerCapture: vi.fn() });
  const hit = vi.spyOn(drawing, 'hitNode').mockReturnValue(0);
  const drag = (from: [number, number], to: [number, number]) => {
    fireEvent.pointerDown(surface, { button: 0, clientX: from[0], clientY: from[1] });
    fireEvent.pointerMove(surface, { clientX: to[0], clientY: to[1] });
    fireEvent.pointerUp(surface, { button: 0, clientX: to[0], clientY: to[1] });
  };
  const menu = async (item: string) => {
    fireEvent.contextMenu(surface, { clientX: 0, clientY: 0 });
    fireEvent.click(await screen.findByRole('menuitem', { name: new RegExp(`^${item}`, 'u') }));
  };
  return { surface, drag, invoke, hit, menu };
}

test('a memory dragged again before the canvas heard of its new place starts from where it is shown', async () => {
  const saved = core();
  const { drag } = await open(saved.answer);
  drag([2, 1], [52, 31]);
  await waitFor(() => expect(saved.places).toEqual([[50, 30]]));
  await act(async () => {});
  // Taken hold of two pixels off its middle, as the first time.
  drag([52, 31], [72, 61]);
  await waitFor(() => expect(saved.places).toHaveLength(2));
  expect(saved.places[1]).toEqual([70, 60]);
  expect(screen.queryByRole('alert')).toBeNull();
});

test('a drag made while the one before is still being saved is saved after it', async () => {
  const saved = core();
  const { drag } = await open(saved.answer);
  saved.hold();
  drag([0, 0], [50, 30]);
  await act(async () => {});
  drag([50, 30], [80, 30]);
  await act(async () => saved.release());
  await waitFor(() =>
    expect(saved.places).toEqual([
      [50, 30],
      [80, 30],
    ]),
  );
  expect(screen.queryByRole('alert')).toBeNull();
});

test('a press without a move leaves a memory where it was dropped', async () => {
  const saved = core();
  const { surface, drag } = await open(saved.answer);
  drag([0, 0], [50, 30]);
  await waitFor(() => expect(saved.places).toHaveLength(1));
  await act(async () => {});
  fireEvent.pointerDown(surface, { button: 0, clientX: 50, clientY: 30 });
  fireEvent.pointerUp(surface, { button: 0, clientX: 50, clientY: 30 });
  drag([50, 30], [60, 30]);
  await waitFor(() => expect(saved.places[1]).toEqual([60, 30]));
});

test('a linked memory is pulled along and saved, and one undo puts both back', async () => {
  const saved = core();
  const { surface, drag } = await open(saved.answer);
  drag([0, 0], [-300, 0]);
  await waitFor(() => expect(saved.now.size).toBe(2));
  expect(saved.requests).toEqual([expect.arrayContaining(['构建约定', '测试约定'])]);
  expect(saved.now.get('构建约定')!.x).toBeCloseTo(-300);
  // The line between them is as long as before.
  expect(saved.now.get('测试约定')!.x).toBeGreaterThan(-300);
  expect(saved.now.get('测试约定')!.x).toBeLessThan(-200);
  fireEvent.keyDown(surface, { key: 'z', ctrlKey: true });
  await waitFor(() => expect(saved.now.size).toBe(0));
  expect(await screen.findByText('已撤销移动')).toBeTruthy();
  expect(saved.requests).toHaveLength(2);
});

const held: Graph = { ...pair, places: [{}, { placed: true, fixed: true }] };

test('a fixed memory is not pulled along, and stays fixed when it is dragged itself', async () => {
  const saved = core();
  const { drag, hit } = await open(saved.answer, held);
  drag([0, 0], [-300, 0]);
  await waitFor(() => expect(saved.requests).toEqual([['构建约定']]));
  // Its line to the fixed one lets it go no further.
  expect(saved.now.get('构建约定')!.x).toBeGreaterThan(-60);
  await act(async () => {});
  hit.mockReturnValue(1);
  drag([40, 0], [60, 10]);
  await waitFor(() => expect(saved.now.get('测试约定')).toEqual({ x: 60, y: 10, fixed: true }));
});

test('a memory is fixed where it is from its menu, and one undo lets it go', async () => {
  const saved = core();
  const { surface, menu } = await open(saved.answer);
  await menu('固定位置');
  expect(await screen.findByText('已固定位置，拖动相连的记忆时它不动')).toBeTruthy();
  expect(saved.now.get('构建约定')).toEqual({ x: 0, y: 0, fixed: true });
  fireEvent.keyDown(surface, { key: 'z', ctrlKey: true });
  expect(await screen.findByText('已撤销固定')).toBeTruthy();
  expect(saved.now.size).toBe(0);
});

test('an edit is shown without waiting for the next idle pull', async () => {
  const { invoke, menu } = await open(core().answer);
  const pulls = () => invoke.mock.calls.filter(([command]) => command === 'memory.canvas.pull');
  await waitFor(() => expect(pulls()).toHaveLength(2));
  await menu('固定位置');
  await waitFor(() => expect(pulls().length).toBeGreaterThan(2), { timeout: 500 });
});

test('a fixed memory is let go where it is, or put back where the layout has it', async () => {
  const saved = core();
  const { hit, menu } = await open(saved.answer, held);
  hit.mockReturnValue(1);
  await menu('取消固定位置');
  await waitFor(() => expect(saved.now.get('测试约定')).toEqual({ x: 40, y: 0, fixed: false }));
  await act(async () => {});
  await menu('放回自动位置');
  await waitFor(() => expect(saved.now.size).toBe(0));
  expect(screen.queryByRole('alert')).toBeNull();
});

test('the card shows whether a memory is fixed and changes it', async () => {
  const saved = core();
  const { surface, hit } = await open(saved.answer, held);
  hit.mockReturnValue(1);
  fireEvent.pointerDown(surface, { button: 0, clientX: 40, clientY: 0 });
  fireEvent.pointerUp(surface, { button: 0, clientX: 40, clientY: 0 });
  const pin = await screen.findByRole('button', { name: '固定位置' });
  expect(pin.getAttribute('aria-pressed')).toBe('true');
  fireEvent.click(pin);
  await waitFor(() => expect(saved.now.get('测试约定')).toEqual({ x: 40, y: 0, fixed: false }));
});

test('a drag Core does not take leaves the memory where it was', async () => {
  const saved = core();
  const { surface, drag } = await open(saved.answer);
  saved.refuse();
  drag([0, 0], [50, 30]);
  expect(await screen.findByRole('alert')).toBeTruthy();
  const shown = vi.spyOn(drawing, 'position');
  fireEvent.pointerDown(surface, { button: 0, clientX: 0, clientY: 0 });
  expect(shown.mock.results.at(-1)!.value).toMatchObject({ x: 0, y: 0 });
});

test('zooming with the wheel in the middle of a pan is not undone by the rest of the pan', async () => {
  const saved = core();
  const { surface, drag } = await open(saved.answer);
  const hit = vi.spyOn(drawing, 'hitNode').mockReturnValue(undefined);
  fireEvent.pointerDown(surface, { button: 0, clientX: 0, clientY: 0 });
  fireEvent.pointerMove(surface, { clientX: 10, clientY: 0 });
  // Twice as close, about the point under the pointer.
  for (let i = 0; i < 4; i++)
    fireEvent.wheel(surface, { clientX: 10, clientY: 0, deltaY: -Math.log(2) / 0.016 });
  fireEvent.pointerMove(surface, { clientX: 30, clientY: 0 });
  fireEvent.pointerUp(surface, { button: 0, clientX: 30, clientY: 0 });
  hit.mockReturnValue(0);
  drag([30, 0], [70, 0]);
  await waitFor(() => expect(saved.places).toHaveLength(1));
  expect(saved.places[0]![0]).toBeCloseTo(20);
});
