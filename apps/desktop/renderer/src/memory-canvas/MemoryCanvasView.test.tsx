import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import type { GraphNodeId } from '@aura/contracts/generated';
import { MemorySettings } from '../memory-settings/MemorySettings';
import { backend, memoryId, node, ok, pair, withDetails } from './memory-page.test-support';
import * as drawing from './render';

const projectId = 'ws_canvas';
const projectTitle = '画布里的项目';
const project: GraphNodeId = { kind: 'workspace', workspace_id: projectId };
const mode = '点击另一条记忆连线，按 Esc 取消';

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

const list = () => screen.findByRole('list', { name: '记忆列表' });
const toggleList = () => userEvent.click(screen.getByRole('button', { name: '列表' }));
const canvas = (name = '记忆画布') => screen.findByRole('application', { name });
const back = () => userEvent.click(screen.getByRole('button', { name: '返回全局记忆' }));
/** The folder of the Vault in view, as its button names it. */
const folder = (root: string) => ({ name: `打开目录 ${root}` });

const graph = (request: { workspace_id?: string | null }) =>
  request.workspace_id
    ? {
        nodes: [
          node({ kind: 'project', memory_id: memoryId(8), workspace_id: projectId }, '项目笔记'),
        ],
        links: [],
      }
    : { ...pair, nodes: [...pair.nodes, node(project, projectTitle)] };

async function enterProject() {
  const row = within(await list()).getByRole('button', { name: new RegExp(projectTitle, 'u') });
  await userEvent.click(row);
  await userEvent.click(screen.getByRole('button', { name: '进入项目记忆' }));
}

async function startLink() {
  await toggleList();
  await userEvent.click(within(await list()).getByRole('button', { name: /构建约定/u }));
  await userEvent.click(screen.getByRole('button', { name: '连线到另一条记忆' }));
  const surface = await canvas();
  await screen.findByText(mode);
  return surface;
}

test('a sidebar link command is consumed even after cancelling, switching project and remounting', async () => {
  vi.stubGlobal('PointerEvent', MouseEvent);
  const invoke = backend(graph, withDetails());
  render(<MemorySettings coreReady />);
  const surface = await startLink();
  Object.assign(surface, { setPointerCapture: vi.fn() });
  fireEvent.pointerDown(surface, { button: 0, pointerId: 1 });
  fireEvent.pointerUp(surface, { button: 0, pointerId: 1 });
  expect(screen.queryByText(mode)).toBeNull();
  await toggleList();
  await enterProject();
  await within(await list()).findByRole('button', { name: /项目笔记/u });
  await toggleList();
  await canvas('项目记忆画布');
  expect(screen.queryByText(mode)).toBeNull();
  await back();
  await canvas();
  expect(screen.queryByText(mode)).toBeNull();
  await toggleList();
  await toggleList();
  await canvas();
  expect(screen.queryByText(mode)).toBeNull();
  expect(invoke.mock.calls.some(([command]) => command === 'memory.canvas.wiki')).toBe(false);
});

test.each(['pointerCancel', 'lostPointerCapture'] as const)(
  '%s exits sidebar link mode',
  async (event) => {
    backend(graph, withDetails());
    render(<MemorySettings coreReady />);
    const surface = await startLink();
    fireEvent[event](surface, { pointerId: 1 });
    expect(screen.queryByText(mode)).toBeNull();
  },
);

test('Escape aborts an Alt drag before pointer release can write a link', async () => {
  vi.stubGlobal('PointerEvent', MouseEvent);
  const invoke = backend(graph, withDetails());
  render(<MemorySettings coreReady />);
  const surface = await canvas();
  await waitFor(() =>
    expect(surface.closest('.memory-stage')?.hasAttribute('aria-busy')).toBe(false),
  );
  Object.assign(surface, { setPointerCapture: vi.fn() });
  vi.spyOn(drawing, 'hitNode').mockReturnValueOnce(0).mockReturnValueOnce(1);
  fireEvent.pointerDown(surface, { button: 0, altKey: true });
  fireEvent.keyDown(surface, { key: 'Escape' });
  fireEvent.pointerUp(surface, { button: 0 });
  expect(invoke.mock.calls.some(([command]) => command === 'memory.canvas.wiki')).toBe(false);
});

const snapshot = (scope: 'global' | 'project', directory: string) =>
  ok({
    schema_version: 2,
    vaults: [
      {
        scope,
        directory,
        exists: true,
        rebuilding: false,
        valid: 2,
        invalid: 0,
        recent_changes: [],
      },
    ],
  });

test('the Vault card follows the canvas project and settings stay loaded while switching', async () => {
  const invoke = backend(graph, (command, input: { workspace_id: string | null }) =>
    command === 'memory.vaults.get'
      ? input.workspace_id
        ? snapshot('project', 'canvas-project-root')
        : snapshot('global', 'canvas-global-root')
      : undefined,
  );
  render(<MemorySettings coreReady />);
  await screen.findByRole('button', folder('canvas-global-root'));
  await userEvent.click(screen.getByRole('button', { name: '记忆设置' }));
  const drawer = screen.getByRole('complementary', { name: '记忆设置' });
  await within(drawer).findByRole('switch', { name: '自动标签' });
  await toggleList();
  await enterProject();
  await screen.findByRole('button', folder('canvas-project-root'));
  expect(within(drawer).queryByText('正在读取设置…')).toBeNull();
  await back();
  await screen.findByRole('button', folder('canvas-global-root'));
  expect(screen.queryByRole('button', folder('canvas-project-root'))).toBeNull();
  expect(invoke.mock.calls.filter(([method]) => method === 'memory.settings.get')).toHaveLength(1);
  expect(
    invoke.mock.calls
      .filter(([method]) => method === 'memory.vaults.get')
      .map(([, input]) => input),
  ).toEqual([{ workspace_id: null }, { workspace_id: projectId }, { workspace_id: null }]);
});

test('a late project Vault response is discarded after returning to the global view', async () => {
  let finish!: (value: ReturnType<typeof snapshot>) => void;
  const held = new Promise<ReturnType<typeof snapshot>>((resolve) => {
    finish = resolve;
  });
  const invoke = backend(graph, (command, input: { workspace_id: string | null }) =>
    command === 'memory.vaults.get'
      ? input.workspace_id === projectId
        ? held
        : snapshot('global', 'global-after-switch')
      : undefined,
  );
  render(<MemorySettings coreReady />);
  await screen.findByRole('button', folder('global-after-switch'));
  await toggleList();
  await enterProject();
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith('memory.vaults.get', { workspace_id: projectId }),
  );
  await back();
  await screen.findByRole('button', folder('global-after-switch'));
  await act(async () => finish(snapshot('project', 'discarded-project')));
  expect(screen.queryByRole('button', folder('discarded-project'))).toBeNull();
  expect(screen.getByRole('button', folder('global-after-switch'))).toBeTruthy();
});
