import { useEffect, useRef, useState, type ReactNode } from 'react';
import type {
  MemoryImportKind,
  MemoryImportProject,
  MemoryImportView,
  MemoryVaultRequest,
} from '@aura/contracts/generated';
import { shortDay } from '../ui/dates';
import { MemoryDialog } from './MemoryDialog';
import { userMessage } from '../agent-session/user-message';
import { failureOf } from './memory-words';
import type { useMemory } from './useMemory';

type Call = ReturnType<typeof useMemory>['call'];
type Close = (changed: boolean) => void;
const scopeKey = (vault: MemoryVaultRequest) => vault.workspace_id ?? 'global';
const GLOBAL: MemoryVaultRequest = { scope: 'global', workspace_id: null };
const importFailure = (cause: unknown) =>
  userMessage(failureOf(cause), '导入未完成。请检查所选文件后重试。');

export function MemoryImport({
  initialVault,
  call,
  close,
}: {
  initialVault: MemoryVaultRequest;
  call: Call;
  close: Close;
}) {
  const [vault, setVault] = useState(initialVault);
  const [projects, setProjects] = useState<MemoryImportProject[]>([]);
  const [error, setError] = useState('');
  const [locked, setLocked] = useState(false);
  const changed = useRef(false);
  const active = scopeKey(vault);
  useEffect(() => {
    let open = true;
    void call('memory.import.projects', {}).then(
      (value) => {
        if (open) setProjects(value.projects);
      },
      (cause: unknown) => {
        if (open) setError(importFailure(cause));
      },
    );
    return () => {
      open = false;
    };
  }, [call]);

  return (
    <MemoryDialog title="导入记忆" locked={locked} onClose={() => close(changed.current)}>
      {error ? <p role="alert">{error}</p> : null}
      <ImportTask
        into={
          <label>
            导入到
            <select
              className="small-field"
              disabled={locked}
              value={active}
              onChange={(event) => {
                const id = event.target.value;
                const project = projects.find((item) => item.workspace_id === id);
                setVault(
                  project ? { scope: 'project', workspace_id: project.workspace_id } : GLOBAL,
                );
              }}
            >
              <option value="global">全局记忆</option>
              {active !== 'global' &&
              !projects.some((project) => project.workspace_id === active) ? (
                <option value={active}>当前项目</option>
              ) : null}
              {projects.map((project) => (
                <option key={project.workspace_id} value={project.workspace_id}>
                  {project.name}
                </option>
              ))}
            </select>
          </label>
        }
        key={active}
        vault={vault}
        call={call}
        setLocked={setLocked}
        onWritten={() => {
          changed.current = true;
        }}
      />
    </MemoryDialog>
  );
}

