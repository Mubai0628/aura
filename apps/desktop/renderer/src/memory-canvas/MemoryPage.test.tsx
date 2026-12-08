import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import type { GraphNodeId, GraphOpenRequest, GraphSession } from '@aura/contracts/generated';
import { MemorySettings } from '../memory-settings/MemorySettings';
import {
  backend,
  details,
  globalId,
  link,
  memoryId,
  node,
  ok,
  pair,
  refused,
} from './memory-page.test-support';

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

test('a memory chosen in the list opens its details, and 常驻 writes against its hash', async () => {
  const invoke = backend(
    () => pair,
    (command, input: { node: GraphNodeId; session: GraphSession }) =>
      command === 'memory.canvas.details'
        ? ok(details(input.node, input.session))
        : command === 'memory.vault.standing.set'
          ? ok({})
          : undefined,
  );
  render(<MemorySettings coreReady />);
  await userEvent.click(await screen.findByRole('button', { name: '列表' }));
  const list = await screen.findByRole('list', { name: '记忆列表' });
  await userEvent.click(within(list).getByRole('button', { name: /构建约定/u }));
  const panel = await screen.findByRole('complementary', { name: '记忆详情' });
  expect(within(panel).getByRole('heading', { name: '构建约定' })).toBeTruthy();
  expect(within(panel).getByRole('button', { name: '测试约定' })).toBeTruthy();
  await userEvent.click(await within(panel).findByRole('switch', { name: '常驻 rules/build.md' }));
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith('memory.vault.standing.set', {
      vault: { scope: 'global', workspace_id: null },
      id: memoryId(1),
      expected_hash: 'h1',
      enabled: true,
    }),
  );
  expect(
    within(panel).getByRole('switch', { name: '常驻 rules/build.md' }).getAttribute('aria-checked'),
  ).toBe('true');
});

test('search counts matches on the page and Enter moves to the next one', async () => {
  backend(
    () => pair,
    (command, input: { node: GraphNodeId; session: GraphSession }) =>
      command === 'memory.canvas.details' ? ok(details(input.node, input.session)) : undefined,
  );
  render(<MemorySettings coreReady />);
  await userEvent.click(await screen.findByRole('button', { name: '列表' }));
  await screen.findByRole('list', { name: '记忆列表' });
  const search = screen.getByRole('searchbox', { name: '搜索记忆' });
  await userEvent.type(search, '测试');
  expect(screen.getByText('1 条')).toBeTruthy();
  const list = screen.getByRole('list', { name: '记忆列表' });
  expect(within(list).getAllByRole('button')).toHaveLength(1);
  await userEvent.type(search, '{Enter}');
  const panel = await screen.findByRole('complementary', { name: '记忆详情' });
  expect(within(panel).getByRole('heading', { name: '测试约定' })).toBeTruthy();
  await userEvent.clear(search);
  await userEvent.type(search, '没有这条');
  expect(screen.getByText('没有匹配')).toBeTruthy();
});

test('Enter walks the matches in title order, numbers by value, and wraps around', async () => {
  backend(
    () => ({
      nodes: [
        node(globalId(1), '笔记 23'),
        node(globalId(2), '笔记 30'),
        node(globalId(3), '笔记 3'),
        node(globalId(4), '笔记 4'),
      ],
      links: [],
    }),
    (command, input: { node: GraphNodeId; session: GraphSession }) =>
      command === 'memory.canvas.details' ? ok(details(input.node, input.session)) : undefined,
  );
  render(<MemorySettings coreReady />);
  await userEvent.click(await screen.findByRole('button', { name: '列表' }));
  const list = await screen.findByRole('list', { name: '记忆列表' });
  // Choosing a memory that is not a match leaves Enter to start from the first match.
  await userEvent.click(within(list).getByRole('button', { name: /笔记 4/u }));
  const search = screen.getByRole('searchbox', { name: '搜索记忆' });
  await userEvent.type(search, '笔记 3');
  expect(screen.getByText('3 条')).toBeTruthy();
  const seen: string[] = [];
  for (let step = 0; step < 4; step++) {
    await userEvent.type(search, '{Enter}');
    const panel = await screen.findByRole('complementary', { name: '记忆详情' });
    seen.push(within(panel).getByRole('heading', { level: 4 }).textContent ?? '');
  }
  expect(seen).toEqual(['笔记 3', '笔记 23', '笔记 30', '笔记 3']);
});

