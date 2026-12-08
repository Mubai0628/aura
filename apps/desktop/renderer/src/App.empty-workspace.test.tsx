import { act, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, test, vi } from 'vitest';
import { App } from './App';
import { installAppTestEnvironment, workspaceSessionProjection } from './app-test-fixtures';

installAppTestEnvironment();

describe('a workspace without conversations', () => {
  test('opens the new-conversation page instead of an empty card', async () => {
    vi.mocked(window.aura.v1.getWorkspaceSessions).mockResolvedValue({
      ok: true,
      value: {
        ...workspaceSessionProjection,
        payload: { ...workspaceSessionProjection.payload, sessions: [] },
      },
    });
    render(<App />);
    expect(await screen.findByRole('heading', { level: 1, name: '从一个想法开始' })).toBeTruthy();
    expect(screen.queryByRole('heading', { name: '还没有会话' })).toBeNull();
  });

  // Writing in it keeps the page.
  test('keeps the new-conversation page while the first message is written', async () => {
    const user = userEvent.setup();
    vi.mocked(window.aura.v1.getWorkspaceSessions).mockResolvedValue({
      ok: true,
      value: {
        ...workspaceSessionProjection,
        payload: { ...workspaceSessionProjection.payload, sessions: [] },
      },
    });
    render(<App />);
    await screen.findByRole('heading', { level: 1, name: '从一个想法开始' });
    await user.type(screen.getByRole('textbox', { name: /向 Aura 提问|消息/u }), '写一个小游戏');
    expect(screen.getByRole('heading', { level: 1, name: '从一个想法开始' })).toBeTruthy();
    expect(screen.queryByRole('heading', { name: '还没有会话' })).toBeNull();
  });

  // Its message travels from the composer to its place on this page, which therefore stays while
  // the conversation is made, even when the list names the conversation first.
  test('keeps the page while the first message makes its conversation', async () => {
    const user = userEvent.setup();
    const empty = {
      ...workspaceSessionProjection,
      payload: { ...workspaceSessionProjection.payload, sessions: [] },
    };
    vi.mocked(window.aura.v1.getWorkspaceSessions).mockResolvedValue({ ok: true, value: empty });
    const create = vi.fn(() => new Promise<never>(() => undefined));
    Object.assign(window.aura.v1, { createSession: create });
    render(<App />);
    await screen.findByRole('heading', { level: 1, name: '从一个想法开始' });
    await user.type(screen.getByRole('textbox', { name: /向 Aura 提问|消息/u }), '写一个小游戏');
    await user.keyboard('{Enter}');
    await waitFor(() => expect(create).toHaveBeenCalledOnce());
    const listed = vi.mocked(window.aura.v1.onWorkspaceSessions).mock.calls.at(-1)![0];
    act(() => listed({ ...workspaceSessionProjection, revision: '2' }));
    expect(screen.getByRole('heading', { level: 2, name: '新会话' })).toBeTruthy();
    expect(document.querySelector('.new-session-sending')?.textContent).toContain('写一个小游戏');
  });
});
