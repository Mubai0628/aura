import { useState } from 'react';
import { ToolIcon } from '../tool-icon';
import { PickList, type PickRow } from '../ui/PickList';
import { PageAlert, SettingsPage } from '../ui/SettingsPage';
import { useWorkspaceSessions } from '../workspace-session-store';
import { worktreeParents } from '../worktree-links';
import { deleteFailure, restoreFailure } from './failure-words';
import { deleteArchivedWorkspace } from './workspace-lifecycle';

const settled = async (asked: Promise<{ ok: boolean; error?: unknown }>) => {
  const result = await asked;
  if (!result.ok) throw result.error;
};

/** How many failures are told one by one. */
const TOLD = 3;

/**
 * 设置 → 归档: the archived conversations and Workspaces, put back in the sidebar or deleted for
 * good, several at once.
 */
export function ArchiveSettings() {
  const projection = useWorkspaceSessions().projection?.payload;
  const [problems, setProblems] = useState<readonly string[]>([]);
  // Done here, and not yet taken off the list by Core.
  const [gone, setGone] = useState<ReadonlySet<string>>(new Set());
  const all = projection?.workspaces ?? [];
  // A worktree's workspace is archived with the worktree; it is not the user's to restore.
  const worktrees = worktreeParents(projection);
  const workspaces = all.filter(
    (workspace) => workspace.state === 'archived' && !worktrees.has(workspace.workspace_id),
  );
  const sessions = (projection?.sessions ?? []).filter((session) => session.state === 'archived');
  const archived = new Set([
    ...workspaces.map((workspace) => workspace.workspace_id),
    ...sessions.map((session) => session.session_id),
  ]);
  if ([...gone].some((id) => !archived.has(id)))
    setGone(new Set([...gone].filter((id) => archived.has(id))));
  const within = (workspaceId: string) =>
    (projection?.sessions ?? []).filter(
      (session) => session.workspace_id === workspaceId && session.state !== 'subagent',
    ).length;
  const nameOf = (id: string) =>
    workspaces.find((workspace) => workspace.workspace_id === id)?.display_name ??
    (sessions.find((session) => session.session_id === id)?.title || '新会话');
  const isWorkspace = (id: string) => workspaces.some((item) => item.workspace_id === id);

  const each = async (
    ids: readonly string[],
    work: (id: string) => Promise<void>,
    failed: (error: unknown) => string,
  ) => {
    setProblems([]);
    const done: string[] = [];
    const said: string[] = [];
    for (const id of ids) {
      try {
        await work(id);
        done.push(id);
      } catch (reason) {
        said.push(`${nameOf(id)}：${failed(reason)}`);
      }
    }
    setProblems(said);
    return { done, settle: () => setGone((now) => new Set([...now, ...done])) };
  };
  // A conversation goes before its Workspace, which would take it along; it comes back after it.
  const ordered = (ids: readonly string[], first: 'sessions' | 'workspaces') => {
    const places = ids.filter(isWorkspace);
    const talks = ids.filter((id) => !isWorkspace(id));
    return first === 'sessions' ? [...talks, ...places] : [...places, ...talks];
  };
  const question = (ids: readonly string[]) => {
    const places = ids.filter(isWorkspace);
    const talks = ids.length - places.length;
    const inside = places.reduce((sum, id) => sum + within(id), 0);
    const what = [
      places.length ? `${places.length} 个工作区（${inside} 个会话）` : '',
      talks ? `${talks} 个会话` : '',
    ].filter(Boolean);
    return `永久删除 ${what.join('和 ')}？不能恢复`;
  };
  const rows: PickRow[] = [
    ...workspaces.map((workspace) => ({
      id: workspace.workspace_id,
      words: `${workspace.display_name} ${workspace.selected_root}`,
      group: 'workspace',
      label: `工作区 ${workspace.display_name}`,
      content: (
        <>
          <span className="is-wide" title={workspace.selected_root}>
            {workspace.display_name}
          </span>
          <small>
            {within(workspace.workspace_id)} 个会话 · {workspace.selected_root}
          </small>
        </>
      ),
    })),
    ...sessions.map((session) => {
      const title = session.title || '新会话';
      const place =
        all.find((workspace) => workspace.workspace_id === session.workspace_id)?.display_name ??
        '';
      return {
        id: session.session_id,
        words: `${title} ${place}`,
        group: 'session',
        label: `会话 ${title}`,
        content: (
          <>
            <span className="is-wide" title={title}>
              {title}
            </span>
            <small>{place}</small>
          </>
        ),
      };
    }),
  ].filter((row) => !gone.has(row.id));
  return (
    <SettingsPage title="归档">
      <div className="tile">
        <PickList
          filters={[
            ['session', '会话'],
            ['workspace', '工作区'],
          ]}
          label="归档"
          noun="归档"
          rows={rows}
          size={20}
          actions={[
            {
              name: '恢复',
              icon: <ToolIcon name="undo-2" size={16} />,
              run: (ids) =>
                each(
                  ordered(ids, 'workspaces'),
                  (id) =>
                    settled(
                      isWorkspace(id)
                        ? window.aura.v1.restoreWorkspace({ workspace_id: id })
                        : window.aura.v1.restoreSession({ session_id: id }),
                    ),
                  restoreFailure,
                ),
            },
            {
              name: '永久删除',
              icon: <ToolIcon name="trash" size={16} />,
              tone: 'danger',
              ask: (_, ids) => question(ids),
              about:
                '会删除对话、过程与审计记录；删除工作区还会删除它的记忆索引。文件夹里的内容（包括 .memories）不受影响。',
              run: (ids) =>
                each(
                  ordered(ids, 'sessions'),
                  (id) =>
                    isWorkspace(id)
                      ? deleteArchivedWorkspace(id)
                      : settled(window.aura.v1.deleteSession({ session_id: id })),
                  deleteFailure,
                ),
            },
          ]}
        />
      </div>
      {problems.slice(0, TOLD).map((problem) => (
        <PageAlert key={problem}>{problem}</PageAlert>
      ))}
      {problems.length > TOLD ? (
        <PageAlert>另有 {problems.length - TOLD} 项没有完成。</PageAlert>
      ) : null}
    </SettingsPage>
  );
}
