import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import type { GraphNodeId, GraphOpenRequest } from '@aura/contracts/generated';
import { MemorySettings } from '../memory-settings/MemorySettings';
import {
  backend,
  memoryId,
  node,
  ok,
  pair,
  refused,
  withDetails,
} from './memory-page.test-support';

const projectId = 'ws_canvas';
const project: GraphNodeId = { kind: 'workspace', workspace_id: projectId };
const graph = (request: GraphOpenRequest) =>
  request.workspace_id
    ? {
        nodes: [
          node({ kind: 'project', memory_id: memoryId(8), workspace_id: projectId }, '项目笔记'),
        ],
        links: [],
      }
    : { ...pair, nodes: [...pair.nodes, node(project, '画布里的项目')] };

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

const button = (name: string | RegExp) => screen.getByRole('button', { name });
const list = () => screen.findByRole('list', { name: '记忆列表' });
const row = async (name: RegExp) => within(await list()).findByRole('button', { name });

test('leaving the memory page and coming back changes nothing on it', async () => {
  const invoke = backend(graph, withDetails());
  const first = render(<MemorySettings coreReady />);
  await userEvent.click(button('列表'));
  await userEvent.click(await row(/构建约定/u));
  await screen.findByRole('complementary', { name: '记忆详情' });
  await userEvent.type(screen.getByRole('searchbox', { name: '搜索记忆' }), '约定');
  await userEvent.click(button('筛选'));
  await userEvent.click(screen.getByRole('switch', { name: '历史' }));
  await userEvent.click(button('记忆设置'));
  await userEvent.click(screen.getByRole('tab', { name: '快捷键' }));
  first.unmount();

  render(<MemorySettings coreReady />);
  expect((await row(/构建约定/u)).getAttribute('aria-current')).toBe('true');
  expect(screen.getByRole('complementary', { name: '记忆详情' })).toBeTruthy();
  expect(screen.getByRole<HTMLInputElement>('searchbox', { name: '搜索记忆' }).value).toBe('约定');
  expect(screen.getByRole('switch', { name: '历史' }).getAttribute('aria-checked')).toBe('true');
  expect(screen.getByRole('tab', { name: '快捷键' }).getAttribute('aria-selected')).toBe('true');
  const opened = invoke.mock.calls.filter(([command]) => command === 'memory.canvas.open');
  expect((opened.at(-1)![1] as GraphOpenRequest).filter?.history).toBe(true);
});

test('the project in view stays in view', async () => {
  backend(graph, withDetails());
  const first = render(<MemorySettings coreReady />);
  await userEvent.click(button('列表'));
  await userEvent.click(await row(/画布里的项目/u));
  await userEvent.click(button('进入项目记忆'));
  await row(/项目笔记/u);
  first.unmount();

  render(<MemorySettings coreReady />);
  await row(/项目笔记/u);
  expect(screen.getByRole('heading', { name: '画布里的项目' })).toBeTruthy();
});

test('a project that is gone by then gives way to the global memories', async () => {
  backend(graph, withDetails());
  const first = render(<MemorySettings coreReady />);
  await userEvent.click(button('列表'));
  await userEvent.click(await row(/画布里的项目/u));
  await userEvent.click(button('进入项目记忆'));
  await row(/项目笔记/u);
  first.unmount();

  backend(graph, (command, input: GraphOpenRequest) =>
    command === 'memory.canvas.open' && input.workspace_id
      ? refused('memory.invalid', 'workspace archived or offline')
      : undefined,
  );
  render(<MemorySettings coreReady />);
  await row(/构建约定/u);
  expect(screen.queryByRole('alert')).toBeNull();
});

test('what was being done for a moment does not come back: drawing a link, a menu, a message', async () => {
  backend(
    graph,
    withDetails((command) =>
      command === 'memory.canvas.visibility' ? ok({ changed: true, undo: null }) : undefined,
    ),
  );
  const first = render(<MemorySettings coreReady />);
  await userEvent.click(button('列表'));
  await userEvent.click(await row(/构建约定/u));
  await userEvent.click(button('连线到另一条记忆'));
  await screen.findByText('点击另一条记忆连线，按 Esc 取消');
  await userEvent.click(button('更多'));
  expect(screen.getByRole('menu')).toBeTruthy();
  first.unmount();

  render(<MemorySettings coreReady />);
  await screen.findByRole('complementary', { name: '记忆详情' });
  expect(screen.queryByText('点击另一条记忆连线，按 Esc 取消')).toBeNull();
  expect(screen.queryByRole('menu')).toBeNull();
});

test('a forgotten memory can still be brought back with Ctrl+Z after leaving the page', async () => {
  const undo = {
    action: 'restore',
    request: {
      vault: { scope: 'global', workspace_id: null },
      id: memoryId(1),
      expected_hash: 'h9',
    },
  };
  const invoke = backend(
    graph,
    withDetails((command) => (command === 'memory.vault.forget' ? ok({ undo }) : undefined)),
  );
  const first = render(<MemorySettings coreReady />);
  await userEvent.click(button('列表'));
  await userEvent.click(await row(/构建约定/u));
  await userEvent.click(button('遗忘这条记忆'));
  await userEvent.click(button('遗忘'));
  await waitFor(() => expect(button('撤销').hasAttribute('disabled')).toBe(false));
  first.unmount();

  render(<MemorySettings coreReady />);
  await row(/测试约定/u);
  fireEvent.click(button('撤销'));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('memory.vault.restore', undo.request));
});
