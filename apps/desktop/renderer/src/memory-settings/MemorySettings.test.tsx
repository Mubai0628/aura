import { act, cleanup, render, renderHook, screen, within, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import type {
  MemoryDesktopSnapshot,
  MemorySettingsSnapshot,
  MemorySettingsUpdate,
} from '@aura/contracts/generated';
import { MemorySettings } from './MemorySettings';
import { useMemory } from './useMemory';
import { dayTime } from '../ui/dates';
import { backend, node } from '../memory-canvas/memory-page.test-support';

function withProject(invoke: (command: string, input: never) => unknown) {
  return backend(
    () => ({
      nodes: [node({ kind: 'workspace', workspace_id: 'workspace-test' }, '样本项目')],
      links: [],
    }),
    (command, input) => (command.startsWith('memory.canvas.') ? undefined : invoke(command, input)),
  );
}

async function projectCard() {
  await userEvent.click(screen.getByRole('button', { name: '列表' }));
  const list = await screen.findByRole('list', { name: '记忆列表' });
  await userEvent.click(within(list).getByRole('button', { name: /样本项目/u }));
  await userEvent.click(screen.getByRole('button', { name: '进入项目记忆' }));
  return screen.findByRole('region', { name: '项目记忆' });
}

/** Chooses something from the Vault card's 更多 menu. */
async function choose(card: HTMLElement, action: string) {
  await userEvent.click(within(card).getByRole('button', { name: '更多' }));
  await userEvent.click(await screen.findByRole('menuitem', { name: action }));
}

const configuration: MemorySettingsSnapshot = {
  revision: 1,
  settings: { assist_recall: true },
  issue: null,
};
const snapshot: MemoryDesktopSnapshot = {
  vaults: [
    {
      scope: 'global',
      directory: 'C:/TEMP/global',
      exists: false,
      valid: 0,
      invalid: 0,
      rebuilding: false,
      watcher_error: null,
      schema_version: 2,
      recent_changes: [],
    },
    {
      scope: 'project',
      directory: 'C:/TEMP/project/.memories',
      exists: true,
      valid: 2,
      invalid: 1,
      rebuilding: false,
      watcher_error: null,
      schema_version: 2,
      recent_changes: [],
    },
  ],
  schema_version: 2,
};
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});
test('settings shows real counts, validates, previews before repair, exports and saves with revision', async () => {
  let stored = configuration;
  const invoke = withProject(async (command: string, input: MemorySettingsUpdate) => {
    if (command === 'memory.vaults.get') return { ok: true, value: snapshot };
    if (command === 'memory.settings.update')
      stored = { ...stored, revision: (stored.revision ?? 0) + 1, settings: input.settings };
    if (command === 'memory.settings.get' || command === 'memory.settings.update')
      return { ok: true, value: stored };
    if (command === 'memory.vault.validate')
      return {
        ok: true,
        value: {
          valid: 2,
          invalid: [{ path: 'rules/bad.md', reason: 'invalid UTF-8, frontmatter or scope' }],
          rebuilding: false,
        },
      };
    if (command === 'memory.vault.repair.preview')
      return {
        ok: true,
        value: {
          preview_token: 'bound',
          changes: [
            {
              path: 'rules/bad.md',
              title: '灯罩规格',
              expected_hash: 'old',
              proposed_hash: 'new',
              changes: ['补充 ID', '补全 created_at（按修复时间占位）'],
            },
          ],
          manual: [{ path: 'rules/binary.md', reason: '不是 UTF-8 文本' }],
          rebuild_index: true,
        },
      };
    if (command === 'memory.vault.repair.apply') return { ok: true, value: { applied: true } };
    return { ok: true, value: { completed: true, message: '已完成' } };
  });
  render(<MemorySettings coreReady />);
  const global = await screen.findByRole('region', { name: '全局记忆' });
  // No explanations of retention or export limits.
  expect(screen.queryByText(/超出保留天数|ZIP 包含完整 Vault/u)).toBeNull();
  expect(
    (within(global).getByRole('button', { name: '打开目录 C:/TEMP/global' }) as HTMLButtonElement)
      .disabled,
  ).toBe(true);
  const project = await projectCard();
  expect(within(project).getByText('2')).toBeTruthy();
  expect(within(project).getByText('1 个无效文件')).toBeTruthy();
  expect(screen.queryByRole('button', { name: '应用此预览' })).toBeNull();
  await choose(project, '校验');
  const found = await screen.findByRole('dialog', { name: '校验结果' });
  expect(within(found).getByText('不是 UTF-8 文本，或属性、范围不对')).toBeTruthy();
  await userEvent.click(within(found).getByRole('button', { name: '关闭' }));
  await choose(project, '预览修复');
  await screen.findByText('补充 ID', { exact: false });
  expect(screen.getByText(/created_at（按修复时间占位）/u)).toBeTruthy();
  const listed = screen.getByRole('list', { name: '会修改的文件' });
  expect(within(listed).getByText('灯罩规格')).toBeTruthy();
  expect(within(listed).getByText('rules/bad.md')).toBeTruthy();
  expect(screen.getByText('rules/binary.md')).toBeTruthy();
  expect(invoke.mock.calls.filter((call) => call[0] === 'memory.vault.repair.apply')).toHaveLength(
    0,
  );
  await userEvent.click(screen.getByRole('button', { name: '应用此预览' }));
  await screen.findByText('修复已应用');
  // The memory settings sit behind the gear.
  await userEvent.click(screen.getByRole('button', { name: '记忆设置' }));
  const assist = await screen.findByRole('switch', { name: '辅助召回' });
  expect(assist.getAttribute('aria-checked')).toBe('true');
  await userEvent.click(assist);
  const globalRecall = screen.getByRole('switch', { name: '自动带上全局记忆' });
  expect(globalRecall.getAttribute('aria-checked')).toBe('true');
  await userEvent.click(globalRecall);
  expect(globalRecall.getAttribute('aria-checked')).toBe('false');
  expect(screen.queryByRole('switch', { name: '任务完成后自动整理记忆' })).toBeNull();
  expect(screen.queryByRole('spinbutton', { name: '事件保留天数' })).toBeNull();
  await waitFor(() =>
    expect(stored.settings).toEqual({ assist_recall: false, global_auto_recall: false }),
  );
  await waitFor(() => expect(screen.queryByText('正在读取记忆…')).toBeNull());
  await choose(screen.getByRole('region', { name: '项目记忆' }), '导出 ZIP');
  await screen.findByText('已完成');
  expect(screen.queryByRole('textbox')).toBeNull();
});

