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
