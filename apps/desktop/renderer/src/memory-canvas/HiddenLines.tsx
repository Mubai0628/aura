import { useEffect, useState } from 'react';
import type { GraphLinkId, WorkspaceId } from '@aura/contracts/generated';
import { ToolIcon } from '../tool-icon';
import { PickList } from '../ui/PickList';
import { nodeKey } from './graph-store';
import type { MemoryCall } from './useMemoryGraph';

const key = (link: GraphLinkId) => `${nodeKey(link.a)}|${nodeKey(link.b)}`;
const OUT_OF_VIEW = '不在当前视图的记忆';

/** The hidden lines of the canvas in view: a project's own, or those between global memories. */
export function HiddenLines({
  call,
  workspaceId,
  titleOf,
  onRestore,
  version,
}: {
  call: MemoryCall | undefined;
  workspaceId: WorkspaceId | undefined;
  titleOf: (id: GraphLinkId['a']) => string | undefined;
  /** Answers which of them are shown again. */
  onRestore: (links: readonly GraphLinkId[]) => Promise<readonly GraphLinkId[]>;
  /** Changes whenever a line is hidden or an edit is undone, so the list is read again. */
  version: number;
}) {
  const [links, setLinks] = useState<readonly GraphLinkId[]>();
  const [error, setError] = useState<string>();
  useEffect(() => {
    if (!call) return;
    let disposed = false;
    call('memory.canvas.hidden', { workspace_id: workspaceId ?? null }).then(
      (result) => {
        if (disposed) return;
        setLinks(result.links);
        setError(undefined);
      },
      () => {
        if (!disposed) setError('隐藏线读取失败，请稍后再试。');
      },
    );
    return () => {
      disposed = true;
    };
  }, [call, workspaceId, version]);
  return (
    <>
      {error ? <p role="alert">{error}</p> : null}
      <PickList
        label="隐藏线"
        noun="隐藏线"
        loading={!links && !error}
        filters={
          workspaceId
            ? [
                ['inside', '项目内'],
                ['across', '跨到全局'],
              ]
            : undefined
        }
        rows={(links ?? []).map((link) => {
          const a = titleOf(link.a) ?? OUT_OF_VIEW;
          const b = titleOf(link.b) ?? OUT_OF_VIEW;
          return {
            id: key(link),
            words: `${a} ${b}`,
            group: link.a.kind === link.b.kind ? 'inside' : 'across',
            label: `${a} 与 ${b}`,
            content: (
              <>
                <span title={a}>{a}</span>
                <b />
                <span title={b}>{b}</span>
              </>
            ),
          };
        })}
        actions={[
          {
            name: '恢复',
            icon: <ToolIcon name="undo-2" size={16} />,
            run: async (ids) => {
              const wanted = new Set(ids);
              const shown = await onRestore((links ?? []).filter((link) => wanted.has(key(link))));
              const done = new Set(shown.map(key));
              return {
                done: [...done],
                settle: () => setLinks((now) => now?.filter((link) => !done.has(key(link)))),
              };
            },
          },
        ]}
      />
    </>
  );
}
