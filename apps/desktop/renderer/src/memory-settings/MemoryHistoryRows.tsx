import type { MemoryHistory, MemoryTimeline } from '@aura/contracts/generated';
import { AppIcon } from '../app-icons';
import { dayTime } from '../ui/dates';

const ACTORS: Record<string, string> = {
  model_tool: '模型',
  automatic_maintenance: '自动整理',
  external: '外部编辑',
  settings_repair: '设置页',
  settings_import: '设置页',
  settings_standing: '设置页',
  recovery: 'Aura 恢复',
};
const ACTIONS: Record<string, string> = {
  create: '新建',
  import: '导入',
  update: '修改',
  delete: '删除',
  repair: '修复',
  external_create: '在外部新建',
  external_edit: '在外部修改',
  external_delete: '在外部删除',
  interrupted_undo: '撤回中断的写入',
  interrupted_kept: '中断后已被改动，保留现状',
};

export function MemoryRecentChanges({ recent }: { recent: readonly MemoryHistory[] }) {
  return (
    <MemoryHistoryRows
      entries={recent.map((event, index) => ({
        cursor: `recent-${index}`,
        event,
        category: null,
        session_name_at_write: null,
        import_source: null,
      }))}
    />
  );
}

export function MemoryHistoryRows({
  entries,
  busy = false,
  selected = [],
  onAuthor,
  onSelect,
}: {
  entries: MemoryTimeline['entries'];
  busy?: boolean;
  selected?: readonly string[];
  onAuthor?: (session: string) => void;
  onSelect?: (id: string, checked: boolean) => void;
}) {
  return (
    <ul className="memory-changes">
      {entries.map(({ cursor, event, category, session_name_at_write, import_source }) => {
        const { id, session_id } = event;
        const title = event.title || '（无标题）';
        const from = import_source
          ? `${import_source.filename} · 任务 ${import_source.task_id}`
          : (session_name_at_write ?? (session_id ? '会话名未记' : undefined));
        return (
          <li key={cursor}>
            {onSelect ? (
              <input
                type="checkbox"
                aria-label={`选择 ${event.title || event.path}`}
                checked={id != null && selected.includes(id)}
                disabled={!id || !category}
                onChange={(change) => id && onSelect(id, change.target.checked)}
              />
            ) : null}
            <span className="memory-change-title" title={title}>
              {title}
            </span>
            {category ? <em>{category}</em> : null}
            <time dateTime={event.at}>{dayTime(event.at)}</time>
            <small>
              {ACTIONS[event.action] ?? event.action} · {ACTORS[event.actor] ?? event.actor}
              {from ? ` · ${from}` : null} · <code>{event.path}</code>
            </small>
            {onAuthor && session_id ? (
              <button
                type="button"
                className="icon-button memory-tool"
                aria-label="按该作者筛选"
                title="按该作者筛选"
                disabled={busy}
                onClick={() => onAuthor(session_id)}
              >
                <AppIcon name="filter" size={12} />
              </button>
            ) : null}
          </li>
        );
      })}
    </ul>
  );
}
