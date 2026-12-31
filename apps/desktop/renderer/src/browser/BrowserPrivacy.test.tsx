import { cleanup, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

import { BrowserPage } from './BrowserPage';
import { BrowserSettings } from '../browser-settings/BrowserSettings';
const target = { sessionId: 'fixture_private', pageId: 'shop' };
const origin = 'https://shop.exit.test:63001';
const state = {
  ...target,
  url: origin + '/login',
  title: 'Sign in',
  loading: false,
  canGoBack: false,
  canGoForward: false,
  agentActive: false,
  userInControl: true,
  closed: false,
};
const account = { id: '71d45b04-96bf-4e8a-bdad-846e21ec2f4e', origin, label: 'a•••a@example.test' };
const privacy = vi.fn(async ({ kind }: { kind: string }) =>
  kind === 'preview'
    ? {
        ok: true,
        preview: {
          id: '80341ee9-1ace-4919-b68d-f05050312968',
          origin,
          domain: 'exit.test',
          affected: [origin, 'https://id.exit.test'],
          tabs: 2,
        },
      }
    : {
        ok: true,
        accounts: [account],
        blocked: [],
        origins: [origin],
        authorization: '123e4567-e89b-42d3-a456-426614174000',
      },
);
beforeEach(() => {
  privacy.mockClear();
  Object.defineProperty(window, 'aura', {
    configurable: true,
    value: {
      v1: {
        browser: {
          privacy,
          command: vi.fn(async () => ({ ok: true, state })),
          pages: async () => [state],
          onState: () => () => undefined,
          getSettings: async () => ({
            ok: true,
            value: {
              revision: 1,
              issue: null,
              settings: { enabled: true, debugging: false, blocked_sites: [], allowed_sites: [] },
            },
          }),
        },
      },
    },
  });
});
afterEach(cleanup);

it('shows the affected sibling site before clearing, and cancelling never applies the preview', async () => {
  const user = userEvent.setup();
  render(<BrowserPage {...target} visible />);
  await user.click(await screen.findByRole('button', { name: '站点信息' }));
  await user.click(await screen.findByRole('button', { name: '清除本站数据' }));
  expect(await screen.findByText(/id\.exit\.test/u)).toBeTruthy();
  expect(screen.getByText(/未保存的表单/u)).toBeTruthy();
  await user.click(screen.getByRole('button', { name: '取消' }));
  expect(privacy).not.toHaveBeenCalledWith(expect.objectContaining({ kind: 'clear' }));
});

it('only sends the selected account reference, page and current grant when the user chooses to fill', async () => {
  const user = userEvent.setup();
  render(<BrowserPage {...target} visible />);
  const key = await screen.findByRole('button', { name: '账号和密码' });
  expect(screen.queryByText(account.label)).toBeNull();
  await user.click(key);
  await user.click(await screen.findByRole('button', { name: '填充 ' + account.label }));
  await waitFor(() =>
    expect(privacy).toHaveBeenCalledWith({
      kind: 'fill',
      ...target,
      id: account.id,
      authorization: '123e4567-e89b-42d3-a456-426614174000',
    }),
  );
});

it('keeps credentials and local site data separate in browser settings', async () => {
  const user = userEvent.setup();
  render(<BrowserSettings coreReady />);
  await user.click(await screen.findByRole('button', { name: '管理保存的账号' }));
  await user.type(await screen.findByRole('searchbox', { name: '搜索账号或站点' }), 'shop.exit');
  expect(screen.getByText(account.label)).toBeTruthy();
  await user.click(screen.getByRole('button', { name: '删除 ' + account.label }));
  expect(await screen.findByText(/网站登录状态可能仍然有效/u)).toBeTruthy();
  expect(privacy).not.toHaveBeenCalledWith(expect.objectContaining({ kind: 'clear' }));
});
