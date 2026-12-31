import { cleanup, render, screen, within, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import { MemorySettings } from './MemorySettings';

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

test('honours deselection, resumes a failed batch and shows the skipped source after completion', async () => {
  const vault = { scope: 'global', workspace_id: null };
  const ordinary = {
    index: 1,
    name: 'journal.txt',
    title: 'Ledger',
    similar: false,
    duplicate: false,
    credentials: false,
    selected: true,
    issue: null,
    created_at: '2026-12-03T00:00:00Z',
    time_unknown: true,
  };
  const changed = { ...ordinary, index: 4, name: 'changed.md' };
  const task = {
    task_id: 'art_00000000000000000000000001',
    phase: 'preview',
    total: 5,
    selected: 3,
    imported: 0,
    issue: null,
    next_after: null,
    entries: [
      { ...ordinary, index: 0, name: 'same.md', duplicate: true, selected: false },
      ordinary,
      { ...ordinary, index: 2, name: 'private.md', credentials: true, selected: false },
      { ...ordinary, index: 3, name: 'similar.md', similar: true },
      changed,
    ],
  };
  let advancing = 0;
  let finish: ((value: unknown) => void) | undefined;
  const invoke = vi.fn(async (command: string) => {
    if (command === 'memory.vaults.get')
      return {
        ok: true,
        value: {
          schema_version: 2,
          vaults: [
            {
              scope: 'global',
              directory: 'C:/TEMP/memory',
              exists: true,
              valid: 1,
              invalid: 0,
              rebuilding: false,
              recent_changes: [],
            },
          ],
        },
      };
    if (command === 'memory.settings.get')
      return { ok: true, value: { revision: 1, settings: {}, issue: null } };
    if (command === 'memory.import.projects') return { ok: true, value: { projects: [] } };
    if (command === 'memory.import.get') return { ok: true, value: { task: null } };
    if (command === 'memory.import.choose') return { ok: true, value: { task } };
    if (command === 'memory.import.confirm')
      return { ok: true, value: { task: { ...task, phase: 'running', selected: 2, entries: [] } } };
    if (command === 'memory.import.advance') {
      if (++advancing === 1) return { ok: false, error: { message: '暂时无法写入，请重试。' } };
      return new Promise((resolve) => {
        finish = resolve;
      });
    }
    return { ok: false, error: { message: 'not in this fixture' } };
  });
  vi.stubGlobal('aura', { v1: { memory: { invoke } } });
  render(<MemorySettings coreReady />);
  const global = await screen.findByRole('region', { name: '全局记忆' });
  const user = userEvent.setup();
  await user.click(within(global).getByRole('button', { name: '导入' }));
  await user.click(await screen.findByRole('button', { name: '选择文件夹' }));
  await user.click(await screen.findByRole('button', { name: /导入 Aura 自身记忆/u }));
  expect(
    ((await screen.findByRole('checkbox', { name: 'same.md' })) as HTMLInputElement).checked,
  ).toBe(false);
  expect((screen.getByRole('checkbox', { name: 'private.md' }) as HTMLInputElement).checked).toBe(
    false,
  );
  const everyButtonHasAClass = () => {
    const panel = screen.getByRole('dialog', { name: '导入记忆' });
    for (const button of within(panel).getAllByRole('button'))
      expect(button.className, button.textContent ?? '').not.toBe('');
  };
  everyButtonHasAClass();
  await user.click(screen.getByRole('checkbox', { name: 'similar.md' }));
  await user.click(screen.getByRole('button', { name: '导入所选笔记' }));
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith('memory.import.confirm', {
      vault,
      task_id: task.task_id,
      include: [],
      exclude: [3],
    }),
  );
  await screen.findByText(/暂时无法写入/u);
  everyButtonHasAClass();
  await user.click(screen.getByRole('button', { name: '继续导入' }));
  await screen.findByText(/已导入 0 \/ 2/u);
  await waitFor(() => expect(finish).toBeTypeOf('function'));
  finish?.({
    ok: true,
    value: {
      task: {
        ...task,
        phase: 'complete',
        selected: 2,
        imported: 1,
        entries: [{ ...changed, issue: '来源已变化，请重新预览。' }],
      },
    },
  });
  await screen.findByText(/已导入 1 \/ 2/u);
  const skipped = await screen.findByRole('list', { name: '跳过的所选文件' });
  expect(within(skipped).getByText('changed.md')).toBeTruthy();
  expect(within(skipped).getByText('来源已变化，请重新预览。')).toBeTruthy();
});

