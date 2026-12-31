import { cleanup, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { BrowserSettingsSnapshot } from '@aura/contracts/generated';

import { BrowserSettings, DEBUGGING_RISK } from './BrowserSettings';

const shown = (
  over: Partial<BrowserSettingsSnapshot['settings']> = {},
): BrowserSettingsSnapshot => ({
  revision: 3,
  issue: null,
  settings: {
    enabled: true,
    allowed_sites: ['docs.rs'],
    blocked_sites: [],
    debugging: false,
    ...over,
  },
});

let getSettings: ReturnType<typeof vi.fn>;
let updateSettings: ReturnType<typeof vi.fn>;
let command: ReturnType<
  typeof vi.fn<
    (input: { kind: string }) => Promise<{ ok: boolean; message?: string; changed?: boolean }>
  >
>;
beforeEach(() => {
  getSettings = vi.fn(async () => ({ ok: true, value: shown() }));
  updateSettings = vi.fn(async (request: { settings: BrowserSettingsSnapshot['settings'] }) => ({
    ok: true,
    value: { ...shown(), revision: 4, settings: request.settings },
  }));
  command = vi.fn(async () => ({ ok: true, changed: true }));
  const privacy = (input: { kind: string }) =>
    input.kind === 'preview'
      ? Promise.resolve({
          ok: true,
          preview: { id: 'previewed-all', origin: null, domain: '', tabs: 2, affected: [] },
        })
      : command(input);
  Object.defineProperty(window, 'aura', {
    configurable: true,
    value: {
      v1: {
        browser: {
          getSettings,
          updateSettings,
          command,
          privacy,
          pages: vi.fn(),
          onState: vi.fn(),
        },
      },
    },
  });
});
afterEach(() => cleanup());

describe('设置 → 高级功能', () => {
  it('shows a switch as on or off only once its value is read', async () => {
    let answer!: (reply: unknown) => void;
    getSettings.mockReturnValueOnce(new Promise((resolve) => (answer = resolve)));
    render(<BrowserSettings coreReady />);
    const browser = screen.getByRole('switch', { name: '启用内置浏览器' });
    expect(browser.dataset.state).toBeUndefined();
    answer({ ok: true, value: shown() });
    await waitFor(() => expect(browser.dataset.state).toBe('checked'));
    expect(screen.getByRole('radio', { name: '逐次审批', checked: true })).toBeTruthy();
  });

  it('saves the switch and the site lists at the revision shown', async () => {
    const user = userEvent.setup();
    render(<BrowserSettings coreReady />);
    await screen.findByText('docs.rs');
    await user.click(screen.getByRole('switch', { name: '启用内置浏览器' }));
    expect(updateSettings).toHaveBeenLastCalledWith({
      expected_revision: 3,
      settings: { enabled: false, allowed_sites: ['docs.rs'], blocked_sites: [], debugging: false },
    });
    await user.type(
      screen.getByRole('textbox', { name: '添加到阻止的网站' }),
      '*.tracker.example{Enter}',
    );
    expect(updateSettings).toHaveBeenLastCalledWith({
      expected_revision: 4,
      settings: {
        enabled: false,
        allowed_sites: ['docs.rs'],
        blocked_sites: ['*.tracker.example'],
        debugging: false,
      },
    });
    await user.click(await screen.findByRole('button', { name: '移除 docs.rs' }));
    expect(updateSettings.mock.lastCall?.[0].settings.allowed_sites).toEqual([]);
  });

  it('names the list and the site Core refused, and keeps what was typed', async () => {
    const user = userEvent.setup();
    updateSettings.mockResolvedValueOnce({
      ok: false,
      error: {
        code: 'main_request_failed',
        message:
          'browser_settings.invalid: allowed_sites: “a b”：网站名无效：只能是域名、*.域名、IPv4 地址或 [IPv6] 地址',
      },
    });
    render(<BrowserSettings coreReady />);
    await screen.findByText('docs.rs');
    const input = screen.getByRole('textbox', {
      name: '添加到只读会话可直接打开',
    }) as HTMLInputElement;
    await user.type(input, 'a b{Enter}');
    expect((await screen.findByRole('alert')).textContent).toContain('只读会话可直接打开：“a b”');
    expect(input.value).toBe('a b');
  });

  it('turns debugging on only after the user reads the risk and agrees', async () => {
    const user = userEvent.setup();
    render(<BrowserSettings coreReady />);
    await screen.findByText('docs.rs');
    await user.click(screen.getByRole('radio', { name: '长期允许' }));
    expect(updateSettings).not.toHaveBeenCalled();
    const question = screen.getByText('脚本能读写网站数据和登录状态，允许？');
    expect(question.title).toBe(DEBUGGING_RISK);
    await user.click(screen.getByRole('button', { name: '允许' }));
    await waitFor(() => expect(updateSettings.mock.lastCall?.[0].settings.debugging).toBe(true));
  });

  it('clears the browsing data after asking', async () => {
    const user = userEvent.setup();
    render(<BrowserSettings coreReady />);
    await screen.findByText('docs.rs');
    await user.click(screen.getByRole('button', { name: '清除浏览数据' }));
    expect(command).not.toHaveBeenCalled();
    await user.click(await screen.findByRole('button', { name: '清除' }));
    expect(command).toHaveBeenCalledWith({ kind: 'clear', id: 'previewed-all' });
    expect(await screen.findByText('已清除')).toBeTruthy();
  });

  it('an unconfirmed clearing keeps the reason and lets the user review the scope again', async () => {
    command.mockResolvedValueOnce({ ok: false, message: '浏览器没有回应' });
    const user = userEvent.setup();
    render(<BrowserSettings coreReady />);
    await screen.findByText('docs.rs');
    await user.click(screen.getByRole('button', { name: '清除浏览数据' }));
    await user.click(await screen.findByRole('button', { name: '清除' }));
    expect(await screen.findByText(/浏览器没有回应/u)).toBeTruthy();
  });

  it('settings that were not read can be read again from 重试', async () => {
    getSettings.mockResolvedValueOnce({
      ok: false,
      error: { code: 'ipc.request_timeout', message: 'Core request timed out' },
    });
    const user = userEvent.setup();
    render(<BrowserSettings coreReady />);
    const alert = (await screen.findByText(/浏览器设置没有读到/u)).closest('p') as HTMLElement;
    expect(alert.textContent).toBe(
      '浏览器设置没有读到（Aura Core 没有及时回复），暂时不能修改；请点“重试”。重试',
    );
    await user.click(within(alert).getByRole('button', { name: '重试' }));
    expect(await screen.findByText('docs.rs')).toBeTruthy();
    expect(screen.queryByText(/浏览器设置没有读到/u)).toBeNull();
  });

  it('shows the issue of settings Core cannot trust, with nothing switched on', async () => {
    getSettings.mockResolvedValueOnce({
      ok: true,
      value: {
        revision: null,
        issue: '浏览器设置不可用，内置浏览器已暂停。请重试、恢复上一版有效配置或重置此设置域。',
        settings: { enabled: false, allowed_sites: [], blocked_sites: [], debugging: false },
      },
    });
    render(<BrowserSettings coreReady />);
    expect((await screen.findByRole('alert')).textContent).toContain('内置浏览器已暂停');
    expect(
      screen.getByRole('switch', { name: '启用内置浏览器' }).getAttribute('aria-checked'),
    ).toBe('false');
  });
});

describe('设置 → 高级功能 after Core comes back', () => {
  it('drops the read failure once the read made after reconnecting succeeds', async () => {
    getSettings.mockResolvedValueOnce({
      ok: false,
      error: { code: 'ipc.transport_lost', message: 'Aura Core pipe I/O failed' },
    });
    const view = render(<BrowserSettings coreReady />);
    await screen.findByText(/浏览器设置没有读到（与 Aura Core 的连接断开了）/u);
    view.rerender(<BrowserSettings coreReady={false} />);
    view.rerender(<BrowserSettings coreReady />);
    await screen.findByText('docs.rs');
    expect(screen.queryByText(/浏览器设置没有读到/u)).toBeNull();
  });

  it('unlocks saving state when updateSettings rejects instead of freezing the page', async () => {
    const user = userEvent.setup();
    updateSettings.mockRejectedValueOnce(new Error('IPC rejected'));
    render(<BrowserSettings coreReady />);
    await screen.findByText('docs.rs');
    const toggle = screen.getByRole<HTMLButtonElement>('switch', { name: '启用内置浏览器' });
    await user.click(toggle);
    expect((await screen.findByRole('alert')).textContent).toBe('浏览器设置没有保存，请重试。');
    await waitFor(() => expect(toggle.disabled).toBe(false));
    await user.click(toggle);
    expect(updateSettings).toHaveBeenCalledTimes(2);
  });
});