function ImportTask({
  into,
  vault,
  call,
  setLocked,
  onWritten,
}: {
  /** Where the notes go, which stands before the ways to choose them. */
  into: ReactNode;
  vault: MemoryVaultRequest;
  call: Call;
  setLocked: (value: boolean) => void;
  onWritten: () => void;
}) {
  const [task, setTask] = useState<MemoryImportView | null>(null);
  const [overrides, setOverrides] = useState(new Map<number, boolean>());
  const [busy, setBusy] = useState(true);
  const [error, setError] = useState('');
  const [cancelling, setCancelling] = useState(false);
  const stop = useRef(false);
  const next = useRef<Promise<void> | null>(null);
  const loaded = task?.entries ?? [];

  useEffect(() => {
    let open = true;
    stop.current = false;
    void call('memory.import.get', { vault, after: null })
      .then(
        ({ task: pending }) => {
          if (open) setTask(pending ?? null);
        },
        (cause: unknown) => {
          if (open) setError(importFailure(cause));
        },
      )
      .finally(() => {
        if (open) setBusy(false);
      });
    return () => {
      open = false;
      stop.current = true;
    };
  }, [call, vault]);

  async function action(work: () => Promise<void>) {
    setBusy(true);
    setLocked(true);
    setError('');
    try {
      await work();
    } catch (cause) {
      setError(importFailure(cause));
    } finally {
      setBusy(false);
      setLocked(false);
    }
  }

  function choose(kind: MemoryImportKind) {
    void action(async () => {
      const { task: preview } = await call('memory.import.choose', { vault, kind });
      if (preview) {
        setTask(preview);
        setOverrides(new Map());
      }
    });
  }

  function writeBatches(view: MemoryImportView, confirm: boolean) {
    stop.current = false;
    next.current = action(async () => {
      const request = { vault, task_id: view.task_id };
      let current: MemoryImportView | null = view;
      if (confirm) {
        const include = [...overrides].filter(([, check]) => check).map(([index]) => index);
        const exclude = [...overrides].filter(([, check]) => !check).map(([index]) => index);
        current =
          (await call('memory.import.confirm', { ...request, include, exclude })).task ?? null;
        setTask(current);
      }
      while (!stop.current && current?.phase === 'running') {
        current = (await call('memory.import.advance', request)).task ?? null;
        if (current?.imported) onWritten();
        setTask(current);
      }
    });
  }

  async function cancel(view: MemoryImportView) {
    stop.current = true;
    setCancelling(true);
    try {
      await next.current;
      await action(async () => {
        const { task: stopped } = await call('memory.import.cancel', {
          vault,
          task_id: view.task_id,
        });
        if (stopped?.imported) onWritten();
        setTask(stopped ?? null);
      });
    } finally {
      setCancelling(false);
    }
  }

  function loadMore(view: MemoryImportView) {
    void action(async () => {
      const { task: page } = await call('memory.import.get', {
        vault,
        after: view.next_after ?? null,
      });
      if (page?.task_id === view.task_id && page.phase === view.phase) {
        setTask({ ...page, entries: [...view.entries, ...page.entries] });
      } else {
        setTask(page ?? null);
        setOverrides(new Map());
      }
    });
  }

  const running = task?.phase === 'running';
  const preview = task?.phase === 'preview';
  const selected =
    (task?.selected ?? 0) +
    [...overrides].reduce((delta, [, checked]) => delta + (checked ? 1 : -1), 0);

  return (
    <>
      <div className="memory-actions is-first">
        {into}
        <button
          type="button"
          className="button is-small memory-import-choose-files"
          disabled={busy || running || preview}
          onClick={() => choose('files')}
        >
          选择文件
        </button>
        <button
          type="button"
          className="button is-small memory-import-choose-folder"
          disabled={busy || running || preview}
          onClick={() => choose('folder')}
        >
          选择文件夹
        </button>
      </div>
      {error ? <p role="alert">{error}</p> : null}
      {task && preview ? (
        <>
          <p role="status">
            找到 {task.total} 个文件，已选 {selected} 条。
          </p>
          <ul className="memory-import-candidates">
            {loaded.map((entry) => (
              <li key={entry.index}>
                <label>
                  <input
                    type="checkbox"
                    aria-label={entry.name}
                    disabled={busy || Boolean(entry.issue)}
                    checked={overrides.get(entry.index) ?? entry.selected}
                    onChange={(event) => {
                      const checked = event.target.checked;
                      setOverrides((previous) => {
                        const update = new Map(previous);
                        if (checked === entry.selected) update.delete(entry.index);
                        else update.set(entry.index, checked);
                        return update;
                      });
                    }}
                  />{' '}
                  {entry.name}
                </label>
                {entry.title && entry.title !== entry.name ? <small>{entry.title}</small> : null}
                {entry.duplicate ? (
                  <small>正文相同</small>
                ) : entry.similar ? (
                  <small>相似笔记</small>
                ) : null}
                {entry.credentials ? <small>疑似含有凭据</small> : null}
                {entry.time_unknown ? (
                  <small>原创建时间未知</small>
                ) : entry.created_at ? (
                  <small>
                    <time dateTime={entry.created_at}>{shortDay(entry.created_at)}</time>
                  </small>
                ) : null}
                {entry.issue ? <small>{entry.issue}</small> : null}
              </li>
            ))}
          </ul>
          <div className="memory-actions">
            {typeof task.next_after === 'number' ? (
              <button
                type="button"
                className="button memory-import-more"
                disabled={busy}
                onClick={() => loadMore(task)}
              >
                加载更多候选
              </button>
            ) : null}
            <button
              type="button"
              className="button memory-import-confirm"
              disabled={busy || selected === 0}
              onClick={() => writeBatches(task, true)}
            >
              导入所选笔记
            </button>
            <button
              type="button"
              className="button memory-import-cancel"
              disabled={busy}
              onClick={() => void cancel(task)}
            >
              取消导入
            </button>
          </div>
        </>
      ) : null}
      {task && !preview ? (
        <>
          <p role="status">
            已导入 {task.imported} / {task.selected}
            {task.phase === 'cancelled' ? ' · 已取消，已导入的笔记已保留' : null}
          </p>
          {loaded.length > 0 ? (
            <ul className="memory-import-candidates" aria-label="跳过的所选文件">
              {loaded.map((entry) => (
                <li key={entry.index}>
                  {entry.name}
                  <small>{entry.issue}</small>
                </li>
              ))}
            </ul>
          ) : null}
          {typeof task.next_after === 'number' ? (
            <button
              type="button"
              className="button memory-import-more"
              disabled={busy}
              onClick={() => loadMore(task)}
            >
              加载更多跳过的文件
            </button>
          ) : null}
        </>
      ) : null}
      {task && running ? (
        <div className="memory-actions">
          <button
            type="button"
            className="button memory-import-resume"
            disabled={busy || cancelling}
            onClick={() => writeBatches(task, false)}
          >
            继续导入
          </button>
          <button
            type="button"
            className="button memory-import-cancel"
            disabled={cancelling}
            onClick={() => void cancel(task)}
          >
            取消导入
          </button>
        </div>
      ) : null}
    </>
  );
}
