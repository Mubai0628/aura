import { cleanup, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import { DefaultPermission } from './DefaultPermission';

afterEach(cleanup);

const lost = {
  ok: false,
  error: {
    code: 'ipc.transport_lost',
    category: 'unavailable',
    message: 'Aura Core pipe I/O failed',
    retryable: true,
  },
};
const busy = {
  ok: false,
  error: {
    code: 'ipc.handler_overloaded',
    category: 'unavailable',
    message: 'Aura Core is already running the maximum number of concurrent read-only requests',
    retryable: true,
  },
};
const defaults = { ok: true, value: { revision: 4, mode: 'workspace_read_write' } };

function install(
  getPermissionDefaults: ReturnType<typeof vi.fn>,
  setPermissionDefaults: ReturnType<typeof vi.fn> = vi.fn(),
) {
  Object.defineProperty(window, 'aura', {
    configurable: true,
    value: { v1: { getPermissionDefaults, setPermissionDefaults } },
  });
}
const chosen = (name: string) => screen.findByRole('radio', { name, checked: true });

test('a read the connection lost says why and what is unchanged, and 重试 reads again', async () => {
  const getPermissionDefaults = vi.fn().mockResolvedValueOnce(lost).mockResolvedValueOnce(defaults);
  install(getPermissionDefaults);
  render(<DefaultPermission coreReady onNotify={vi.fn()} />);
  const alert = await screen.findByRole('alert');
  expect(alert.textContent).toMatch(/连接中断/u);
  expect(alert.textContent).toMatch(/默认权限没有改变/u);
  await userEvent.click(screen.getByRole('button', { name: '重试' }));
  await chosen('工作区读写');
  expect(screen.queryByRole('alert')).toBeNull();
  expect(getPermissionDefaults).toHaveBeenCalledTimes(2);
});

test('the defaults are read again once Core is ready again after the connection came back', async () => {
  const getPermissionDefaults = vi.fn().mockResolvedValueOnce(lost).mockResolvedValueOnce(defaults);
  install(getPermissionDefaults);
  const view = render(<DefaultPermission coreReady onNotify={vi.fn()} />);
  await screen.findByRole('alert');
  view.rerender(<DefaultPermission coreReady={false} onNotify={vi.fn()} />);
  view.rerender(<DefaultPermission coreReady onNotify={vi.fn()} />);
  await chosen('工作区读写');
  expect(screen.queryByRole('alert')).toBeNull();
  expect(getPermissionDefaults).toHaveBeenCalledTimes(2);
});

test('nothing is read while Core is not ready', async () => {
  const getPermissionDefaults = vi.fn().mockResolvedValue(defaults);
  install(getPermissionDefaults);
  const view = render(<DefaultPermission coreReady={false} onNotify={vi.fn()} />);
  expect(getPermissionDefaults).not.toHaveBeenCalled();
  view.rerender(<DefaultPermission coreReady onNotify={vi.fn()} />);
  await chosen('工作区读写');
  expect(getPermissionDefaults).toHaveBeenCalledTimes(1);
});

test('a busy Core is named as busy, with the same retry', async () => {
  const getPermissionDefaults = vi.fn().mockResolvedValueOnce(busy).mockResolvedValueOnce(defaults);
  install(getPermissionDefaults);
  render(<DefaultPermission coreReady onNotify={vi.fn()} />);
  const alert = await screen.findByRole('alert');
  expect(alert.textContent).toMatch(/正忙/u);
  expect(alert.textContent).toMatch(/默认权限没有改变/u);
  await userEvent.click(screen.getByRole('button', { name: '重试' }));
  await chosen('工作区读写');
});

test('a choice is saved at once at the revision shown, for new conversations only', async () => {
  const save = vi.fn().mockResolvedValue({ ok: true, value: { revision: 5, mode: 'read_only' } });
  install(vi.fn().mockResolvedValue(defaults), save);
  const notify = vi.fn();
  render(<DefaultPermission coreReady onNotify={notify} />);
  await chosen('工作区读写');
  await userEvent.click(screen.getByRole('radio', { name: '只读' }));
  expect(save).toHaveBeenCalledWith({ expected_revision: 4, mode: 'read_only' });
  await waitFor(() => expect(notify).toHaveBeenCalledTimes(1));
  expect(notify.mock.calls[0]![0]).toMatchObject({ message: '只影响以后新建的会话。' });
  await chosen('只读');
});

test('完全访问 is asked about on the same line, and nothing is saved until it is agreed to', async () => {
  const save = vi.fn().mockResolvedValue({ ok: true, value: { revision: 5, mode: 'full_access' } });
  install(vi.fn().mockResolvedValue(defaults), save);
  render(<DefaultPermission coreReady onNotify={vi.fn()} />);
  await chosen('工作区读写');
  await userEvent.click(screen.getByRole('radio', { name: '完全访问' }));
  const question = screen.getByText('删除、下载和联网都不再询问？');
  expect(question.title).toMatch(/联网和上传文件.*管理员权限/u);
  await userEvent.click(screen.getByRole('button', { name: '取消' }));
  expect(save).not.toHaveBeenCalled();
  await chosen('工作区读写');
  await userEvent.click(screen.getByRole('radio', { name: '完全访问' }));
  await userEvent.click(screen.getByRole('button', { name: '默认完全访问' }));
  expect(save).toHaveBeenCalledWith({ expected_revision: 4, mode: 'full_access' });
  await chosen('完全访问');
});

test('a refused save goes back to what Core holds and says why', async () => {
  const save = vi.fn().mockResolvedValue({
    ok: false,
    error: { code: 'config.revision_conflict', message: 'conflict' },
  });
  install(vi.fn().mockResolvedValue(defaults), save);
  render(<DefaultPermission coreReady onNotify={vi.fn()} />);
  await chosen('工作区读写');
  await userEvent.click(screen.getByRole('radio', { name: '只读' }));
  expect(await screen.findByRole('alert')).toBeTruthy();
  await chosen('工作区读写');
});
