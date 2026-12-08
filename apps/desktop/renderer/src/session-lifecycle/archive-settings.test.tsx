import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, test, vi } from 'vitest';
import { ArchiveSettings } from './ArchiveSettings';
import { answerWorkspaceLifecycle } from './workspace-lifecycle';

vi.mock('../workspace-session-store', () => ({
  useWorkspaceSessions: () => ({
    loading: false,
    projection: {
      payload: {
        workspaces: [
          {
            workspace_id: 'wsp_old',
            display_name: '旧项目',
            selected_root: 'C:\\Old',
            state: 'archived',
            revision: '5',
          },
          {
            workspace_id: 'wsp_live',
            display_name: '当前项目',
            selected_root: 'C:\\Live',
            state: 'online',
            revision: '2',
          },
        ],
        sessions: [
          { session_id: 'ses_old', workspace_id: 'wsp_old', title: '旧会话', state: 'idle' },
          {
            session_id: 'ses_kept',
            workspace_id: 'wsp_live',
            title: '收起的会话',
            state: 'archived',
          },
          { session_id: 'ses_live', workspace_id: 'wsp_live', title: '进行中', state: 'idle' },
        ],
      },
    },
  }),
}));

afterEach(cleanup);

const tick = (name: string) => fireEvent.click(screen.getByRole('checkbox', { name }));
const press = (name: string) => fireEvent.click(screen.getByRole('button', { name }));
const stub = (v1: Record<string, unknown>) =>
  Object.defineProperty(window, 'aura', { configurable: true, value: { v1 } });

test('lists what is archived; restores several at once, a Workspace before its conversations', async () => {
  const asked: string[] = [];
  stub({
    restoreWorkspace: vi.fn(async ({ workspace_id }: { workspace_id: string }) => {
      asked.push(workspace_id);
      return { ok: true, value: {} };
    }),
    restoreSession: vi.fn(async ({ session_id }: { session_id: string }) => {
      asked.push(session_id);
      return { ok: true, value: {} };
    }),
  });
  render(<ArchiveSettings />);
  const list = screen.getByRole('region', { name: '归档' });
  expect(list.textContent).toContain('旧项目1 个会话 · C:\\Old');
  expect(list.textContent).toContain('收起的会话当前项目');
  expect(list.textContent).not.toContain('进行中');
  fireEvent.click(screen.getByRole('radio', { name: '工作区' }));
  expect(screen.queryByRole('checkbox', { name: '会话 收起的会话' })).toBeNull();
  fireEvent.click(screen.getByRole('radio', { name: '全部' }));

  tick('会话 收起的会话');
  tick('工作区 旧项目');
  press('恢复选中的归档');
  await waitFor(() => expect(asked).toEqual(['wsp_old', 'ses_kept']));
  // Gone from the list at once, before Core's own list says so.
  await waitFor(() => expect(screen.getByText('没有归档')).toBeTruthy());
});

// Deleting happens here, after archiving, and only here.
test('a Workspace and a conversation are deleted after confirming, the preparation answered with no buffers', async () => {
  let prepare: ((value: unknown) => void) | undefined;
  const order: string[] = [];
  const v1 = {
    deleteSession: vi.fn(async () => {
      order.push('session');
      return { ok: true, value: { session_id: 'ses_kept' } };
    }),
    onWorkspaceLifecyclePrepare: vi.fn((listener: (value: unknown) => void) => {
      prepare = listener;
      return () => undefined;
    }),
    archiveWorkspace: vi.fn(),
    deleteWorkspace: vi.fn(async () => {
      order.push('workspace');
      prepare?.({
        operation_id: 'wlo_B',
        lifecycle_revision: '1',
        workspace_id: 'wsp_old',
        operation: 'permanent_delete',
        deadline_at: '2026-10-18T00:00:30Z',
      });
      return {
        ok: true,
        value: { operation_id: 'wlo_B', lifecycle_revision: '1', state: 'preparing' },
      };
    }),
    acknowledgeWorkspaceLifecycle: vi.fn(async (ack: { operation_id: string }) => ({
      ok: true,
      value: { operation_id: ack.operation_id, state: 'completed' },
    })),
  };
  stub(v1);
  const stop = answerWorkspaceLifecycle();
  render(<ArchiveSettings />);

  tick('工作区 旧项目');
  tick('会话 收起的会话');
  press('永久删除选中的归档');
  const question = screen.getByText('永久删除 1 个工作区（1 个会话）和 1 个会话？不能恢复');
  expect(question.title).toContain('.memories');
  expect(order).toEqual([]);
  press('确认永久删除');
  await waitFor(() => expect(screen.getByText('没有归档')).toBeTruthy());
  expect(order).toEqual(['session', 'workspace']);
  expect(v1.deleteWorkspace).toHaveBeenCalledWith({ workspace_id: 'wsp_old' });
  // Already archived: deleting never archives on the way.
  expect(v1.archiveWorkspace).not.toHaveBeenCalled();
  expect(v1.acknowledgeWorkspaceLifecycle.mock.calls.map(([ack]) => ack)).toEqual([
    { buffers: [], lifecycle_revision: '1', operation_id: 'wlo_B', workspace_id: 'wsp_old' },
  ]);
  stop();
});

test('a refused delete says why and can be tried again', async () => {
  const deleteSession = vi
    .fn()
    .mockResolvedValueOnce({
      ok: false,
      error: {
        code: 'broker.dispatch_unavailable',
        message: 'session.not_archived: 请先归档这个会话，再到“设置 → 归档”里删除。',
      },
    })
    .mockResolvedValueOnce({ ok: true, value: { session_id: 'ses_kept' } });
  stub({ deleteSession });
  render(<ArchiveSettings />);

  tick('会话 收起的会话');
  press('永久删除选中的归档');
  press('确认永久删除');
  await waitFor(() =>
    expect(screen.getByRole('alert').textContent).toBe(
      '收起的会话：没有删除：请先归档这个会话，再到“设置 → 归档”里删除。',
    ),
  );
  // Still ticked, so it is one press to try again.
  press('永久删除选中的归档');
  press('确认永久删除');
  await waitFor(() =>
    expect(screen.queryByRole('checkbox', { name: '会话 收起的会话' })).toBeNull(),
  );
  expect(screen.queryByRole('alert')).toBeNull();
  expect(deleteSession).toHaveBeenCalledTimes(2);
});

test('an empty archive says so', async () => {
  vi.resetModules();
  vi.doMock('../workspace-session-store', () => ({
    useWorkspaceSessions: () => ({
      loading: false,
      projection: { payload: { workspaces: [], sessions: [] } },
    }),
  }));
  const { ArchiveSettings: Empty } = await import('./ArchiveSettings');
  render(<Empty />);
  expect(screen.getByText('没有归档')).toBeTruthy();
  vi.doUnmock('../workspace-session-store');
});
