import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, test, vi } from 'vitest';
import { App } from './App';
import { installAppTestEnvironment, workspaceSessionProjection } from './app-test-fixtures';
import { SIDEBAR_SCROLL_KEY } from './sidebar-expansion';

installAppTestEnvironment();

const SECOND_WORKSPACE = 'wsp_01ARZ3NDEKTSV4RRFFQ69G5FAW';

function twoWorkspaces() {
  vi.mocked(window.aura.v1.getWorkspaceSessions).mockResolvedValue({
    ok: true,
    value: {
      ...workspaceSessionProjection,
      payload: {
        sessions: [
          ...workspaceSessionProjection.payload.sessions,
          {
            session_id: 'ses_01ARZ3NDEKTSV4RRFFQ69G5FAW',
            workspace_id: SECOND_WORKSPACE,
            title: '另一个工作区的会话',
            state: 'idle',
          },
        ],
        workspaces: [
          ...workspaceSessionProjection.payload.workspaces,
          {
            workspace_id: SECOND_WORKSPACE,
            display_name: '第二个工作区',
            selected_root: 'C:/synthetic-second',
            canonical_root: 'C:/synthetic-second',
            authorization_epoch: '1',
            revision: '1',
            catalog_freshness: 'unavailable',
            state: 'online',
          },
        ],
      },
    },
  });
}

const throughSettings = async (user: ReturnType<typeof userEvent.setup>) => {
  await user.click(screen.getByRole('button', { name: '设置' }));
  await user.click(await screen.findByRole('button', { name: '返回会话' }));
};

describe('the workspaces opened in the sidebar', () => {
  test('stay open after a visit to Settings', async () => {
    twoWorkspaces();
    const user = userEvent.setup();
    render(<App />);
    await user.click(await screen.findByRole('button', { name: '展开 第二个工作区' }));
    expect(screen.getByRole('button', { name: '另一个工作区的会话' })).toBeTruthy();
    await throughSettings(user);
    expect(await screen.findByRole('button', { name: '另一个工作区的会话' })).toBeTruthy();
    expect(
      screen.getByRole('button', { name: '收起 第二个工作区' }).getAttribute('aria-expanded'),
    ).toBe('true');
  });

  test('a closed one stays closed, even the selected one', async () => {
    twoWorkspaces();
    const user = userEvent.setup();
    render(<App />);
    await user.click(await screen.findByRole('button', { name: '收起 合成工作区' }));
    await throughSettings(user);
    await screen.findByRole('button', { name: '展开 合成工作区' });
    expect(screen.queryByRole('button', { name: '合成桌面会话' })).toBeNull();
  });

  test('stay open at the next start', async () => {
    twoWorkspaces();
    const user = userEvent.setup();
    const { unmount } = render(<App />);
    await user.click(await screen.findByRole('button', { name: '展开 第二个工作区' }));
    unmount();
    render(<App />);
    expect(await screen.findByRole('button', { name: '另一个工作区的会话' })).toBeTruthy();
  });

  test('keeps the sidebar scroll position across Settings and restart', async () => {
    twoWorkspaces();
    const user = userEvent.setup();
    const { unmount } = render(<App />);
    const nav = await screen.findByRole('navigation', { name: '工作区和会话' });
    nav.scrollTop = 420;
    nav.dispatchEvent(new Event('scroll'));
    expect(localStorage.getItem(SIDEBAR_SCROLL_KEY)).toBe('420');
    await user.click(screen.getByRole('button', { name: '设置' }));
    // Simulate Chromium resetting a detached element's scrollTop to 0 before cleanup runs.
    nav.scrollTop = 0;
    expect(await screen.findByRole('button', { name: '返回会话' })).toBeTruthy();
    expect(localStorage.getItem(SIDEBAR_SCROLL_KEY)).toBe('420');
    await user.click(screen.getByRole('button', { name: '返回会话' }));
    const restoredNav = await screen.findByRole('navigation', { name: '工作区和会话' });
    expect(restoredNav.scrollTop).toBe(420);
    unmount();
    render(<App />);
    const restartedNav = await screen.findByRole('navigation', { name: '工作区和会话' });
    expect(restartedNav.scrollTop).toBe(420);
  });
});
