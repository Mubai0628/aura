import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, describe, expect, test, vi } from 'vitest';

import { NotificationViewport } from './NotificationCenter';
import {
  useNotificationCenter,
  type NotificationAction,
  type NotificationTone,
} from './notification-center-store';

function NotificationHarness({
  action,
  tone = 'danger',
}: {
  action?: NotificationAction;
  tone?: NotificationTone;
}) {
  const { dismiss, items, publish, withdraw, withdrawWhere } = useNotificationCenter();

  return (
    <>
      <button
        onClick={() =>
          publish({
            ...(action === undefined ? {} : { action }),
            dedupeKey: 'test-notice',
            message: '测试消息正文',
            title: '测试消息',
            tone,
          })
        }
        type="button"
      >
        发布消息
      </button>
      <button onClick={() => withdraw('test-')} type="button">
        状态恢复
      </button>
      <button onClick={() => withdrawWhere((item) => item.tone === 'warning')} type="button">
        撤回警告
      </button>
      <button
        onClick={() => {
          withdraw('test-');
          publish({
            dedupeKey: 'test-notice',
            message: '替换后的消息正文',
            title: '替换消息',
            tone: 'info',
          });
        }}
        type="button"
      >
        同步替换
      </button>
      <NotificationViewport items={items} onDismiss={dismiss} />
    </>
  );
}

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe('NotificationCenter', () => {
  test('keeps a notice through 3999ms and auto-dismisses it at 4000ms', () => {
    vi.useFakeTimers();
    render(<NotificationHarness tone="success" />);

    fireEvent.click(screen.getByRole('button', { name: '发布消息' }));
    expect(screen.getByRole('status').textContent).toContain('测试消息正文');

    act(() => vi.advanceTimersByTime(3_999));
    expect(screen.getByRole('status')).toBeTruthy();

    act(() => vi.advanceTimersByTime(1));
    expect(screen.queryByRole('status')).toBeNull();
  });

  // A failure says what went wrong and what to do next, so it stays
  // until it is closed.
  test('keeps a failure until it is closed', () => {
    vi.useFakeTimers();
    render(<NotificationHarness />);

    fireEvent.click(screen.getByRole('button', { name: '发布消息' }));
    act(() => vi.advanceTimersByTime(60_000));
    expect(screen.getByRole('alert').textContent).toContain('测试消息正文');

    fireEvent.click(screen.getByRole('button', { name: '关闭消息' }));
    expect(screen.queryByRole('alert')).toBeNull();
  });

  // A notice with a button waits for it.
  test('keeps a notice with a button until the button is used, then closes it', () => {
    vi.useFakeTimers();
    const run = vi.fn();
    render(<NotificationHarness action={{ label: '重试', run }} tone="warning" />);

    fireEvent.click(screen.getByRole('button', { name: '发布消息' }));
    act(() => vi.advanceTimersByTime(60_000));
    const notice = screen.getByRole('status');
    const actionButton = within(notice).getByRole('button', { name: '重试' });
    const closeButton = within(notice).getByRole('button', { name: '关闭消息' });
    const controls = notice.querySelector('.notification-controls');
    const copy = notice.querySelector('.notification-copy');
    expect(controls).toBeTruthy();
    expect(controls?.contains(actionButton)).toBe(true);
    expect(controls?.contains(closeButton)).toBe(true);
    expect(copy?.contains(actionButton)).toBe(false);
    expect(copy?.querySelector('strong')?.textContent).toBe('测试消息');
    expect(copy?.querySelector('p')?.textContent).toBe('测试消息正文');
    fireEvent.click(actionButton);

    expect(run).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole('status')).toBeNull();
  });

  test('deduplicates an active message and supports explicit close', () => {
    render(<NotificationHarness />);

    fireEvent.click(screen.getByRole('button', { name: '发布消息' }));
    fireEvent.click(screen.getByRole('button', { name: '发布消息' }));
    const [alert] = screen.getAllByRole('alert');
    expect(screen.getAllByRole('alert')).toHaveLength(1);
    expect(alert?.closest('.notification-viewport')?.parentElement).toBe(document.body);

    fireEvent.click(screen.getByRole('button', { name: '关闭消息' }));
    expect(screen.queryByRole('alert')).toBeNull();
  });

  // A failure that describes a state (model settings or permissions unavailable) is withdrawn
  // once the state is fine again; it would otherwise stay and contradict the screen.
  test('withdraws a state failure once the state recovers', () => {
    render(<NotificationHarness />);

    fireEvent.click(screen.getByRole('button', { name: '发布消息' }));
    expect(screen.getByRole('alert')).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: '状态恢复' }));
    expect(screen.queryByRole('alert')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: '发布消息' }));
    expect(screen.getByRole('alert')).toBeTruthy();
  });

  test('withdrawWhere removes only matching notices and clears their dedupe keys', () => {
    render(<NotificationHarness tone="warning" />);

    fireEvent.click(screen.getByRole('button', { name: '发布消息' }));
    expect(screen.getByRole('status').textContent).toContain('测试消息正文');

    fireEvent.click(screen.getByRole('button', { name: '撤回警告' }));
    expect(screen.queryByRole('status')).toBeNull();

    fireEvent.click(screen.getByRole('button', { name: '发布消息' }));
    expect(screen.getByRole('status').textContent).toContain('测试消息正文');
  });

  test('allows synchronous withdraw followed by publish with the same dedupeKey', () => {
    render(<NotificationHarness tone="warning" />);

    fireEvent.click(screen.getByRole('button', { name: '发布消息' }));
    expect(screen.getByRole('status').textContent).toContain('测试消息正文');

    fireEvent.click(screen.getByRole('button', { name: '同步替换' }));
    expect(screen.getByRole('status').textContent).toContain('替换后的消息正文');
    expect(screen.queryByText('测试消息正文')).toBeNull();
  });
});