test('disables other-agent mode when no default model is configured and supports fallback switch when ready', async () => {
  const vault = { scope: 'global', workspace_id: null };
  const baseEntry = {
    index: 0,
    name: 'MEMORY.md',
    title: '',
    similar: false,
    duplicate: false,
    credentials: false,
    selected: false,
    issue: '不是 Aura 规范记忆文件，可改用其他 Agent 记忆模式由默认模型整理。',
    created_at: null,
    time_unknown: false,
    suggest_model_organize: true,
  };
  const nativePreview = {
    task_id: 'art_00000000000000000000000009',
    mode: 'aura_native',
    phase: 'preview',
    total: 1,
    selected: 0,
    imported: 0,
    non_standard_count: 1,
    next_after: null,
    entries: [baseEntry],
  };
  const switchedPreview = {
    ...nativePreview,
    mode: 'other_agent',
    selected: 1,
    non_standard_count: 0,
    entries: [{ ...baseEntry, selected: true, issue: null, suggest_model_organize: false }],
  };
  const invoke = vi.fn(async (command: string, params?: unknown) => {
    if (command === 'memory.vaults.get')
      return {
        ok: true,
        value: {
          schema_version: 2,
          vaults: [
            {
              scope: 'global',
              directory: 'C:/TEMP/memory',
              exists: true,
              valid: 0,
              invalid: 0,
              rebuilding: false,
              recent_changes: [],
            },
          ],
        },
      };
    if (command === 'memory.settings.get')
      return { ok: true, value: { revision: 1, settings: {}, issue: null } };
    if (command === 'memory.import.projects')
      return { ok: true, value: { projects: [], default_model: null } };
    if (command === 'memory.import.get') return { ok: true, value: { task: null } };
    if (command === 'memory.import.choose') return { ok: true, value: { task: nativePreview } };
    if (command === 'memory.import.switch_mode')
      return { ok: true, value: { task: switchedPreview } };
    return { ok: false, error: { message: `unexpected ${command}: ${JSON.stringify(params)}` } };
  });
  vi.stubGlobal('aura', { v1: { memory: { invoke } } });
  const view = render(<MemorySettings coreReady />);
  const user = userEvent.setup();
  const global = await screen.findByRole('region', { name: '全局记忆' });
  await user.click(within(global).getByRole('button', { name: '导入' }));
  await user.click(await screen.findByRole('button', { name: '选择文件' }));
  const otherBtn = (await screen.findByRole('button', {
    name: /导入其他 Agent 记忆/u,
  })) as HTMLButtonElement;
  expect(otherBtn.disabled).toBe(true);
  expect(otherBtn.textContent).toContain('需先在「模型」设置中配置默认模型');
  view.unmount();

  const invokeReady = vi.fn(async (command: string) => {
    if (command === 'memory.import.projects')
      return {
        ok: true,
        value: {
          projects: [],
          default_model: {
            model_profile_id: 'mdl_01ARZ3NDEKTSV4RRFFQ69G5FAV',
            display_name: 'DeepSeek V4.1 Flash',
            available: true,
            unavailable_reason: null,
          },
        },
      };
    return invoke(command);
  });
  vi.stubGlobal('aura', { v1: { memory: { invoke: invokeReady } } });
  render(<MemorySettings coreReady />);
  const global2 = await screen.findByRole('region', { name: '全局记忆' });
  await user.click(within(global2).getByRole('button', { name: '导入' }));
  await user.click(await screen.findByRole('button', { name: '选择文件' }));
  await user.click(await screen.findByRole('button', { name: /导入 Aura 自身记忆/u }));
  const fallbackBtn = (await screen.findByRole('button', {
    name: '改用其他 Agent 记忆（模型整理）',
  })) as HTMLButtonElement;
  expect(fallbackBtn.disabled).toBe(false);
  expect(fallbackBtn.className).not.toBe('');
  await user.click(fallbackBtn);
  await waitFor(() =>
    expect(invokeReady).toHaveBeenCalledWith('memory.import.switch_mode', {
      vault,
      task_id: nativePreview.task_id,
      mode: 'other_agent',
    }),
  );
  expect(await screen.findByText(/模型整理导入/u)).toBeTruthy();
});

test('stops other-agent advance loop on last_error and preserves resume button', async () => {
  const vault = { scope: 'global', workspace_id: null };
  const running = {
    task_id: 'art_00000000000000000000000010',
    mode: 'other_agent',
    phase: 'running',
    total: 2,
    selected: 2,
    imported: 1,
    notes_created: 2,
    last_error: null,
    next_after: null,
    entries: [],
  };
  let calls = 0;
  const invoke = vi.fn(async (command: string) => {
    if (command === 'memory.vaults.get')
      return {
        ok: true,
        value: {
          schema_version: 2,
          vaults: [
            {
              scope: 'global',
              directory: 'C:/TEMP/memory',
              exists: true,
              valid: 2,
              invalid: 0,
              rebuilding: false,
              recent_changes: [],
            },
          ],
        },
      };
    if (command === 'memory.settings.get')
      return { ok: true, value: { revision: 1, settings: {}, issue: null } };
    if (command === 'memory.import.projects')
      return {
        ok: true,
        value: {
          projects: [],
          default_model: {
            model_profile_id: 'mdl_01ARZ3NDEKTSV4RRFFQ69G5FAV',
            display_name: 'DeepSeek',
            available: true,
          },
        },
      };
    if (command === 'memory.import.get') return { ok: true, value: { task: running } };
    if (command === 'memory.import.advance') {
      calls += 1;
      if (calls === 1)
        return {
          ok: true,
          value: {
            task: { ...running, last_error: '模型服务当前限流（429），请稍后点击「继续导入」。' },
          },
        };
      return {
        ok: true,
        value: {
          task: {
            ...running,
            phase: 'complete',
            imported: 2,
            notes_created: 3,
            last_error: null,
          },
        },
      };
    }
    return { ok: false, error: { message: command } };
  });
  vi.stubGlobal('aura', { v1: { memory: { invoke } } });
  render(<MemorySettings coreReady />);
  const user = userEvent.setup();
  const global = await screen.findByRole('region', { name: '全局记忆' });
  await user.click(within(global).getByRole('button', { name: '导入' }));
  await user.click(await screen.findByRole('button', { name: '继续导入' }));
  await screen.findByText(/限流（429）/u);
  expect(calls).toBe(1);
  expect(screen.getByRole('button', { name: '继续导入' })).toBeTruthy();
  await user.click(screen.getByRole('button', { name: '继续导入' }));
  await screen.findByText(/已导入 2 \/ 2（已生成 3 条记忆）/u);
  expect(calls).toBe(2);
  expect(invoke).toHaveBeenCalledWith('memory.import.advance', {
    vault,
    task_id: running.task_id,
  });
});
