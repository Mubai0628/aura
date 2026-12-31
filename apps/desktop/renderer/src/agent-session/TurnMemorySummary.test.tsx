import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, test, vi } from 'vitest';
import { TurnMemorySummary } from './TurnMemorySummary';

afterEach(cleanup);

test('shows running status while organizing', () => {
  render(
    <TurnMemorySummary
      memoryOrganization={{
        state: 'running',
        created: 0,
        updated: 0,
        events: 0,
        ignored: 0,
        updated_at: '2026-12-22T08:00:00Z',
      }}
    />,
  );
  expect(screen.getByRole('status').textContent).toBe('正在整理记忆…');
});

test('opens anchored popover on click and closes when clicking outside', () => {
  render(
    <div>
      <button type="button">外部区域</button>
      <TurnMemorySummary
        memoryOrganization={{
          state: 'completed',
          created: 1,
          updated: 1,
          events: 0,
          ignored: 0,
          items: [
            {
              action: 'created',
              scope: 'project',
              title: '发布流程约定',
              path: 'decisions/release.md',
              summary: '确认默认压缩阈值为 85%。',
            },
            {
              action: 'updated',
              scope: 'global',
              title: '用户偏好',
              path: 'conventions/prefs.md',
              summary: '更新输入框自动增高规则。',
            },
          ],
          updated_at: '2026-12-22T08:00:00Z',
        }}
      />
    </div>,
  );
  const trigger = screen.getByRole('button', { name: '已整理 2 条记忆' });
  fireEvent.click(trigger);
  const dialog = screen.getByRole('dialog', { name: '本轮记忆整理' });
  const stats = Array.from(
    dialog.querySelectorAll('.agent-memory-breakdown .agent-memory-stat'),
  ).map((node) => node.textContent);
  expect(stats).toEqual(['新增 1', '更新 1']);
  expect(dialog.textContent).not.toContain('新增 1 · 更新 1');
  expect(dialog.textContent).not.toContain('新增 +1');
  expect(dialog.textContent).toContain('发布流程约定');
  expect(dialog.textContent).toContain('用户偏好');

  fireEvent.pointerDown(screen.getByRole('button', { name: '外部区域' }));
  expect(screen.queryByRole('dialog', { name: '本轮记忆整理' })).toBeNull();
});

test('renders independent neutral breakdown chips without plus sign or dot separator', () => {
  render(
    <TurnMemorySummary
      memoryOrganization={{
        state: 'completed',
        created: 1,
        updated: 1,
        events: 1,
        ignored: 0,
        items: [
          {
            action: 'created',
            scope: 'global',
            title: '新经验',
            path: 'conventions/a.md',
            summary: '说明一',
          },
          {
            action: 'updated',
            scope: 'project',
            title: '更新项',
            path: 'decisions/b.md',
            summary: '说明二',
          },
          {
            action: 'event',
            scope: 'project',
            title: '交付事件',
            path: 'events/c.md',
            summary: '说明三',
          },
        ],
        updated_at: '2026-12-22T08:00:00Z',
      }}
    />,
  );
  fireEvent.click(screen.getByRole('button', { name: '已整理 3 条记忆' }));
  const dialog = screen.getByRole('dialog', { name: '本轮记忆整理' });
  const stats = Array.from(
    dialog.querySelectorAll('.agent-memory-breakdown .agent-memory-stat'),
  ).map((node) => node.textContent);
  expect(stats).toEqual(['新增 1', '更新 1', '事件 1']);
  expect(dialog.textContent).not.toContain('·');
  expect(dialog.textContent).not.toContain('+1');
});

test('shows no-additions message when checked with zero items', () => {
  render(
    <TurnMemorySummary
      memoryOrganization={{
        state: 'completed',
        created: 0,
        updated: 0,
        events: 0,
        ignored: 1,
        updated_at: '2026-12-22T08:00:00Z',
      }}
    />,
  );
  fireEvent.click(screen.getByRole('button', { name: '记忆已检查 · 无新增' }));
  const dialog = screen.getByRole('dialog', { name: '本轮记忆整理' });
  expect(dialog.textContent).toContain('没有需要长期保留的新记忆');
  expect(
    Array.from(dialog.querySelectorAll('.agent-memory-breakdown .agent-memory-stat')).map(
      (node) => node.textContent,
    ),
  ).toEqual(['无新增']);
});