test.each([
  ['memory.recall_busy', '索引正忙', '稍后重试'],
  ['memory.embedding_uncalibrated', '尚未标定', '请选择已标定的嵌入模型'],
  ['memory.embedding_worker_unverified', '未通过发布校验', '请修复或重新安装 Aura'],
])(
  'the Vault shows %s, its local time, and the next step until it clears',
  async (code, message, action) => {
    const at = '2026-11-28T08:09:10Z';
    const failed = {
      ...snapshot,
      vaults: [
        snapshot.vaults[0]!,
        {
          ...snapshot.vaults[1]!,
          last_recall_failure: { code, at },
        },
      ],
    };
    let current = failed as MemoryDesktopSnapshot;
    withProject(async (command: string) =>
      command === 'memory.vaults.get'
        ? { ok: true, value: current }
        : { ok: true, value: configuration },
    );
    render(<MemorySettings coreReady />);
    const project = await projectCard();
    const reason = within(project).getByRole('status');
    expect(reason.textContent).toContain(message);
    expect(reason.textContent).toContain(action);
    const time = reason.querySelector('time');
    expect(time?.dateTime).toBe(at);
    expect(time?.textContent).toBe(dayTime(at));
    expect(screen.queryByRole('region', { name: '全局记忆' })).toBeNull();
    current = snapshot;
    await choose(project, '刷新记忆状态');
    const refreshed = await screen.findByRole('region', { name: '项目记忆' });
    expect(within(refreshed).queryByText(new RegExp(message, 'u'))).toBeNull();
  },
);
test('late data from a previous workspace cannot replace the current Vault', async () => {
  let oldResolve!: (value: unknown) => void;
  const invoke = vi.fn((command: string, input: { workspace_id?: string }) => {
    if (command === 'memory.settings.get')
      return Promise.resolve({ ok: true, value: configuration });
    if (input.workspace_id === 'first')
      return new Promise((resolve) => {
        oldResolve = resolve;
      });
    return Promise.resolve({
      ok: true,
      value: {
        ...snapshot,
        vaults: [{ ...snapshot.vaults[1], directory: 'C:/TEMP/second/.memories' }],
      },
    });
  });
  vi.stubGlobal('aura', { v1: { memory: { invoke } } });
  const ui = renderHook(({ view }) => useMemory(true, view), { initialProps: { view: 'first' } });
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith('memory.vaults.get', { workspace_id: 'first' }),
  );
  ui.rerender({ view: 'second' });
  await waitFor(() =>
    expect(ui.result.current.snapshot?.vaults[0]?.directory).toBe('C:/TEMP/second/.memories'),
  );
  await act(async () => oldResolve({ ok: true, value: snapshot }));
  expect(ui.result.current.snapshot?.vaults[0]?.directory).toBe('C:/TEMP/second/.memories');
});
test('recent changes say what happened and who did it, in local time', async () => {
  const at = '2026-10-16T02:03:04Z';
  const change = { id: null, session_id: null, turn_id: null, before_hash: null, at };
  const changed: MemoryDesktopSnapshot = {
    vaults: [
      {
        ...snapshot.vaults[1]!,
        recent_changes: [
          {
            ...change,
            session_id: 'ses_01J00000000000000000000000',
            before_hash: 'b'.repeat(64),
            path: 'rules/a.md',
            action: 'interrupted_undo',
            actor: 'recovery',
            after_hash: 'a',
            title: '构建约定',
          },
          {
            ...change,
            path: 'rules/b.md',
            action: 'external_edit',
            actor: 'external',
            after_hash: 'c',
            title: '',
          },
        ],
      },
    ],
    schema_version: 2,
  };
  withProject(async (command: string) =>
    command === 'memory.vaults.get'
      ? { ok: true, value: changed }
      : command === 'memory.vault.timeline'
        ? { ok: false, error: { code: 'memory.index_failed', message: 'index failed' } }
        : { ok: true, value: configuration },
  );
  render(<MemorySettings coreReady />);
  await choose(await projectCard(), '最近修改与时间线');
  const timeline = await screen.findByRole('dialog', { name: '最近修改与时间线' });
  // The changes Core reported with the Vault stay readable when the timeline itself is not.
  await within(timeline).findByRole('alert');
  expect(within(timeline).getByText(/撤回中断的写入/)).toBeTruthy();
  expect(within(timeline).getByText(/Aura 恢复/)).toBeTruthy();
  expect(within(timeline).getByText(/在外部修改/)).toBeTruthy();
  expect(timeline.textContent).not.toMatch(/interrupted_undo|external_edit|recovery/);
  expect(timeline.textContent).not.toMatch(/ses_|哈希|bbbb/u);
  expect(timeline.textContent).toContain(dayTime(at));
});

