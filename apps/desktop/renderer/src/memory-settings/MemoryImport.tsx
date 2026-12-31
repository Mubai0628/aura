import { useCallback, useEffect, useId, useRef, useState, type ReactNode } from 'react';
import type {
  MemoryImportDefaultModel,
  MemoryImportKind,
  MemoryImportMode,
  MemoryImportProject,
  MemoryImportView,
  MemoryVaultRequest,
} from '@aura/contracts/generated';
import { shortDay } from '../ui/dates';
import { MemoryDialog } from './MemoryDialog';
import { userMessage } from '../agent-session/user-message';
import { failureOf } from './memory-words';
import { useImportScan } from './useImportScan';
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
  const [defaultModel, setDefaultModel] = useState<MemoryImportDefaultModel | null>(null);
  const [error, setError] = useState('');
  const [locked, setLocked] = useState(false);
  const changed = useRef(false);
  const active = scopeKey(vault);
  useEffect(() => {
    let open = true;
    void call('memory.import.projects', {}).then(
      (value) => {
        if (open) {
          setProjects(value.projects);
          setDefaultModel(value.default_model ?? null);
        }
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
        defaultModel={defaultModel}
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
  defaultModel,
  call,
  setLocked,
  onWritten,
}: {
  /** Where the notes go, which stands before the ways to choose them. */
  into: ReactNode;
  vault: MemoryVaultRequest;
  defaultModel: MemoryImportDefaultModel | null;
  call: Call;
  setLocked: (value: boolean) => void;
  onWritten: () => void;
}) {
  const [task, setTask] = useState<MemoryImportView | null>(null);
  const [overrides, setOverrides] = useState(new Map<number, boolean>());
  const [busy, setBusy] = useState(true);
  const [error, setError] = useState('');
  const [cancelling, setCancelling] = useState(false);
  const [choosing, setChoosing] = useState(false);
  const [pendingKind, setPendingKind] = useState<MemoryImportKind | null>(null);
  const reasonId = useId();
  const stop = useRef(false);
  const next = useRef<Promise<void> | null>(null);
  const [visible, setVisible] = useState(0);
  const pageSize = useRef(0);
  const scanning = task?.phase === 'scanning';
  const preview = task?.phase === 'preview' || scanning;
  const loaded = preview ? task.entries.slice(0, visible) : (task?.entries ?? []);
  const showFirstPage = useCallback((view: MemoryImportView | null) => {
    pageSize.current = view?.entries.length ?? 0;
    setVisible(pageSize.current);
    setTask(view);
  }, []);
  const stopScan = useImportScan(
    call,
    vault,
    scanning && !error && !cancelling ? task.task_id : undefined,
    setTask,
    setOverrides,
    importFailure,
    setError,
  );

  useEffect(() => {
    let open = true;
    stop.current = false;
    void call('memory.import.get', { vault, after: null })
      .then(
        ({ task: pending }) => {
          if (open) showFirstPage(pending ?? null);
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
  }, [call, vault, showFirstPage]);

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

  function choose(kind: MemoryImportKind, mode: MemoryImportMode) {
    setPendingKind(null);
    setChoosing(true);
    void action(async () => {
      const { task: preview } = await call('memory.import.choose', { vault, kind, mode });
      if (preview) {
        showFirstPage(preview);
        setOverrides(new Map());
      }
    }).finally(() => setChoosing(false));
  }

  function switchMode(view: MemoryImportView, mode: MemoryImportMode) {
    void action(async () => {
      const { task: switched } = await call('memory.import.switch_mode', {
        vault,
        task_id: view.task_id,
        mode,
      });
      if (switched) {
        showFirstPage(switched);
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
        if (current?.imported || (current?.notes_created ?? 0) > 0) onWritten();
        setTask(current);
        if (current?.last_error) break;
      }
    });
  }

  async function cancel(view: MemoryImportView) {
    stop.current = true;
    stopScan();
    setCancelling(true);
    try {
      const cancelPromise =
        view.phase === 'running' && view.mode === 'other_agent'
          ? call('memory.import.cancel', { vault, task_id: view.task_id })
          : undefined;
      if (view.phase === 'running') await next.current;
      await action(async () => {
        const { task: stopped } = cancelPromise
          ? await cancelPromise
          : await call('memory.import.cancel', {
              vault,
              task_id: view.task_id,
            });
        if (stopped?.imported || (stopped?.notes_created ?? 0) > 0) onWritten();
        setTask(stopped ?? null);
      });
    } finally {
      setCancelling(false);
    }
  }

  function loadMore(view: MemoryImportView) {
    if (preview && visible < view.entries.length) {
      const step = pageSize.current;
      setVisible((count) => count + step);
      return;
    }
    void action(async () => {
      const { task: page } = await call('memory.import.get', {
        vault,
        after: view.next_after ?? null,
      });
      if (page?.task_id === view.task_id && page.phase === view.phase) {
        setTask({ ...page, entries: [...view.entries, ...page.entries] });
        setVisible(view.entries.length + page.entries.length);
      } else {
        showFirstPage(page ?? null);
        setOverrides(new Map());
      }
    });
  }

  const running = task?.phase === 'running';
  const modelMode = task?.mode === 'other_agent';
  const modelAvailable = Boolean(defaultModel?.available);
  const modelHint = !defaultModel
    ? '需先在「模型」设置中配置默认模型'
    : defaultModel.available
      ? `使用默认模型（${defaultModel.display_name}）自动整理为 Aura 规范记忆`
      : (defaultModel.unavailable_reason ?? '默认模型当前不可用，请检查模型与凭证设置');
  const nonStandardCount = task?.non_standard_count ?? 0;
  const checked = scanning ? (task.checked ?? 0) : (task?.total ?? 0);
  const firstIssue = loaded[0]?.issue;
  // Share a reason only across fully checked, visible rows. Mixed outcomes
  // and any new page of unchecked entries keep their own explanations.
  const commonIssue =
    preview &&
    loaded.length > 1 &&
    firstIssue &&
    loaded.every((entry) => entry.index < checked && entry.issue === firstIssue)
      ? firstIssue
      : undefined;
  const selected =
    (task?.selected ?? 0) +
    [...overrides].reduce(
      (delta, [index, chosen]) => (index < checked ? delta + (chosen ? 1 : -1) : delta),
      0,
    );

  return (
    <>
      <div className="memory-actions is-first">
        {into}
        {choosing ? (
          <span role="status" className="memory-import-wait">
            正在读取文件列表…
          </span>
        ) : null}
        <button
          type="button"
          className="button is-small memory-import-choose-files"
          disabled={busy || running || preview}
          onClick={() => setPendingKind('files')}
        >
          选择文件
        </button>
        <button
          type="button"
          className="button is-small memory-import-choose-folder"
          disabled={busy || running || preview}
          onClick={() => setPendingKind('folder')}
        >
          选择文件夹
        </button>
      </div>
      {pendingKind && !running && !preview ? (
        <div className="memory-import-mode-picker" role="group" aria-label="选择记忆来源类型">
          <p>请选择要导入的记忆来源类型（{pendingKind === 'folder' ? '文件夹' : '文件'}）：</p>
          <div className="memory-import-mode-options">
            <button
              type="button"
              className="button memory-import-mode-card memory-import-mode-native"
              disabled={busy}
              onClick={() => choose(pendingKind, 'aura_native')}
            >
              <span>导入 Aura 自身记忆</span>
              <small>直接按 Aura 规范解析，不消耗模型</small>
            </button>
            <button
              type="button"
              className="button memory-import-mode-card memory-import-mode-other"
              disabled={busy || !modelAvailable}
              title={modelHint}
              onClick={() => choose(pendingKind, 'other_agent')}
            >
              <span>导入其他 Agent 记忆</span>
              <small>{modelHint}</small>
            </button>
          </div>
          <div className="memory-actions">
            <button
              type="button"
              className="button is-small memory-import-mode-cancel"
              onClick={() => setPendingKind(null)}
            >
              取消
            </button>
          </div>
        </div>
      ) : null}
      {error ? <p role="alert">{error}</p> : null}
      {task?.last_error && task.phase === 'running' ? <p role="alert">{task.last_error}</p> : null}
      {task && preview ? (
        <>
          <p role="status">
            <span className="memory-import-mode-badge">
              {modelMode ? '模型整理导入' : 'Aura 规范导入'} ·
            </span>
            {scanning &&
            task.vault_checked != null &&
            task.vault_total != null &&
            task.vault_checked < task.vault_total
              ? `正在核对已有记忆 ${task.vault_checked} / ${task.vault_total} · `
              : null}
            {scanning ? `已检查 ${checked} / ${task.total} 个文件` : `找到 ${task.total} 个文件`}
            ，已选 {selected} 条。
            {commonIssue ? (
              <span id={reasonId} className="memory-import-common">
                {commonIssue}
              </span>
            ) : null}
          </p>
          {!scanning && !modelMode && nonStandardCount > 0 ? (
            <div className="memory-import-fallback" role="note">
              <span>
                检测到 {nonStandardCount} 个文件不符合 Aura 记忆规范（可能是其他 Agent
                或普通笔记）。
              </span>
              <button
                type="button"
                className="button is-small memory-import-switch-other"
                disabled={busy || cancelling || !modelAvailable}
                title={modelHint}
                onClick={() => switchMode(task, 'other_agent')}
              >
                改用其他 Agent 记忆（模型整理）
              </button>
            </div>
          ) : null}
          <ul className="memory-import-candidates">
            {loaded.map((entry) => (
              <li key={entry.index}>
                <label>
                  <input
                    type="checkbox"
                    aria-label={entry.name}
                    aria-describedby={commonIssue ? reasonId : undefined}
                    disabled={busy || cancelling || entry.index >= checked || Boolean(entry.issue)}
                    checked={
                      entry.index < checked && (overrides.get(entry.index) ?? entry.selected)
                    }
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
                {entry.index >= checked ? <small>检查中</small> : null}
                {entry.review ? <small>与库中笔记的匹配结果已变化，请重新确认。</small> : null}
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
                {entry.issue && !commonIssue ? <small>{entry.issue}</small> : null}
              </li>
            ))}
          </ul>
          <div className="memory-actions">
            {scanning && error ? (
              <button
                type="button"
                className="button memory-import-resume"
                onClick={() => setError('')}
              >
                继续检查
              </button>
            ) : null}
            {visible < task.entries.length || (!scanning && typeof task.next_after === 'number') ? (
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
              disabled={busy || cancelling || scanning || selected === 0}
              onClick={() => writeBatches(task, true)}
            >
              导入所选笔记
            </button>
            <button
              type="button"
              className="button memory-import-cancel"
              disabled={busy || cancelling}
              onClick={() => void cancel(task)}
            >
              取消导入
            </button>
          </div>
        </>
      ) : null}
      {task && !preview && !choosing ? (
        <>
          <p role="status">
            {running && modelMode
              ? `正在使用默认模型整理并导入：已处理 ${task.imported} / ${task.selected} 个文件`
              : `已导入 ${task.imported} / ${task.selected}`}
            {modelMode && (task.notes_created ?? 0) > 0
              ? `（已生成 ${task.notes_created} 条记忆）`
              : null}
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
