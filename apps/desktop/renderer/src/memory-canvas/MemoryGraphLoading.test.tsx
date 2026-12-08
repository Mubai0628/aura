import { act, cleanup, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import type { GraphOpenRequest, GraphSession, GraphTag } from '@aura/contracts/generated';
import { MemorySettings } from '../memory-settings/MemorySettings';
import {
  backend,
  envelopes,
  globalId,
  link,
  node,
  ok,
  refused,
  withDetails,
  type Graph,
} from './memory-page.test-support';

// How the canvas opens: a first snapshot drawn before it ends (N12-16), and a filter on an
// automatic tag that Core says has expired (N12-17).

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

const pulls = (invoke: ReturnType<typeof backend>) =>
  invoke.mock.calls.filter(([command]) => command === 'memory.canvas.pull').length;

test('an expired automatic tag stops the canvas asking again and can be cleared', async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime });
  const tag: GraphTag = { id: 'automatic:7:2', label: '构建与测试', source: 'automatic' };
  const graph: Graph = {
    nodes: [node(globalId(1), '构建约定', { tags: [tag] }), node(globalId(2), '测试约定')],
    links: [],
  };
  let tagged = false;
  const invoke = backend(
    (request: GraphOpenRequest) => {
      tagged = !!request.filter?.tag_id;
      return graph;
    },
    (command) =>
      command === 'memory.canvas.pull' && tagged
        ? refused('memory.canvas_tag_expired', '这个自动标签已经过期，请清除筛选或改选当前的标签。')
        : undefined,
  );
  render(<MemorySettings coreReady />);
  await user.click(await screen.findByRole('button', { name: '列表' }));
  await screen.findByRole('list', { name: '记忆列表' });
  await user.click(screen.getByRole('button', { name: '筛选' }));
  await user.selectOptions(screen.getByRole('combobox', { name: '标签' }), tag.id);

  expect(await screen.findByText(/这个自动标签已经过期/u)).toBeTruthy();
  // The tag keeps the name Core gave it and says it expired; it is not passed off as the user's.
  expect(screen.getByRole('option', { name: '构建与测试（自动，已过期）' })).toBeTruthy();
  const asked = pulls(invoke);
  await act(() => vi.advanceTimersByTimeAsync(10_000));
  expect(pulls(invoke)).toBe(asked);

  await user.click(screen.getByRole('button', { name: '清除标签筛选' }));
  await screen.findByRole('button', { name: /测试约定/u });
  expect(screen.queryByText(/这个自动标签已经过期/u)).toBeNull();
  const opens = invoke.mock.calls.filter(([command]) => command === 'memory.canvas.open');
  expect((opens.at(-1)![1] as GraphOpenRequest).filter?.tag_id).toBeNull();
});

test('a first snapshot is drawn once its layout is in, and edits wait for the commit', async () => {
  const graph: Graph = {
    nodes: [
      node(globalId(1), '构建约定', { content_hash: 'h1' }),
      node(globalId(2), '测试约定', { content_hash: 'h2' }),
      node(globalId(3), '发布步骤', { content_hash: 'h3' }),
    ],
    links: [
      link(globalId(1), globalId(2), ['association'], { display_tier: 1 }),
      link(globalId(2), globalId(3), ['association'], { display_tier: 3 }),
    ],
  };
  let release = () => {};
  const rest = new Promise<void>((resolve) => {
    release = resolve;
  });
  let pulled = 0;
  const invoke = backend(
    () => graph,
    withDetails(async (command, input: { session?: GraphSession }) => {
      if (command !== 'memory.canvas.pull') return undefined;
      // Three nodes, their positions and the first link, then the last link and the end.
      const all = envelopes(input.session!, graph, 7);
      pulled += 1;
      if (pulled === 1) return ok({ envelopes: all.slice(0, 2), resync: null });
      if (pulled === 2) {
        await rest;
        return ok({ envelopes: all.slice(2), resync: null });
      }
      return ok({ envelopes: [], resync: null });
    }),
  );
  render(<MemorySettings coreReady />);
  expect(await screen.findByText(/已先画出记忆，其余的线还在读取（87%）/u)).toBeTruthy();
  await userEvent.click(screen.getByRole('button', { name: '列表' }));
  const list = await screen.findByRole('list', { name: '记忆列表' });
  expect(within(list).getAllByRole('button')).toHaveLength(3);

  await userEvent.click(within(list).getByRole('button', { name: /构建约定/u }));
  const panel = await screen.findByRole('complementary', { name: '记忆详情' });
  await userEvent.click(within(panel).getByRole('button', { name: '遗忘这条记忆' }));
  await userEvent.click(
    within(await screen.findByRole('dialog')).getByRole('button', { name: '遗忘' }),
  );
  expect(await screen.findByText('画布还在读取，稍后再试。')).toBeTruthy();
  expect(invoke.mock.calls.some(([command]) => command === 'memory.vault.forget')).toBe(false);

  release();
  await waitFor(() => expect(screen.queryByText(/已先画出记忆/u)).toBeNull());
  expect(screen.queryByText('正在打开记忆画布…')).toBeNull();
});
