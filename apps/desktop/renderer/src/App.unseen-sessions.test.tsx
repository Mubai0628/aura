import { act, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, test, vi } from 'vitest';
import { App } from './App';
import { installAppTestEnvironment, workspaceSessionProjection } from './app-test-fixtures';

installAppTestEnvironment();

const OTHER_WORKSPACE = 'wsp_01ARZ3NDEKTSV4RRFFQ69G5FAW';
const OTHER_SESSION = 'ses_01ARZ3NDEKTSV4RRFFQ69G5FAW';

function twoWorkspaces() {
  vi.mocked(window.aura.v1.getWorkspaceSessions).mockResolvedValue({
    ok: true,
    value: {
      ...workspaceSessionProjection,
      payload: {
        sessions: [
          ...workspaceSessionProjection.payload.sessions,
          {
            session_id: OTHER_SESSION,
            workspace_id: OTHER_WORKSPACE,
            title: '另一个工作区的会话',
            state: 'idle',
          },
        ],
        workspaces: [
          ...workspaceSessionProjection.payload.workspaces,
          {
            workspace_id: OTHER_WORKSPACE,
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

test('a conversation whose notification was not looked at is red in the sidebar, and its closed workspace is marked', async () => {
  twoWorkspaces();
  let send: ((sessionIds: string[]) => void) | undefined;
  const stop = vi.fn();
  Object.assign(window.aura.v1, {
    notifications: {
      setForegroundSession: vi.fn(),
      onNotificationOpen: () => () => undefined,
      onUnseenSessions: (listener: (sessionIds: string[]) => void) => {
        send = listener;
        return stop;
      },
    },
  });
  const user = userEvent.setup();
  const view = render(<App />);
  const expand = await screen.findByRole('button', { name: '展开 第二个工作区' });
  expect(screen.queryByRole('img', { name: '有新通知' })).toBeNull();
  act(() => send!([OTHER_SESSION]));
  expect(screen.getByRole('img', { name: '有新通知' })).toBeTruthy();
  await user.click(expand);
  const row = screen.getByRole('button', { name: /^另一个工作区的会话\s*有新通知$/u });
  const dot = () => row.querySelector('.session-state')!;
  expect(dot().classList.contains('has-notice')).toBe(true);
  // Open, the workspace shows the conversation's own dot instead.
  expect(screen.queryByRole('img', { name: '有新通知' })).toBeNull();
  // Looked at: Main says so, and the dot goes with the one on the taskbar button.
  act(() => send!([]));
  expect(dot().classList.contains('has-notice')).toBe(false);
  view.unmount();
  expect(stop).toHaveBeenCalled();
});

test('typed unseen details distinguish completed vs failed and surface foreground in-app notices', async () => {
  twoWorkspaces();
  let sendDetails:
    | ((entries: Array<{ sessionId: string; kind: 'completed' | 'failed' | 'question' }>) => void)
    | undefined;
  let sendInApp:
    | ((notice: { sessionId: string; kind: 'question'; title: string; body: string }) => void)
    | undefined;
  Object.assign(window.aura.v1, {
    notifications: {
      setForegroundSession: vi.fn(),
      onNotificationOpen: () => () => undefined,
      onUnseenSessions: () => () => undefined,
      onUnseenDetails: (
        listener: (
          entries: Array<{ sessionId: string; kind: 'completed' | 'failed' | 'question' }>,
        ) => void,
      ) => {
        sendDetails = listener;
        return () => undefined;
      },
      onInAppNotice: (
        listener: (notice: {
          sessionId: string;
          kind: 'question';
          title: string;
          body: string;
        }) => void,
      ) => {
        sendInApp = listener;
        return () => undefined;
      },
    },
  });
  const user = userEvent.setup();
  render(<App />);
  const expand = await screen.findByRole('button', { name: '展开 第二个工作区' });
  act(() => sendDetails!([{ sessionId: OTHER_SESSION, kind: 'question' }]));
  expect(screen.getByRole('img', { name: '等待你处理' })).toBeTruthy();

  act(() =>
    sendInApp!({
      sessionId: OTHER_SESSION,
      kind: 'question',
      title: '等待你的回答',
      body: '「另一个工作区的会话」模型在等你回答或决定',
    }),
  );
  expect(screen.getByText('等待你的回答')).toBeTruthy();

  await user.click(expand);
  const row = screen.getByRole('button', { name: /^另一个工作区的会话\s*模型提问中$/u });
  expect(row.closest('li')!.getAttribute('data-status')).toBe('waiting');
  act(() => sendDetails!([{ sessionId: OTHER_SESSION, kind: 'completed' }]));
  expect(screen.queryByText('等待你的回答')).toBeNull();
  expect(row.closest('li')!.getAttribute('data-status')).toBe('notice-completed');
  act(() => sendDetails!([{ sessionId: OTHER_SESSION, kind: 'failed' }]));
  expect(row.closest('li')!.getAttribute('data-status')).toBe('notice-failed');
});

test('withdraws an expired waiting in-app notice once Main clears unseen details', async () => {
  twoWorkspaces();
  type Kind = 'approval' | 'question' | 'completed' | 'failed';
  let sendDetails: ((entries: Array<{ sessionId: string; kind: Kind }>) => void) | undefined;
  let sendInApp:
    ((notice: { sessionId: string; kind: Kind; title: string; body: string }) => void) | undefined;
  Object.assign(window.aura.v1, {
    notifications: {
      setForegroundSession: vi.fn(),
      onNotificationOpen: () => () => undefined,
      onUnseenSessions: () => () => undefined,
      onUnseenDetails: (listener: (entries: Array<{ sessionId: string; kind: Kind }>) => void) => {
        sendDetails = listener;
        return () => undefined;
      },
      onInAppNotice: (
        listener: (notice: { sessionId: string; kind: Kind; title: string; body: string }) => void,
      ) => {
        sendInApp = listener;
        return () => undefined;
      },
    },
  });
  render(<App />);
  await screen.findByRole('button', { name: '展开 第二个工作区' });

  act(() => {
    sendDetails!([{ sessionId: OTHER_SESSION, kind: 'approval' }]);
    sendInApp!({
      sessionId: OTHER_SESSION,
      kind: 'approval',
      title: '需要审批',
      body: '「另一个工作区的会话」有操作等你批准',
    });
  });
  expect(screen.getByText('需要审批')).toBeTruthy();

  act(() => sendDetails!([]));
  expect(screen.queryByText('需要审批')).toBeNull();
});

test('replaces an approval in-app notice when the session completes and leaves no stale approval after auto-dismiss', async () => {
  twoWorkspaces();
  type Kind = 'approval' | 'question' | 'completed' | 'failed';
  let sendDetails: ((entries: Array<{ sessionId: string; kind: Kind }>) => void) | undefined;
  let sendInApp:
    ((notice: { sessionId: string; kind: Kind; title: string; body: string }) => void) | undefined;
  Object.assign(window.aura.v1, {
    notifications: {
      setForegroundSession: vi.fn(),
      onNotificationOpen: () => () => undefined,
      onUnseenSessions: () => () => undefined,
      onUnseenDetails: (listener: (entries: Array<{ sessionId: string; kind: Kind }>) => void) => {
        sendDetails = listener;
        return () => undefined;
      },
      onInAppNotice: (
        listener: (notice: { sessionId: string; kind: Kind; title: string; body: string }) => void,
      ) => {
        sendInApp = listener;
        return () => undefined;
      },
    },
  });
  render(<App />);
  await screen.findByRole('button', { name: '展开 第二个工作区' });

  vi.useFakeTimers();
  try {
    act(() => {
      sendDetails!([{ sessionId: OTHER_SESSION, kind: 'approval' }]);
      sendInApp!({
        sessionId: OTHER_SESSION,
        kind: 'approval',
        title: '需要审批',
        body: '「另一个工作区的会话」有操作等你批准',
      });
    });
    expect(screen.getByText('需要审批')).toBeTruthy();

    act(() => {
      sendDetails!([{ sessionId: OTHER_SESSION, kind: 'completed' }]);
      sendInApp!({
        sessionId: OTHER_SESSION,
        kind: 'completed',
        title: '任务完成',
        body: '「另一个工作区的会话」任务已完成',
      });
    });
    expect(screen.queryByText('需要审批')).toBeNull();
    expect(screen.getByText('任务完成')).toBeTruthy();

    act(() => vi.advanceTimersByTime(6_000));
    expect(screen.queryByText('任务完成')).toBeNull();
    expect(screen.queryByText('需要审批')).toBeNull();
  } finally {
    vi.useRealTimers();
  }
});
