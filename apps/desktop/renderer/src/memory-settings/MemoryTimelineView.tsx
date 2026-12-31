import type {
  MemoryBatchRead,
  MemoryHistory,
  MemoryTimeline,
  MemoryTimelineQuery,
  MemoryVaultRequest,
} from '@aura/contracts/generated';
import { useCallback, useEffect, useRef, useState } from 'react';
import { AppIcon } from '../app-icons';
import { Stone } from '../ui/Stone';
import type { useMemory } from './useMemory';
import { MemoryNoteDetails } from './MemoryNoteDetails';
import { MemoryHistoryRows, MemoryRecentChanges } from './MemoryHistoryRows';

const FIRST: MemoryTimelineQuery = {
  author_session_id: null,
  since: null,
  until: null,
  category: null,
  before: null,
  limit: 20,
};

export function MemoryTimelineView({
  vault: { scope, workspace_id },
  call,
  recent,
}: {
  vault: MemoryVaultRequest;
  call: ReturnType<typeof useMemory>['call'];
  recent: MemoryHistory[];
}) {
  const [page, setPage] = useState<MemoryTimeline>();
  const [selected, setSelected] = useState<string[]>([]);
  const [notes, setNotes] = useState<MemoryBatchRead>();
  const [busy, setBusy] = useState(false);
  const busyRef = useRef(false);
  const [issue, setIssue] = useState('');
  const last = useRef(FIRST);
  const load = useCallback(
    async (query: MemoryTimelineQuery) => {
      if (busyRef.current) return;
      busyRef.current = true;
      setBusy(true);
      setIssue('');
      setNotes(undefined);
      setSelected([]);
      try {
        setPage(
          await call('memory.vault.timeline', {
            vault: { scope, workspace_id: workspace_id ?? null },
            query,
          }),
        );
        last.current = query;
      } catch {
        setIssue('暂时无法读取记忆时间线；可检查筛选条件后重试。');
      } finally {
        busyRef.current = false;
        setBusy(false);
      }
    },
    [call, scope, workspace_id],
  );
  useEffect(() => {
    let active = true;
    queueMicrotask(() => {
      if (active) void load(FIRST);
    });
    return () => {
      active = false;
    };
  }, [load]);
  const vault = { scope, workspace_id: workspace_id ?? null };
  const readSelected = async () => {
    if (busyRef.current) return;
    const [first, ...rest] = selected;
    if (first === undefined) return;
    busyRef.current = true;
    setBusy(true);
    setIssue('');
    try {
      setNotes(await call('memory.vault.read_many', { vault, ids: [first, ...rest] }));
    } catch {
      setIssue('未能读取所选记忆；请减少数量或刷新。');
    } finally {
      busyRef.current = false;
      setBusy(false);
    }
  };
  const setStanding = async (id: string, hash: string, enabled: boolean) => {
    if (busyRef.current) return;
    busyRef.current = true;
    setBusy(true);
    setIssue('');
    try {
      const note = await call('memory.vault.standing.set', {
        vault,
        id,
        expected_hash: hash,
        enabled,
      });
      setNotes((old) => {
        if (!old) return old;
        const ids = (old.standing_ids ?? []).filter((item) => item !== id);
        return {
          ...old,
          standing_ids: note.enabled ? [...ids, id] : ids,
          notes: old.notes.map((entry) =>
            entry.note.metadata.id === id ? { ...entry, hash: note.hash } : entry,
          ),
        };
      });
    } catch {
      setIssue('常驻标记未确认更新。请重新读取该笔记后再试。');
    } finally {
      busyRef.current = false;
      setBusy(false);
    }
  };
  return (
    <div className="memory-timeline">
      <form
        onSubmit={(event) => {
          event.preventDefault();
          const fields = new FormData(event.currentTarget);
          const text = (key: string) => String(fields.get(key) ?? '').trim() || null;
          const time = (key: string) => {
            const value = text(key);
            return value ? new Date(value).toISOString() : null;
          };
          void load({
            ...FIRST,
            category: text('category'),
            author_session_id: text('author'),
            since: time('from'),
            until: time('to'),
          });
        }}
      >
        <label>
          作者会话 ID
          <input className="line-field" name="author" spellCheck={false} />
        </label>
        <label>
          类别
          <input className="line-field" name="category" maxLength={64} />
        </label>
        <label>
          开始
          <input className="line-field" name="from" type="datetime-local" />
        </label>
        <label title="不含这一刻">
          截止
          <input className="line-field" name="to" type="datetime-local" />
        </label>
        <Stone label="筛选" submit disabled={busy}>
          <AppIcon name="filter" />
        </Stone>
      </form>
      {issue ? <p role="alert">{issue}</p> : null}
      {busy && !page ? <p role="status">正在读取…</p> : null}
      {page?.incomplete ? <p role="status">索引未完整，请稍后重试或重建索引。</p> : null}
      {page?.entries.length === 0 ? <p>没有符合条件的修改记录。</p> : null}
      {page ? (
        <MemoryHistoryRows
          entries={page.entries}
          selected={selected}
          busy={busy}
          onAuthor={(session) =>
            void load({ ...last.current, author_session_id: session, before: null })
          }
          onSelect={(id, checked) =>
            setSelected((old) =>
              checked ? [...new Set([...old, id])] : old.filter((item) => item !== id),
            )
          }
        />
      ) : (
        <MemoryRecentChanges recent={recent} />
      )}
      <div className="memory-actions">
        {page?.before ? (
          <button
            type="button"
            className="button is-small"
            disabled={busy}
            onClick={() => void load({ ...last.current, before: page.before ?? null })}
          >
            较早记录
          </button>
        ) : null}
        <button
          type="button"
          className="button is-small"
          disabled={busy || selected.length === 0}
          onClick={() => void readSelected()}
        >
          读取所选记忆
        </button>
      </div>
      {notes?.notes.map((entry) => {
        const id = entry.note.metadata.id;
        return (
          <MemoryNoteDetails
            key={entry.path}
            entry={entry}
            unknown={notes.unknown_fields?.[id] ?? []}
            standing={notes.standing_ids?.includes(id) ?? false}
            standingBusy={busy}
            onStanding={(enabled) => void setStanding(id, entry.hash, enabled)}
          />
        );
      })}
      {notes?.missing_ids.length ? <p>部分记忆已移动、删除或不可读，请刷新。</p> : null}
    </div>
  );
}
