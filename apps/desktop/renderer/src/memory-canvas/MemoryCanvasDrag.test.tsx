import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import type { GraphNodeId, GraphOpenRequest, GraphPlaceRequest } from '@aura/contracts/generated';
import { MemorySettings } from '../memory-settings/MemorySettings';
import { nodeKey } from './graph-store';
import {
  at,
  backend,
  globalId,
  memoryId,
  node,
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

test('known pin revisions are isolated across global and project views', async () => {
  const projectId = 'ws_shared';
  const workspace: GraphNodeId = { kind: 'workspace', workspace_id: projectId };
  const shared = globalId(1);
  const projectNote: GraphNodeId = {
    kind: 'project',
    workspace_id: projectId,
    memory_id: memoryId(9),
  };
  const globalGraph: Graph = {
    nodes: [node(shared, '共享全局记忆'), node(workspace, '项目甲')],
    links: [],
  };
  const projectGraph: Graph = {
    nodes: [node(shared, '共享全局记忆'), node(projectNote, '项目私有记忆')],
    links: [],
  };
  const viewBySession = new Map<string, string>();
  const revisions = new Map<string, number>();
  const sentRevisions: Array<{ view: string; expected: string }> = [];
  const invoke = backend(
    (req: GraphOpenRequest) => (req.workspace_id ? projectGraph : globalGraph),
    withDetails((command, input: never) => {
      if (command === 'memory.canvas.open') {
        const req = input as GraphOpenRequest;
        const session = {
          subscription_id: `art_view_${viewBySession.size + 1}`,
          scope_epoch: '1',
        };
        viewBySession.set(session.subscription_id, req.workspace_id ?? 'global');
        // We return undefined to let backend track queue? No, handle open/pull here.
        return undefined;
      }
      if (command !== 'memory.canvas.place') return undefined;
      const req = input as GraphPlaceRequest;
      const view = viewBySession.get(req.session.subscription_id) ?? 'global';
      const answers = req.places.map((p) => {
        const key = `${view}:${nodeKey(p.node)}`;
        const current = revisions.get(key) ?? 0;
        sentRevisions.push({ view, expected: p.expected_pin_revision });
        if (p.expected_pin_revision !== String(current)) {
          throw new Error('conflict');
        }
        const next = current + 1;
        revisions.set(key, next);
        return {
          node: p.node,
          position: {
            ...at(p.at?.x ?? 0, p.at?.y ?? 0, `${next}`),
            placed: p.at !== null,
            fixed: p.fixed,
          },
        };
      });
      return ok({ session: req.session, places: answers });
    }),
  );
  // Capture the real session -> view mapping from backend's open calls.
  invoke.mockImplementation(async (command: string, input: never) => {
    if (command === 'memory.vaults.get') return ok({ schema_version: 2, vaults: [] });
    if (command === 'memory.settings.get' || command === 'memory.settings.update')
      return ok({ revision: 1, settings: { assist_recall: true }, issue: null });
    if (command === 'memory.canvas.hidden') return ok({ links: [] });
    if (command === 'memory.canvas.open') {
      const req = input as GraphOpenRequest;
      const id = `art_cross_${viewBySession.size + 1}`;
      viewBySession.set(id, req.workspace_id ?? 'global');
      return ok({ subscription_id: id, scope_epoch: '1' });
    }
    if (command === 'memory.canvas.pull') {
      const req = input as { session: { subscription_id: string; scope_epoch: string } };
      const view = viewBySession.get(req.session.subscription_id);
      if (!view) return ok({ envelopes: [], resync: null });
      const graph = view === 'global' ? globalGraph : projectGraph;
      const key = `${view}:${nodeKey(shared)}`;
      const rev = String(revisions.get(key) ?? 0);
      const alreadyPulled = viewBySession.get(`pulled:${req.session.subscription_id}`);
      if (alreadyPulled) return ok({ envelopes: [], resync: null });
      viewBySession.set(`pulled:${req.session.subscription_id}`, '1');
      const items = [
        ...graph.nodes.map((n) => ({ kind: 'put_node' as const, node: n })),
        ...graph.nodes.map((n, i) => ({
          kind: 'position' as const,
          id: n.id,
          expected_pin_revision: nodeKey(n.id) === nodeKey(shared) ? rev : '0',
          position: at(i * 120, 0, nodeKey(n.id) === nodeKey(shared) ? rev : '0'),
        })),
      ];
      return ok({
        resync: null,
        envelopes: [
          {
            session: req.session,
            payload: { kind: 'begin', item_count: items.length, pending: false },
            sequence: '1',
            base_graph_revision: null,
            graph_revision: '5',
            graph_generation: 'art_graph',
            layout_generation: 'art_layout',
            layout_revision: '5',
            schema_version: 2,
            snapshot_id: 'art_snapshot',
            transaction_id: `tx_${req.session.subscription_id}`,
          },
          {
            session: req.session,
            payload: { kind: 'chunk', items },
            sequence: '2',
            base_graph_revision: null,
            graph_revision: '5',
            graph_generation: 'art_graph',
            layout_generation: 'art_layout',
            layout_revision: '5',
            schema_version: 2,
            snapshot_id: 'art_snapshot',
            transaction_id: `tx_${req.session.subscription_id}`,
          },
          {
            session: req.session,
            payload: { kind: 'end', item_count: items.length },
            sequence: '3',
            base_graph_revision: null,
            graph_revision: '5',
            graph_generation: 'art_graph',
            layout_generation: 'art_layout',
            layout_revision: '5',
            schema_version: 2,
            snapshot_id: 'art_snapshot',
            transaction_id: `tx_${req.session.subscription_id}`,
          },
        ],
      });
    }
    if (command === 'memory.canvas.details') {
      const req = input as {
        node: GraphNodeId;
        session: { subscription_id: string; scope_epoch: string };
      };
      return withDetails()(command, { node: req.node, session: req.session } as never);
    }
    if (command === 'memory.canvas.place') {
      const req = input as GraphPlaceRequest;
      const view = viewBySession.get(req.session.subscription_id) ?? 'global';
      const valid = req.places.every(
        (p) => p.expected_pin_revision === String(revisions.get(`${view}:${nodeKey(p.node)}`) ?? 0),
      );
      for (const p of req.places) {
        sentRevisions.push({ view, expected: p.expected_pin_revision });
      }
      if (!valid) return refused('memory.canvas_pin_conflict', '位置已变');
      const answers = req.places.map((p) => {
        const key = `${view}:${nodeKey(p.node)}`;
        const next = (revisions.get(key) ?? 0) + 1;
        revisions.set(key, next);
        return {
          node: p.node,
          position: {
            ...at(p.at?.x ?? 0, p.at?.y ?? 0, `${next}`),
            placed: p.at !== null,
            fixed: p.fixed,
          },
        };
      });
      return ok({ session: req.session, places: answers });
    }
    return ok(null);
  });

  vi.stubGlobal('PointerEvent', MouseEvent);
  render(<MemorySettings coreReady />);
  const globalCanvas = await screen.findByRole('application', { name: '记忆画布' });
  await waitFor(() =>
    expect(globalCanvas.closest('.memory-stage')?.hasAttribute('aria-busy')).toBe(false),
  );
  Object.assign(globalCanvas, { setPointerCapture: vi.fn() });
  const hit = vi.spyOn(drawing, 'hitNode').mockReturnValue(0);

  // Drag shared node in global view -> rev becomes 1.
  fireEvent.pointerDown(globalCanvas, { button: 0, clientX: 0, clientY: 0 });
  fireEvent.pointerMove(globalCanvas, { clientX: 40, clientY: 20 });
  fireEvent.pointerUp(globalCanvas, { button: 0, clientX: 40, clientY: 20 });
  await waitFor(() => expect(sentRevisions).toEqual([{ view: 'global', expected: '0' }]));
  expect(screen.queryByRole('alert')).toBeNull();

  // Switch to project view via list -> enter project.
  await userEvent.click(screen.getByRole('button', { name: '列表' }));
  const list = await screen.findByRole('list', { name: '记忆列表' });
  await userEvent.click(within(list).getByRole('button', { name: /项目甲/u }));
  await userEvent.click(screen.getByRole('button', { name: '进入项目记忆' }));
  await waitFor(() => expect(screen.getByRole('heading', { name: '项目甲' })).toBeTruthy());
  await userEvent.click(screen.getByRole('button', { name: '列表' }));

  const projectCanvas = await screen.findByRole('application', { name: '项目记忆画布' });
  await waitFor(() =>
    expect(projectCanvas.closest('.memory-stage')?.hasAttribute('aria-busy')).toBe(false),
  );
  Object.assign(projectCanvas, { setPointerCapture: vi.fn() });
  hit.mockReturnValue(0);

  // Immediately drag the same shared global node in project view -> must send rev 0, not 1!
  fireEvent.pointerDown(projectCanvas, { button: 0, clientX: 0, clientY: 0 });
  fireEvent.pointerMove(projectCanvas, { clientX: 50, clientY: 10 });
  fireEvent.pointerUp(projectCanvas, { button: 0, clientX: 50, clientY: 10 });
  await waitFor(() =>
    expect(sentRevisions).toEqual([
      { view: 'global', expected: '0' },
      { view: projectId, expected: '0' },
    ]),
  );
  expect(screen.queryByRole('alert')).toBeNull();

  // Return to global view -> global revision must still be 1.
  await userEvent.click(screen.getByRole('button', { name: '返回全局记忆' }));
  const backGlobal = await screen.findByRole('application', { name: '记忆画布' });
  await waitFor(() =>
    expect(backGlobal.closest('.memory-stage')?.hasAttribute('aria-busy')).toBe(false),
  );
  Object.assign(backGlobal, { setPointerCapture: vi.fn() });
  hit.mockReturnValue(0);
  fireEvent.pointerDown(backGlobal, { button: 0, clientX: 0, clientY: 0 });
  fireEvent.pointerMove(backGlobal, { clientX: 60, clientY: 20 });
  fireEvent.pointerUp(backGlobal, { button: 0, clientX: 60, clientY: 20 });
  await waitFor(() =>
    expect(sentRevisions).toEqual([
      { view: 'global', expected: '0' },
      { view: projectId, expected: '0' },
      { view: 'global', expected: '1' },
    ]),
  );
  expect(screen.queryByRole('alert')).toBeNull();
});

test('a transient canvas busy error keeps the cached pin revision for the next drag', async () => {
  const saved = core();
  let failBusyOnce = false;
  const seenExpected: string[] = [];
  const { drag } = await open(async (command, input: never) => {
    if (command !== 'memory.canvas.place') return undefined;
    const req = input as GraphPlaceRequest;
    seenExpected.push(req.places[0]!.expected_pin_revision);
    if (failBusyOnce) {
      failBusyOnce = false;
      return refused('memory.canvas_busy', '记忆库正忙');
    }
    return saved.answer(command, input);
  });

  // First drag advances revision 0 -> 1.
  drag([0, 0], [40, 20]);
  await waitFor(() => expect(saved.places).toHaveLength(1));
  expect(seenExpected).toEqual(['0']);

  // Second drag before pull hits transient busy error.
  failBusyOnce = true;
  drag([40, 20], [70, 20]);
  expect(await screen.findByRole('alert')).toBeTruthy();
  expect(seenExpected).toEqual(['0', '1']);

  // Third drag still sends cached revision 1 instead of reverting to stale 0.
  drag([40, 20], [80, 30]);
  await waitFor(() => expect(saved.places).toHaveLength(2));
  expect(seenExpected).toEqual(['0', '1', '1']);
  expect(screen.queryByRole('alert')).toBeNull();
});

test('reset positions button clears all placed nodes and supports one-step undo', async () => {
  const saved = core();
  const bothPlaced: Graph = {
    ...pair,
    places: [
      { x: 180, y: 120, placed: true, fixed: true },
      { x: -160, y: 90, placed: true, fixed: false },
    ],
  };
  const { surface } = await open(saved.answer, bothPlaced);
  const reset = screen.getByRole('button', { name: '重置位置' });
  expect(reset.hasAttribute('disabled')).toBe(false);

  const captured: GraphPlaceRequest[] = [];
  const spy = vi.spyOn(window.aura.v1.memory, 'invoke');
  spy.mockImplementationOnce(async (command, input) => {
    captured.push(input as GraphPlaceRequest);
    const answer = await saved.answer(command, input as never);
    return answer as Awaited<ReturnType<typeof window.aura.v1.memory.invoke>>;
  });
  fireEvent.click(reset);
  expect(await screen.findByText('已重置位置，可按 Ctrl+Z 撤销')).toBeTruthy();
  expect(captured).toHaveLength(1);
  expect(captured[0]!.places.map((p) => ({ at: p.at, fixed: p.fixed }))).toEqual([
    { at: null, fixed: false },
    { at: null, fixed: false },
  ]);

  // One Ctrl+Z restores both positions.
  fireEvent.keyDown(surface, { key: 'z', ctrlKey: true });
  expect(await screen.findByText('已撤销重置位置')).toBeTruthy();
  await waitFor(() => expect(saved.now.size).toBe(2));
  expect(saved.now.get('构建约定')).toEqual({ x: 180, y: 120, fixed: true });
  expect(saved.now.get('测试约定')).toEqual({ x: -160, y: 90, fixed: false });
});

test('toolbar stays compact at rest and expands on search or panel open', async () => {
  await open(core().answer);
  const reset = screen.getByRole('button', { name: '重置位置' });
  expect(reset.hasAttribute('disabled')).toBe(true);
  const toolbar = reset.closest('.memory-tools')!;
  expect(toolbar.hasAttribute('data-expanded')).toBe(false);

  const search = screen.getByRole('searchbox', { name: '搜索记忆' });
  await userEvent.type(search, '构建');
  expect(toolbar.hasAttribute('data-expanded')).toBe(true);

  await userEvent.clear(search);
  expect(toolbar.hasAttribute('data-expanded')).toBe(false);

  await userEvent.click(screen.getByRole('button', { name: '筛选' }));
  expect(toolbar.hasAttribute('data-expanded')).toBe(true);
});