test('a project circle opens that project view, and the back button returns to the global view', async () => {
  const workspace: GraphNodeId = { kind: 'workspace', workspace_id: 'ws_alpha' };
  const invoke = backend((request) =>
    request.workspace_id
      ? {
          nodes: [
            node(
              { kind: 'project', memory_id: memoryId(9), workspace_id: 'ws_alpha' },
              '项目里的记忆',
            ),
          ],
          links: [],
        }
      : {
          nodes: [node(globalId(1), '构建约定'), node(workspace, '项目 Alpha')],
          links: [link(globalId(1), workspace, ['association'], { aggregate: 3 })],
        },
  );
  render(<MemorySettings coreReady />);
  await userEvent.click(await screen.findByRole('button', { name: '列表' }));
  const list = await screen.findByRole('list', { name: '记忆列表' });
  await userEvent.click(within(list).getByRole('button', { name: /项目 Alpha/u }));
  const panel = await screen.findByRole('complementary', { name: '项目' });
  await userEvent.click(within(panel).getByRole('button', { name: '进入项目记忆' }));
  await screen.findByRole('button', { name: /项目里的记忆/u });
  expect(invoke).toHaveBeenCalledWith(
    'memory.canvas.open',
    expect.objectContaining({ workspace_id: 'ws_alpha' }),
  );
  expect(screen.getByRole('heading', { name: '项目 Alpha' })).toBeTruthy();
  await userEvent.click(screen.getByRole('button', { name: '返回全局记忆' }));
  await screen.findByRole('button', { name: /构建约定/u });
  const opens = invoke.mock.calls.filter(([command]) => command === 'memory.canvas.open');
  expect(opens.map(([, input]) => (input as GraphOpenRequest).workspace_id)).toEqual([
    null,
    'ws_alpha',
    null,
  ]);
});

test('the gear opens the settings drawer; association switches save, and hidden lines restore', async () => {
  const hidden = { a: globalId(1), b: globalId(2) };
  const invoke = backend(
    () => pair,
    (command) => (command === 'memory.canvas.hidden' ? ok({ links: [hidden] }) : undefined),
  );
  render(<MemorySettings coreReady />);
  const gear = await screen.findByRole('button', { name: '记忆设置' });
  await userEvent.click(gear);
  expect(gear.getAttribute('aria-expanded')).toBe('true');
  const drawer = screen.getByRole('complementary', { name: '记忆设置' });
  await userEvent.click(within(drawer).getByRole('switch', { name: '自动标签' }));
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith('memory.settings.update', {
      expected_revision: 1,
      settings: {
        assist_recall: true,
        global_auto_recall: true,
        native_association: { auto_tags: true },
      },
    }),
  );
  await userEvent.click(
    within(screen.getByRole('complementary', { name: '记忆设置' })).getByRole('tab', {
      name: '隐藏线',
    }),
  );
  await userEvent.click(await screen.findByRole('checkbox', { name: '构建约定 与 测试约定' }));
  await userEvent.click(screen.getByRole('button', { name: '恢复选中的隐藏线' }));
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith('memory.canvas.visibility', {
      workspace_id: null,
      link: hidden,
      hidden: false,
    }),
  );
  await userEvent.click(gear);
  expect(screen.queryByRole('complementary', { name: '记忆设置' })).toBeNull();
});

test('settings changed one after another are saved in turn, each against the newest revision', async () => {
  let revision = 1;
  let settings = {};
  const invoke = backend(
    () => pair,
    (command, input: { settings: object }) => {
      if (command === 'memory.settings.get') return ok({ revision, settings, issue: null });
      if (command !== 'memory.settings.update') return undefined;
      settings = input.settings;
      return ok({ revision: ++revision, settings, issue: null });
    },
  );
  render(<MemorySettings coreReady />);
  await userEvent.click(await screen.findByRole('button', { name: '记忆设置' }));
  fireEvent.click(await screen.findByRole('switch', { name: '自动标签' }));
  fireEvent.click(screen.getByRole('switch', { name: '辅助召回' }));
  fireEvent.click(screen.getByRole('radio', { name: '照常写入' }));
  // What was changed shows before Core has answered.
  expect(screen.getByRole('switch', { name: '自动标签' }).getAttribute('aria-checked')).toBe(
    'true',
  );
  await waitFor(() =>
    expect(settings).toEqual({
      assist_recall: false,
      global_auto_recall: true,
      native_association: { auto_tags: true, similar_memory_policy: 'annotate_write' },
    }),
  );
  const revisions = invoke.mock.calls.flatMap(([command, input]) =>
    command === 'memory.settings.update'
      ? [(input as { expected_revision: number }).expected_revision]
      : [],
  );
  expect(revisions).toEqual(revisions.map((_, i) => i + 1));
});

test('a setting that is refused goes back to what it was', async () => {
  backend(
    () => pair,
    (command) =>
      command === 'memory.settings.update'
        ? refused('memory.settings_conflict', '设置已经变化')
        : undefined,
  );
  render(<MemorySettings coreReady />);
  await userEvent.click(await screen.findByRole('button', { name: '记忆设置' }));
  const tags = await screen.findByRole('switch', { name: '自动标签' });
  await userEvent.click(tags);
  expect(await screen.findByText(/记忆设置没有保存/u)).toBeTruthy();
  await waitFor(() => expect(tags.getAttribute('aria-checked')).toBe('false'));
});

test('the gear is a round pixel disc, and so is each ball the legend explains', async () => {
  backend(() => pair);
  render(<MemorySettings coreReady />);
  const gear = await screen.findByRole('button', { name: '记忆设置' });
  const disc = gear.querySelector('svg.memory-gear-disc');
  expect(disc?.getAttribute('viewBox')).toBe('0 0 16 16');
  expect(disc?.getAttribute('shape-rendering')).toBe('crispEdges');
  await userEvent.click(screen.getByRole('button', { name: '图例' }));
  const legend = screen.getByRole('region', { name: '图例' });
  expect(legend.querySelectorAll('svg.memory-legend-disc')).toHaveLength(6);
});
