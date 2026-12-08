import { cleanup, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { PageFailure } from './PageFailure';

beforeEach(() => {
  vi.spyOn(console, 'error').mockImplementation(() => undefined);
});
afterEach(() => {
  cleanup();
  document.body.replaceChildren();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

function Broken(): never {
  throw new Error('rows is not iterable');
}

test('what is drawn stays as it is while nothing fails', () => {
  render(
    <PageFailure>
      <p>会话</p>
    </PageFailure>,
  );
  expect(screen.getByText('会话')).toBeTruthy();
  expect(screen.queryByRole('alert')).toBeNull();
});

test('a page that cannot be drawn says so over the startup screen, and can be loaded again', async () => {
  const splash = document.createElement('div');
  splash.id = 'aura-splash';
  document.body.append(splash);
  const reload = vi.fn();
  render(
    <PageFailure reload={reload}>
      <Broken />
    </PageFailure>,
  );
  expect(document.getElementById('aura-splash')).toBeNull();
  expect(screen.getByRole('alert').textContent).toContain('界面出错了');
  expect(screen.getByRole('alert').textContent).toContain('正在运行的任务不受影响');
  await userEvent.click(screen.getByRole('button', { name: '重新载入' }));
  expect(reload).toHaveBeenCalledOnce();
});

test('the error can be copied for a report', async () => {
  const write = vi.fn(async () => ({ ok: true }));
  vi.stubGlobal('aura', { v1: { writeClipboard: write } });
  render(
    <PageFailure>
      <Broken />
    </PageFailure>,
  );
  await userEvent.click(screen.getByRole('button', { name: '复制错误详情' }));
  expect(write).toHaveBeenCalledWith(
    expect.objectContaining({ text: expect.stringContaining('rows is not iterable') }),
  );
  expect(await screen.findByRole('button', { name: '已复制' })).toBeTruthy();
});
