import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, expect, test, vi } from 'vitest';

import {
  DEFAULT_NOTIFICATION_PREFERENCES,
  type NotificationPreferencesCommand,
} from '../../../shared/notifications';
import { NotificationTile } from './NotificationTile';

// 设置 → 通用 → 通知: one switch per kind of notification, all on until the user turns one off, kept by
// Main.

afterEach(cleanup);

function bridge() {
  let saved = { ...DEFAULT_NOTIFICATION_PREFERENCES };
  const preferences = vi.fn(async (command: NotificationPreferencesCommand) => {
    if (command.kind === 'set') saved = command.preferences;
    return saved;
  });
  Object.defineProperty(window, 'aura', {
    configurable: true,
    value: { v1: { notifications: { notificationPreferences: preferences } } },
  });
  return preferences;
}

test('every kind of notification is on until turned off, and a change is kept', async () => {
  const preferences = bridge();
  render(<NotificationTile />);
  const completions = await screen.findByRole('switch', { name: '任务完成' });
  for (const name of ['需要审批', '模型提问', '任务完成', '任务出错或暂停', '有新版本'])
    expect(screen.getByRole('switch', { name }).getAttribute('aria-checked')).toBe('true');
  fireEvent.click(completions);
  await vi.waitFor(() =>
    expect(preferences).toHaveBeenLastCalledWith({
      kind: 'set',
      preferences: { ...DEFAULT_NOTIFICATION_PREFERENCES, completions: false },
    }),
  );
  await vi.waitFor(() => expect(completions.getAttribute('aria-checked')).toBe('false'));
});

test('a switch that was not saved goes back to what is in force and says why', async () => {
  const words =
    '通知设置没能写入磁盘（没有写入权限），这次改动没有保存；腾出空间或检查 Aura 数据文件夹的权限后再切换一次。';
  const preferences = vi.fn(async (command: NotificationPreferencesCommand) => {
    if (command.kind === 'set') throw new Error(words);
    return { ...DEFAULT_NOTIFICATION_PREFERENCES };
  });
  Object.defineProperty(window, 'aura', {
    configurable: true,
    value: { v1: { notifications: { notificationPreferences: preferences } } },
  });
  render(<NotificationTile />);
  const completions = await screen.findByRole('switch', { name: '任务完成' });
  fireEvent.click(completions);
  expect((await screen.findByRole('alert')).textContent).toBe(words);
  expect(completions.getAttribute('aria-checked')).toBe('true');
});

test('disables switches while saving and ignores rapid clicks across rows', async () => {
  let resolveSet!: (value: typeof DEFAULT_NOTIFICATION_PREFERENCES) => void;
  const preferences = vi.fn((command: NotificationPreferencesCommand) => {
    if (command.kind === 'get') return Promise.resolve({ ...DEFAULT_NOTIFICATION_PREFERENCES });
    return new Promise<typeof DEFAULT_NOTIFICATION_PREFERENCES>((resolve) => {
      resolveSet = resolve;
    });
  });
  Object.defineProperty(window, 'aura', {
    configurable: true,
    value: { v1: { notifications: { notificationPreferences: preferences } } },
  });
  render(<NotificationTile />);
  const completions = await screen.findByRole<HTMLButtonElement>('switch', { name: '任务完成' });
  const approvals = screen.getByRole<HTMLButtonElement>('switch', { name: '需要审批' });
  fireEvent.click(completions);
  fireEvent.click(completions);
  fireEvent.click(approvals);
  expect(completions.disabled).toBe(true);
  expect(approvals.disabled).toBe(true);
  expect(preferences.mock.calls.filter(([cmd]) => cmd.kind === 'set')).toHaveLength(1);
  resolveSet({ ...DEFAULT_NOTIFICATION_PREFERENCES, completions: false });
  await vi.waitFor(() => expect(completions.disabled).toBe(false));
  expect(completions.getAttribute('aria-checked')).toBe('false');
  expect(approvals.getAttribute('aria-checked')).toBe('true');
});
