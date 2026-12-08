import { useEffect, useState } from 'react';
import type { MemoryForgottenNote, WorkspaceId } from '@aura/contracts/generated';
import { ToolIcon } from '../tool-icon';
import { dayTime, shortDay } from '../ui/dates';
import { PickList } from '../ui/PickList';
import { STATUS_LABEL } from './canvas-words';
import type { MemoryCall } from './useMemoryGraph';

/** The forgotten notes of the canvas in view: a project's own, or the global ones. */
export function ForgottenNotes({
  call,
  workspaceId,
  failure,
  onRecall,
  version,
}: {
  call: MemoryCall | undefined;
  workspaceId: WorkspaceId | undefined;
  failure: (cause: unknown, fallback: string) => string;
  /** Answers which of them were restored. */
  onRecall: (notes: readonly MemoryForgottenNote[]) => Promise<readonly MemoryForgottenNote[]>;
  /** Changes whenever a note is forgotten or an edit is undone, so the list is read again. */
  version: number;
}) {
  const [notes, setNotes] = useState<readonly MemoryForgottenNote[]>();
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string>();
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    if (!call) return;
    let disposed = false;
    const vault = workspaceId
      ? ({ scope: 'project', workspace_id: workspaceId } as const)
      : ({ scope: 'global', workspace_id: null } as const);
    const read = async () => {
      const found: MemoryForgottenNote[] = [];
      let after: string | null = null;
      try {
        do {
          const page: { notes: MemoryForgottenNote[]; after?: string | null } = await call(
            'memory.vault.forgotten',
            { vault, after },
          );
          if (disposed) return;
          found.push(...page.notes);
          after = page.after ?? null;
          // A list that is read again stays until as much of it has come.
          const more = after !== null;
          setNotes((now) => (more && now && now.length > found.length ? now : [...found]));
        } while (after);
        setError(undefined);
      } catch (cause) {
        if (!disposed) setError(failure(cause, '遗忘的记忆读取失败，请稍后再试。'));
      }
      if (!disposed) setLoading(false);
    };
    void read();
    return () => {
      disposed = true;
    };
  }, [call, workspaceId, failure, version, attempt]);
  return (
    <>
      {error ? (
        <p role="alert">
          {error}
          <button
            type="button"
            className="button is-small"
            onClick={() => setAttempt((now) => now + 1)}
          >
            重试
          </button>
        </p>
      ) : null}
      <PickList
        label="遗忘记忆"
        noun="遗忘记忆"
        loading={loading}
        rows={(notes ?? []).map((note) => ({
          id: note.id,
          words: `${note.title} ${note.path}`,
          label: note.title,
          content: (
            <>
              <span className="is-wide" title={describe(note)}>
                {note.title}
              </span>
              {note.forgotten_at ? (
                <time dateTime={note.forgotten_at}>{shortDay(note.forgotten_at)}</time>
              ) : null}
            </>
          ),
        }))}
        actions={[
          {
            name: '恢复',
            icon: <ToolIcon name="undo-2" size={16} />,
            run: async (ids) => {
              const wanted = new Set(ids);
              const back = await onRecall((notes ?? []).filter((note) => wanted.has(note.id)));
              const done = new Set<string>(back.map((note) => note.id));
              return {
                done: [...done],
                settle: () => setNotes((now) => now?.filter((note) => !done.has(note.id))),
              };
            },
          },
        ]}
      />
    </>
  );
}

function describe(note: MemoryForgottenNote): string {
  const parts = [note.title, note.path];
  parts.push(note.forgotten_at ? `遗忘于 ${dayTime(note.forgotten_at)}` : '遗忘时间未记录');
  if (note.restore_to !== 'active')
    parts.push(`恢复后为${STATUS_LABEL[note.restore_to] ?? note.restore_to}`);
  return parts.join('\n');
}