test('shows failure reason in popover', () => {
  render(
    <TurnMemorySummary
      memoryOrganization={{
        state: 'failed',
        created: 0,
        updated: 0,
        events: 0,
        ignored: 0,
        reason: '整理没有完成：模型服务限流；原任务结果不变。',
        updated_at: '2026-12-22T08:00:00Z',
      }}
    />,
  );
  fireEvent.click(screen.getByRole('button', { name: '记忆整理未完成' }));
  const dialog = screen.getByRole('dialog', { name: '本轮记忆整理' });
  expect(dialog.textContent).toContain('模型服务限流');
  expect(
    Array.from(dialog.querySelectorAll('.agent-memory-breakdown .agent-memory-stat')).map(
      (node) => node.textContent,
    ),
  ).toEqual(['未完成']);
  expect(dialog.querySelector('.agent-memory-retry')).toBeNull();
});

test('renders bordered single-line retry button on failed and interrupted states and locks during retry', async () => {
  let resolveRetry: ((value: { completed: boolean; message?: string }) => void) | undefined;
  const onRetry = vi.fn(
    () =>
      new Promise<{ completed: boolean; message?: string }>((resolve) => {
        resolveRetry = resolve;
      }),
  );
  render(
    <TurnMemorySummary
      memoryOrganization={{
        state: 'interrupted',
        created: 0,
        updated: 0,
        events: 0,
        ignored: 0,
        reason: '整理被停下：Aura 已重启；原任务结果不变。',
        updated_at: '2026-12-31T14:12:22Z',
      }}
      onRetry={onRetry}
    />,
  );
  fireEvent.click(screen.getByRole('button', { name: '记忆整理未完成' }));
  const dialog = screen.getByRole('dialog', { name: '本轮记忆整理' });
  const actions = dialog.querySelector('.agent-memory-popover-actions');
  expect(actions).not.toBeNull();
  const retryButton = screen.getByRole('button', { name: '重试整理' });
  expect(actions?.contains(retryButton)).toBe(true);
  expect(retryButton.classList.contains('button')).toBe(true);
  expect(retryButton.classList.contains('is-small')).toBe(true);
  expect(retryButton.classList.contains('agent-memory-retry')).toBe(true);

  fireEvent.click(retryButton);
  expect(onRetry).toHaveBeenCalledTimes(1);
  const busyButton = screen.getByRole('button', { name: '正在重试…' });
  expect((busyButton as HTMLButtonElement).disabled).toBe(true);
  expect(busyButton.getAttribute('aria-busy')).toBeNull();
  fireEvent.click(busyButton);
  expect(onRetry).toHaveBeenCalledTimes(1);

  resolveRetry?.({ completed: true, message: '已开始重新整理本轮记忆。' });
  await waitFor(() => {
    expect(screen.queryByRole('dialog', { name: '本轮记忆整理' })).toBeNull();
  });
});

test('shows inline alert when retry is refused or throws and omits button when completed', async () => {
  const onRetry = vi
    .fn<() => Promise<{ completed: boolean; message?: string }>>()
    .mockResolvedValueOnce({ completed: false, message: '本轮记忆整理已在队列中。' })
    .mockRejectedValueOnce(new Error('与 Aura Core 的连接中断。'));
  const view = render(
    <TurnMemorySummary
      memoryOrganization={{
        state: 'failed',
        created: 0,
        updated: 0,
        events: 0,
        ignored: 0,
        reason: '整理没有完成：连接模型服务时出错或中途断开；原任务结果不变。',
        updated_at: '2026-12-31T14:12:22Z',
      }}
      onRetry={onRetry}
    />,
  );
  fireEvent.click(screen.getByRole('button', { name: '记忆整理未完成' }));
  fireEvent.click(screen.getByRole('button', { name: '重试整理' }));
  await waitFor(() => {
    expect(screen.getByRole('alert').textContent).toBe('本轮记忆整理已在队列中。');
  });

  fireEvent.click(screen.getByRole('button', { name: '重试整理' }));
  await waitFor(() => {
    expect(screen.getByRole('alert').textContent).toBe('与 Aura Core 的连接中断。');
  });

  view.rerender(
    <TurnMemorySummary
      memoryOrganization={{
        state: 'completed',
        created: 1,
        updated: 0,
        events: 0,
        ignored: 0,
        items: [
          {
            action: 'created',
            scope: 'project',
            title: '重试成功记录',
            summary: '已完成整理。',
          },
        ],
        updated_at: '2026-12-31T14:15:00Z',
      }}
      onRetry={onRetry}
    />,
  );
  const dialog = screen.getByRole('dialog', { name: '本轮记忆整理' });
  expect(dialog.querySelector('.agent-memory-retry')).toBeNull();
  expect(dialog.textContent).toContain('重试成功记录');
});