test('each memory action that did not go through names itself and what did not change', async () => {
  withProject(async (command: string) => {
    if (command === 'memory.vaults.get') return { ok: true, value: snapshot };
    if (command === 'memory.settings.get') return { ok: true, value: configuration };
    if (command === 'memory.vault.rebuild')
      return { ok: false, error: { code: 'memory.index_failed', message: 'index failed' } };
    if (command === 'memory.vault.validate')
      return {
        ok: false,
        error: { code: 'ipc.request_timeout', message: 'Core request timed out' },
      };
    if (command === 'memory.vault.export')
      return {
        ok: false,
        error: {
          code: 'ipc.main_request_failed',
          message: '磁盘空间不够，Vault 没有导出；腾出空间后再试。',
        },
      };
    return { ok: true, value: null };
  });
  render(<MemorySettings coreReady />);
  const project = await projectCard();
  await choose(project, '重建索引');
  expect(await screen.findByText('索引没有重建，记忆内容没有改变；请稍后重试。')).toBeTruthy();
  await choose(project, '校验');
  expect(
    await screen.findByText(
      '校验没有完成（Aura Core 没有及时回复），记忆内容没有改变；请稍后重试。',
    ),
  ).toBeTruthy();
  await choose(project, '导出 ZIP');
  expect(await screen.findByText('磁盘空间不够，Vault 没有导出；腾出空间后再试。')).toBeTruthy();
});

test('auto organize switch defaults on with hint and saves false when toggled off', async () => {
  let stored: MemorySettingsSnapshot = {
    revision: 1,
    settings: { assist_recall: true, global_auto_recall: true },
    issue: null,
  };
  const invoke = withProject(async (command: string, input: MemorySettingsUpdate) => {
    if (command === 'memory.vaults.get') return { ok: true, value: snapshot };
    if (command === 'memory.settings.update') {
      stored = { ...stored, revision: (stored.revision ?? 0) + 1, settings: input.settings };
      return { ok: true, value: stored };
    }
    if (command === 'memory.settings.get') return { ok: true, value: stored };
    return { ok: true, value: null };
  });
  render(<MemorySettings coreReady />);
  await userEvent.click(await screen.findByRole('button', { name: '记忆设置' }));
  expect(await screen.findByText('在对话结尾自动让模型总结记忆')).toBeTruthy();
  const toggle = screen.getByRole('switch', { name: '自动整理' });
  expect(toggle.getAttribute('aria-checked')).toBe('true');
  await userEvent.click(toggle);
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith(
      'memory.settings.update',
      expect.objectContaining({
        expected_revision: 1,
        settings: expect.objectContaining({ auto_organize: false }),
      }),
    ),
  );
  expect(toggle.getAttribute('aria-checked')).toBe('false');
});
