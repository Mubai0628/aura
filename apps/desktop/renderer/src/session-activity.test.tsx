import { act, cleanup, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { AppSidebar } from './AppSidebar';
import { SessionList } from './SessionList';
import {
  ACTIVITY_EVERY_MS,
  useSessionActivity,
  useSessionActivityDetails,
} from './session-activity';

// The sidebar marks the
// conversations whose turn really is under way, as Core reports them, and follows them as they
// start and end.

const read = vi.fn();
beforeEach(() => {
  vi.useFakeTimers();
  read.mockReset();
  Object.defineProperty(window, 'aura', {
    configurable: true,
    value: { v1: { readAgentSessionsActivity: read } },
  });
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

const sidebar = () =>
  render(
    <AppSidebar
      activeScreen="workspace"
      demoMode={false}
      onNewSession={vi.fn()}
      onNotify={vi.fn()}
      onOpenSettings={vi.fn()}
      onSelectSession={vi.fn()}
      onSelectWorkspace={vi.fn()}
      selectedSessionId="ses_c"
      selectedWorkspaceId="wsp_1"
      workspaces={[
        {
          id: 'wsp_1',
          name: 'Mini-Game',
          root: 'C:\\Mini-Game',
          sessions: [
            { id: 'ses_a', state: 'active', title: '你好' },
            { id: 'ses_b', state: 'active', title: '分支：你好' },
            { id: 'ses_c', state: 'active', title: '新会话' },
          ],
        },
      ]}
    />,
  );

const dot = (title: string) =>
  screen.getByText(title).closest('button')!.querySelector('.session-state')!;

test('a running conversation turns its dot, a waiting one is amber, and both follow Core', async () => {
  read.mockResolvedValueOnce({
    ok: true,
    value: {
      sessions: [
        { session_id: 'ses_a', state: 'running' },
        { session_id: 'ses_b', state: 'waiting' },
      ],
    },
  });
  sidebar();
  await act(async () => {});
  expect(dot('你好').className).toContain('is-running');
  expect(dot('分支：你好').className).toContain('is-waiting');
  expect(dot('新会话').className).not.toMatch(/is-(running|waiting)/u);
  expect(screen.getByText('正在运行').className).toBe('sr-only');

  // The turn ends: the next look has nothing under way.
  read.mockResolvedValueOnce({ ok: true, value: { sessions: [] } });
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ACTIVITY_EVERY_MS);
  });
  expect(dot('你好').className).not.toContain('is-running');
  expect(read).toHaveBeenCalledTimes(2);
});

function WaitingWord({ sessionId }: { sessionId: string }) {
  return <output>{useSessionActivity().get(sessionId) ?? 'idle'}</output>;
}

test('the sidebar and the 近期活动 card share one read of what Core has under way', async () => {
  read.mockResolvedValue({
    ok: true,
    value: {
      sessions: [{ session_id: 'ses_b', state: 'waiting', waiting_for: 'sensitive_input' }],
    },
  });
  sidebar();
  render(<WaitingWord sessionId="ses_b" />);
  await act(async () => {});
  expect(screen.getByRole('status').textContent).toBe('waiting');
  expect(dot('分支：你好').className).toContain('is-waiting');
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ACTIVITY_EVERY_MS * 2);
  });
  expect(read).toHaveBeenCalledTimes(3);
});

test('a hidden window does not ask', async () => {
  const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(true);
  read.mockResolvedValue({ ok: true, value: { sessions: [] } });
  sidebar();
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ACTIVITY_EVERY_MS * 3);
  });
  expect(read).not.toHaveBeenCalled();
  hidden.mockRestore();
});

function WaitingDetail({ sessionId }: { sessionId: string }) {
  return <output>{useSessionActivityDetails().get(sessionId)?.waitingFor ?? 'none'}</output>;
}

test('detailed activity exposes waiting reason and keeps waiting above older unseen notices', async () => {
  read.mockResolvedValueOnce({
    ok: true,
    value: {
      sessions: [{ session_id: 'ses_a', state: 'waiting', waiting_for: 'question' }],
    },
  });
  render(<WaitingDetail sessionId="ses_a" />);
  await act(async () => {});
  expect(screen.getByRole('status').textContent).toBe('question');

  render(
    <SessionList
      activeScreen="workspace"
      activityDetails={
        new Map([
          ['ses_a', { state: 'waiting', waitingFor: 'question' }],
          ['ses_b', { state: 'running' }],
        ])
      }
      onSelectSession={vi.fn()}
      selectedSessionId="ses_c"
      unseenDetails={
        new Map([
          ['ses_a', 'completed'],
          ['ses_c', 'failed'],
        ])
      }
      workspace={{
        id: 'wsp_1',
        name: 'Mini-Game',
        root: 'C:\\Mini-Game',
        sessions: [
          { id: 'ses_a', state: 'active', title: '提问中' },
          { id: 'ses_b', state: 'active', title: '运行中' },
          { id: 'ses_c', state: 'active', title: '失败未看' },
        ],
      }}
    />,
  );
  const waitingRow = screen.getByText('提问中').closest('li')!;
  const runningRow = screen.getByText('运行中').closest('li')!;
  const failedRow = screen.getByText('失败未看').closest('li')!;
  expect(waitingRow.getAttribute('data-status')).toBe('waiting');
  expect(waitingRow.querySelector('.session-state')!.className).toContain('is-waiting');
  expect(screen.getByText('提问中').closest('button')!.getAttribute('title')).toBe('模型提问中');
  expect(runningRow.getAttribute('data-status')).toBe('running');
  expect(runningRow.querySelector('.session-state')!.className).toContain('is-running');
  expect(failedRow.getAttribute('data-status')).toBe('notice-failed');
  expect(failedRow.querySelector('.session-state')!.className).toContain('notice-failed');
});
