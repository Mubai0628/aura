import { act, cleanup, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { useState } from 'react';
import { afterEach, expect, test, vi } from 'vitest';

import { PickList, type PickRow } from './PickList';

afterEach(cleanup);

const row = (n: number, group = 'a'): PickRow => ({
  id: String(n),
  words: `笔记 ${n}`,
  group,
  label: `笔记 ${n}`,
  content: <span>笔记 {n}</span>,
});

function List({
  removed,
  fail = [],
}: {
  removed: (ids: readonly string[]) => void;
  fail?: string[];
}) {
  const [rows, setRows] = useState(() =>
    Array.from({ length: 12 }, (_, n) => row(n + 1, n < 4 ? 'a' : 'b')),
  );
  const run = (ids: readonly string[]) => {
    removed(ids);
    const done = ids.filter((id) => !fail.includes(id));
    return Promise.resolve({
      done,
      settle: () => setRows((now) => now.filter((item) => !done.includes(item.id))),
    });
  };
  return (
    <PickList
      actions={[
        { name: '删除', icon: null, tone: 'danger', ask: (n) => `删除 ${n} 条？`, run },
        { name: '恢复', icon: null, run },
      ]}
      filters={[
        ['a', '甲'],
        ['b', '乙'],
      ]}
      label="笔记"
      noun="笔记"
      rows={rows}
    />
  );
}

test('ticks the filtered page and restores all of it at once', async () => {
  const user = userEvent.setup();
  const removed = vi.fn();
  render(<List removed={removed} />);
  expect(screen.getByText('12 条')).toBeTruthy();
  expect(screen.getByRole<HTMLButtonElement>('button', { name: '恢复选中的笔记' }).disabled).toBe(
    true,
  );

  await user.click(screen.getByRole('radio', { name: '甲' }));
  await user.click(screen.getByRole('checkbox', { name: '本页' }));
  expect(screen.getByText('已选 4')).toBeTruthy();
  await user.click(screen.getByRole('button', { name: '恢复选中的笔记' }));

  expect(removed).toHaveBeenCalledExactlyOnceWith(['1', '2', '3', '4']);
  expect(await screen.findByText('没有笔记')).toBeTruthy();
  await user.click(screen.getByRole('radio', { name: '全部' }));
  expect(screen.getByText('8 条')).toBeTruthy();
});

test('what the filter hides is not acted on', async () => {
  const user = userEvent.setup();
  const removed = vi.fn();
  render(<List removed={removed} />);
  await user.click(screen.getByRole('checkbox', { name: '笔记 1' }));
  await user.click(screen.getByRole('checkbox', { name: '笔记 5' }));
  await user.type(screen.getByRole('textbox', { name: '筛选笔记' }), '笔记 5');
  expect(screen.getByText('已选 1')).toBeTruthy();
  await user.click(screen.getByRole('button', { name: '恢复选中的笔记' }));
  expect(removed).toHaveBeenCalledExactlyOnceWith(['5']);
});

test('a deletion asks first, and what it could not delete stays ticked', async () => {
  const user = userEvent.setup();
  const removed = vi.fn();
  render(<List removed={removed} fail={['2']} />);
  await user.click(screen.getByRole('checkbox', { name: '笔记 1' }));
  await user.click(screen.getByRole('checkbox', { name: '笔记 2' }));

  await user.click(screen.getByRole('button', { name: '删除选中的笔记' }));
  expect(screen.getByText('删除 2 条？')).toBeTruthy();
  await user.click(screen.getByRole('button', { name: '取消' }));
  expect(removed).not.toHaveBeenCalled();

  await user.click(screen.getByRole('button', { name: '删除选中的笔记' }));
  await act(async () => {
    screen.getByRole('button', { name: '确认删除' }).click();
    await Promise.resolve();
  });
  expect(removed).toHaveBeenCalledExactlyOnceWith(['1', '2']);
  expect(screen.queryByRole('checkbox', { name: '笔记 1' })).toBeNull();
  expect(screen.getByRole<HTMLInputElement>('checkbox', { name: '笔记 2' }).checked).toBe(true);
});

test('turns its pages', async () => {
  const user = userEvent.setup();
  render(<List removed={vi.fn()} />);
  expect(screen.queryByRole('checkbox', { name: '笔记 10' })).toBeNull();
  await user.click(screen.getByRole('button', { name: '下一页' }));
  expect(screen.getByRole('checkbox', { name: '笔记 10' })).toBeTruthy();
  expect(screen.getByRole<HTMLButtonElement>('button', { name: '下一页' }).disabled).toBe(true);
});

test('same-tick double-click invokes action.run only once', async () => {
  const user = userEvent.setup();
  let resolveRun!: (value: { done: readonly string[]; settle: () => void }) => void;
  const run = vi.fn(
    () =>
      new Promise<{ done: readonly string[]; settle: () => void }>((resolve) => {
        resolveRun = resolve;
      }),
  );
  render(
    <PickList
      actions={[{ name: '处理', icon: null, run }]}
      label="测试"
      noun="条目"
      rows={[row(1)]}
    />,
  );
  await user.click(screen.getByRole('checkbox', { name: '笔记 1' }));
  const button = screen.getByRole('button', { name: '处理选中的条目' });
  await act(async () => {
    button.click();
    button.click();
    await Promise.resolve();
  });
  expect(run).toHaveBeenCalledTimes(1);
  await act(async () => {
    resolveRun({ done: [], settle: () => {} });
    await Promise.resolve();
  });
});
