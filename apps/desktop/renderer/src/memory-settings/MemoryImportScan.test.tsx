import { act, cleanup, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import { MemoryImport } from './MemoryImport';
import type { MemoryCall } from '../memory-canvas/useMemoryGraph';

afterEach(cleanup);

const vault = { scope: 'global', workspace_id: null } as const;
const task = {
  task_id: 'art_00000000000000000000000001',
  phase: 'scanning',
  checked: 1,
  total: 2,
  selected: 1,
  imported: 0,
  next_after: null,
  entries: ['first.md', 'next.md'].map((name, index) => ({
    name,
    index,
    title: '',
    duplicate: false,
    similar: false,
    credentials: false,
    selected: !index,
    issue: null,
    created_at: null,
    time_unknown: false,
  })),
};

test('groups a common blocking reason once and keeps file rows identifiable', async () => {
  const issue = '此 Vault 已无可用容量。请移出部分笔记后重新预览。';
  const call = async (command: string) => {
    if (command === 'memory.import.projects') return { projects: [] };
    if (command === 'memory.import.get')
      return {
        task: {
          ...task,
          phase: 'preview',
          checked: 2,
          selected: 0,
          entries: task.entries.map((entry) => ({ ...entry, selected: false, issue })),
        },
      };
    throw new Error(command);
  };
  render(
    <MemoryImport initialVault={vault} call={call as unknown as MemoryCall} close={vi.fn()} />,
  );
  const first = await screen.findByRole('checkbox', { name: 'first.md' });
  const second = screen.getByRole('checkbox', { name: 'next.md' });
  expect(screen.getAllByText(issue)).toHaveLength(1);
  for (const row of [first, second]) {
    const id = row.getAttribute('aria-describedby');
    expect(id && document.getElementById(id)?.textContent).toBe(issue);
    expect((row as HTMLInputElement).disabled).toBe(true);
  }
});

test('shows a pending file list in place and keeps different issues on their own rows', async () => {
  let respond = () => {};
  const call = async (command: string) => {
    if (command === 'memory.import.projects') return { projects: [] };
    if (command === 'memory.import.get') return { task: null };
    if (command === 'memory.import.choose')
      return new Promise((resolve) => {
        respond = () =>
          resolve({
            task: {
              ...task,
              phase: 'preview',
              checked: 2,
              selected: 0,
              entries: task.entries.map((entry, i) => ({
                ...entry,
                selected: false,
                issue: i ? '文件已移动' : '格式无法识别',
              })),
            },
          });
      });
    throw new Error(command);
  };
  const user = userEvent.setup();
  render(
    <MemoryImport initialVault={vault} call={call as unknown as MemoryCall} close={vi.fn()} />,
  );
  await user.click(await screen.findByRole('button', { name: '选择文件夹' }));
  await user.click(await screen.findByRole('button', { name: /导入 Aura 自身记忆/u }));
  const pending = screen.queryByRole('status')?.textContent;
  await act(async () => respond());
  await screen.findByRole('checkbox', { name: 'next.md' });
  expect(pending).toBe('正在读取文件列表…');
  expect(screen.queryByText('正在读取文件列表…')).toBeNull();
  expect(screen.getByText('文件已移动').closest('li')?.textContent).toContain('next.md');
  expect(screen.getByText('格式无法识别').closest('li')?.textContent).toContain('first.md');
});

function scanning(checkingVault = false) {
  let finish = () => {};
  const preview = {
    ...task,
    phase: 'preview',
    checked: 2,
    selected: 2,
    entries: task.entries.map((entry) => ({ ...entry, selected: true })),
  };
  const call = vi.fn(async (command: string) => {
    switch (command) {
      case 'memory.import.projects':
        return { projects: [] };
      case 'memory.import.get':
        return { task: null };
      case 'memory.import.choose':
        return {
          task: checkingVault
            ? { ...task, checked: 0, selected: 0, vault_checked: 4, vault_total: 10 }
            : task,
        };
      case 'memory.import.advance':
        return new Promise((resolve) => {
          finish = () => resolve({ task: preview });
        });
      case 'memory.import.confirm':
        return { task: { ...preview, phase: 'complete', entries: [] } };
      case 'memory.import.cancel':
        return { task: { ...task, phase: 'cancelled', entries: [] } };
      default:
        throw new Error(command);
    }
  });
  render(
    <MemoryImport initialVault={vault} call={call as unknown as MemoryCall} close={vi.fn()} />,
  );
  return { call, finish: () => finish() };
}

test('keeps checked rows interactive and preserves deselections until the last check', async () => {
  const { call, finish } = scanning();
  const user = userEvent.setup();
  await user.click(await screen.findByRole('button', { name: '选择文件夹' }));
  await user.click(await screen.findByRole('button', { name: /导入 Aura 自身记忆/u }));
  await screen.findByText(/已检查 1 \/ 2/u);
  expect((screen.getByRole('checkbox', { name: 'next.md' }) as HTMLInputElement).disabled).toBe(
    true,
  );
  const confirm = screen.getByRole('button', { name: '导入所选笔记' }) as HTMLButtonElement;
  expect(confirm.disabled).toBe(true);
  await user.click(screen.getByRole('checkbox', { name: 'first.md' }));
  expect(call).toHaveBeenCalledWith('memory.import.advance', {
    vault,
    task_id: task.task_id,
    scan_after: 0,
  });
  await act(async () => finish());
  await waitFor(() => expect(confirm.disabled).toBe(false));
  expect((screen.getByRole('checkbox', { name: 'first.md' }) as HTMLInputElement).checked).toBe(
    false,
  );
  await user.click(confirm);
  expect(call).toHaveBeenCalledWith('memory.import.confirm', {
    vault,
    task_id: task.task_id,
    include: [],
    exclude: [0],
  });
});

test('cancels a scan without waiting for a page and discards its late reply', async () => {
  const { call, finish } = scanning(true);
  const user = userEvent.setup();
  await user.click(await screen.findByRole('button', { name: '选择文件夹' }));
  await user.click(await screen.findByRole('button', { name: /导入 Aura 自身记忆/u }));
  expect((await screen.findByRole('status')).textContent).toContain('核对已有记忆 4 / 10');
  await user.click(await screen.findByRole('button', { name: '取消导入' }));
  await screen.findByText(/已取消/u);
  await act(async () => finish());
  expect(screen.queryByRole('button', { name: '导入所选笔记' })).toBeNull();
  expect(call.mock.calls.filter(([c]) => c === 'memory.import.advance')).toHaveLength(1);
});

test('can inspect a second batch while later rows are pending and keeps the reviewed choices', async () => {
  const base = { ...task, total: 5, checked: 0, selected: 0, next_after: 2 };
  const second = [
    { ...task.entries[0]!, index: 2, name: 'third.md', selected: true },
    { ...task.entries[0]!, index: 3, name: 'fourth.md', selected: true },
  ];
  let release = () => {};
  const call = vi.fn(async (command: string, input: { scan_after?: number }) => {
    if (command === 'memory.import.projects') return { projects: [] };
    if (command === 'memory.import.get') return { task: null };
    if (command === 'memory.import.choose') return { task: base };
    if (command === 'memory.import.advance') {
      if (!input.scan_after) return { task: { ...base, checked: 2, selected: 1 } };
      if (input.scan_after === 2)
        return { task: { ...base, checked: 4, selected: 3, next_after: 4, entries: second } };
      return new Promise((resolve) => {
        release = () =>
          resolve({
            task: {
              ...base,
              phase: 'preview',
              checked: 5,
              selected: 4,
              next_after: null,
              entries: [{ ...task.entries[0]!, index: 4, name: 'fifth.md' }],
            },
          });
      });
    }
    throw new Error(command);
  });
  render(
    <MemoryImport initialVault={vault} call={call as unknown as MemoryCall} close={vi.fn()} />,
  );
  const user = userEvent.setup();
  await user.click(await screen.findByRole('button', { name: '选择文件夹' }));
  await user.click(await screen.findByRole('button', { name: /导入 Aura 自身记忆/u }));
  await user.click(await screen.findByRole('button', { name: '加载更多候选' }));
  const third = screen.getByRole('checkbox', { name: 'third.md' }) as HTMLInputElement;
  expect(third.checked).toBe(true);
  await user.click(third);
  expect((screen.getByRole('button', { name: '导入所选笔记' }) as HTMLButtonElement).disabled).toBe(
    true,
  );
  await act(async () => release());
  await waitFor(() => expect(third.checked).toBe(false));
  await user.click(screen.getByRole('button', { name: '加载更多候选' }));
  expect(screen.getByRole('checkbox', { name: 'fifth.md' })).toBeTruthy();
  expect(screen.getByRole('status').textContent).toContain('已选 3 条');
  expect(call.mock.calls.filter(([c]) => c === 'memory.import.get')).toHaveLength(1);
});

test('a changed Vault risk removes only that row’s confirmation and explains the change', async () => {
  const first = { ...task.entries[0]!, selected: false, duplicate: true };
  const second = { ...task.entries[1]!, selected: true };
  const original = { ...task, phase: 'preview', checked: 2, entries: [first, second] };
  const next = { ...original, task_id: 'art_00000000000000000000000002' };
  const call = vi.fn(async (command: string) => {
    if (command === 'memory.import.projects') return { projects: [] };
    if (command === 'memory.import.get') return { task: original };
    if (command === 'memory.import.confirm')
      return { task: { ...next, phase: 'scanning', checked: 0, selected: 0 } };
    if (command === 'memory.import.advance')
      return {
        task: {
          ...next,
          entries: [{ ...first, duplicate: false, similar: true, review: true }, second],
        },
      };
    throw new Error(command);
  });
  render(
    <MemoryImport initialVault={vault} call={call as unknown as MemoryCall} close={vi.fn()} />,
  );
  const user = userEvent.setup();
  const a = (await screen.findByRole('checkbox', { name: first.name })) as HTMLInputElement;
  const b = screen.getByRole('checkbox', { name: second.name }) as HTMLInputElement;
  await user.click(a);
  await user.click(b);
  await user.click(screen.getByRole('button', { name: '导入所选笔记' }));
  await screen.findByText(/匹配结果已变化/u);
  expect(a.checked).toBe(false);
  expect(b.checked).toBe(false);
  expect(screen.getByRole('status').textContent).toContain('已选 0 条');
});
