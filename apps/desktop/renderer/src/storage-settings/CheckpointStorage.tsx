import { useCallback, useEffect, useId, useRef, useState } from 'react';
import type {
  CheckpointAction,
  CheckpointItem,
  CheckpointQuery,
  CheckpointReport,
} from '@aura/contracts/generated';
import { TurnChanges } from '../agent-session/TurnChanges';
import { AppIcon } from '../app-icons';
import { ConfirmationDialog } from '../ConfirmationDialog';
import { Stone } from '../ui/Stone';
import { useExitBlocker } from '../installer/participants';
import { CheckpointPolicyDialog } from './CheckpointPolicyDialog';
import {
  amount,
  applyCheckpoints,
  collectable,
  loadCheckpoints,
  MIB,
  taskTitle,
  top,
  type StoredTask,
} from './checkpoint-format';
import './checkpoint-storage.css';

type Visit = { query: CheckpointQuery; name: string };
type Ask = { report: CheckpointReport; remove?: StoredTask };
type Props = { coreReady: boolean; onUsageChange: () => void };
const home: Visit = { query: top, name: '项目' };
const pinned: Visit = { query: { view: { scope: 'pinned' }, offset: 0 }, name: '已固定' };
const status = {
  retained: '',
  expired: '已到期',
  pressure: '可回收',
  protected: '受保护',
  pinned: '已固定',
};
const taskKey = (item: StoredTask) => ({
  session_id: item.session_id,
  root_user_event_id: item.root_user_event_id,
});
const keyOf = (row: CheckpointItem) =>
  row.kind === 'project'
    ? row.workspace_id
    : row.kind === 'session'
      ? row.session_id
      : row.session_id + row.root_user_event_id;
const failure = '记录可能已变化。请刷新后核对，Aura 不会自动重试。';

export function CheckpointStorage({ coreReady, onUsageChange }: Props) {
  const [stack, setStack] = useState<Visit[]>([home]);
  const [shown, setShown] = useState<{ visit: Visit; report: CheckpointReport }>();
  const [reading, setReading] = useState(true);
  const [failed, setFailed] = useState('');
  const [notice, setNotice] = useState('');
  const [busy, setBusy] = useState(false);
  const [edit, setEdit] = useState<CheckpointReport>();
  const [ask, setAsk] = useState<Ask>();
  const [inspect, setInspect] = useState<StoredTask>();
  const [tick, setTick] = useState(0);
  const saving = useRef(false);
  const titleId = useId();
  const listId = useId();
  const confirmId = useId();
  const title = useRef<HTMLButtonElement>(null);
  const visit = stack.at(-1)!;
  const expanded = stack.length > 1;
  const report = shown?.report;
  const view = visit.query.view.scope;
  const active = shown?.visit === visit && !!report;
  const locked = busy || reading || !!failed || !active || !coreReady;
  useExitBlocker(busy && 'editor');
  const refresh = useCallback(() => {
    setFailed('');
    setReading(true);
    setTick((n) => n + 1);
  }, []);
  useEffect(() => {
    if (!coreReady) return;
    let live = true;
    void loadCheckpoints(visit.query)
      .then((value) => {
        if (!live) return;
        if (visit.query.offset > 0 && !value.items.length) {
          setStack((prev) => [
            ...prev.slice(0, -1),
            { ...visit, query: { ...visit.query, offset: 0 } },
          ]);
          return;
        }
        setShown({ visit, report: value });
        setReading(false);
      })
      .catch(() => {
        if (!live) return;
        setFailed('暂时无法读取检查点。请检查数据目录后刷新。');
        setReading(false);
      });
    return () => {
      live = false;
    };
  }, [coreReady, tick, visit]);

  function navigate(list: Visit[]) {
    const target = list.at(-1)!;
    if (!reading && shown && !failed && target.query === shown.visit.query) {
      setShown({ visit: target, report: shown.report });
      setStack(list);
      setNotice('');
      return;
    }
    setStack(list);
    setReading(true);
    setFailed('');
    setNotice('');
  }
  const jump = (row: CheckpointItem) => {
    if (row.kind === 'task') {
      setInspect(row);
      return;
    }
    const dest: Visit =
      row.kind === 'project'
        ? {
            name: row.project,
            query: { view: { scope: 'sessions', workspace_id: row.workspace_id }, offset: 0 },
          }
        : {
            name: row.title,
            query: { view: { scope: 'tasks', session_id: row.session_id }, offset: 0 },
          };
    navigate([...stack, dest]);
  };
  function page(offset: number) {
    navigate([...stack.slice(0, -1), { ...visit, query: { ...visit.query, offset } }]);
  }
  async function commit(snapshot: CheckpointReport, change: CheckpointAction) {
    if (saving.current || !coreReady) return;
    saving.current = true;
    setBusy(true);
    setFailed('');
    setNotice('');
    try {
      const result = await applyCheckpoints({ expected_revision: snapshot.revision, change });
      if (change.action !== 'pin') {
        setNotice(
          '已移除 ' +
            result.removed_tasks +
            ' 个任务的回退材料，释放 ' +
            amount(result.released_bytes),
        );
        onUsageChange();
      }
      refresh();
    } catch {
      setFailed(failure);
    } finally {
      saving.current = false;
      setBusy(false);
      setAsk(undefined);
    }
  }
  const hard = (report?.policy.hard_limit_mib ?? 0) * MIB;
  const soft = (report?.policy.soft_limit_mib ?? 0) * MIB;
  const full = !!report && report.charged_bytes >= hard;
  const reserved = report ? report.charged_bytes - report.used_bytes : 0;
  const range = report ? visit.query.offset + report.items.length : 0;
  return (
    <section aria-labelledby={titleId} className="tile checkpoint-box">
      <header className="tile-name checkpoint-header">
        <h3 id={titleId}>文件检查点</h3>
        <div className="checkpoint-actions">
          <Stone
            label="刷新检查点"
            busy={reading}
            disabled={busy || !coreReady}
            onClick={() => {
              setNotice('');
              refresh();
            }}
          >
            <AppIcon name="refresh" />
          </Stone>
          <Stone
            label="已固定的检查点"
            aria-pressed={expanded && view === 'pinned'}
            disabled={busy || !coreReady}
            onClick={() => navigate(view === 'pinned' ? [home] : [home, pinned])}
          >
            <AppIcon name="pin" />
          </Stone>
          <Stone label="保留策略" disabled={locked} onClick={() => setEdit(report)}>
            <AppIcon name="settings" />
          </Stone>
          <Stone
            label="清理可释放项"
            disabled={locked || !report?.usage.reclaimable_tasks}
            onClick={() => report && setAsk({ report })}
          >
            <AppIcon name="eraser" />
          </Stone>
        </div>
      </header>
      {report ? (
        <div className="checkpoint-summary">
          <button
            type="button"
            ref={title}
            aria-controls={listId}
            aria-expanded={expanded}
            disabled={busy}
            className="checkpoint-summary-button"
            onClick={() => navigate(expanded ? [home] : [home, home])}
          >
            <AppIcon name={expanded ? 'chevron-down' : 'chevron-right'} />
            <span>按项目查看</span>
            <span>{report.usage.tasks} 个任务</span>
          </button>
          <div className="checkpoint-meter">
            <div className="checkpoint-meter-label">
              <span>
                <strong>{amount(report.used_bytes)}</strong> / {amount(hard)}
                {reserved > 0 ? ' · 预留 ' + amount(reserved) : ''}
              </span>
              <span title="按回退材料的大小估算，共用内容只计一次。清理后显示实际释放空间。">
                可清理内容 {amount(report.usage.reclaimable_bytes)}
              </span>
            </div>
            <div
              className="checkpoint-bar"
              role="meter"
              aria-label="文件检查点空间"
              aria-valuenow={Math.min(report.used_bytes, hard)}
              aria-valuemax={hard}
              aria-valuetext={amount(report.used_bytes)}
            >
              <span
                className={full ? 'is-full' : ''}
                style={{ transform: 'scaleX(' + Math.min(report.used_bytes / hard, 1) + ')' }}
              />
              <i
                aria-hidden
                style={{ left: (100 * soft) / hard + '%' }}
                title={'开始回收 ' + amount(soft)}
              />
            </div>
          </div>
        </div>
      ) : reading ? (
        <div role="status">正在读取检查点…</div>
      ) : null}
      {full ? (
        <p className="checkpoint-note is-warning">
          空间已满，受保护的文件写入已暂停。请清理记录或调整容量上限。
        </p>
      ) : null}
      {failed ? (
        <p role="alert">{failed}</p>
      ) : notice ? (
        <p className="checkpoint-note" role="status">
          {notice}
        </p>
      ) : null}
      <div id={listId} hidden={!expanded}>
        {expanded ? (
          <div className="checkpoint-nav">
            <Stone label="上一级" disabled={busy} onClick={() => navigate(stack.slice(0, -1))}>
              <AppIcon name="arrow-left" />
            </Stone>
            <strong title={visit.name}>{visit.name}</strong>
            {active && report ? <span>{report.total_rows} 项</span> : null}
            {reading ? <span role="status">读取中…</span> : null}
            {active && report && (visit.query.offset > 0 || range < report.total_rows) ? (
              <>
                <Stone
                  label="上一页"
                  disabled={locked || visit.query.offset === 0}
                  onClick={() => page(Math.max(0, visit.query.offset - 32))}
                >
                  <AppIcon name="chevron-left" />
                </Stone>
                <span>
                  {visit.query.offset + 1}–{range}
                </span>
                <Stone
                  label="下一页"
                  disabled={locked || range >= report.total_rows}
                  onClick={() => page(range)}
                >
                  <AppIcon name="chevron-right" />
                </Stone>
              </>
            ) : null}
          </div>
        ) : null}
        {expanded && active && report ? (
          <ul className="checkpoint-list" aria-label={visit.name}>
            {!report.items.length ? (
              <li>{view === 'pinned' ? '尚未固定检查点' : '没有可管理的检查点'}</li>
            ) : null}
            {report.items.map((row) => (
              <li key={keyOf(row)}>
                {row.kind === 'task' ? (
                  <>
                    <button
                      className="checkpoint-record"
                      type="button"
                      disabled={locked}
                      onClick={() => jump(row)}
                    >
                      <AppIcon name="review" />
                      <span>
                        {view === 'pinned' ? row.project + ' / ' + row.title + ' · ' : ''}
                        {taskTitle(row)}
                      </span>
                      <span>{row.records} 次记录</span>
                    </button>
                    <span className="checkpoint-tag">{status[row.status]}</span>
                    <span>{amount(row.bytes)}</span>
                    <div className="checkpoint-actions">
                      <Stone
                        label={row.pinned ? '取消固定' : '固定检查点'}
                        aria-pressed={row.pinned}
                        onClick={() =>
                          void commit(report, {
                            action: 'pin',
                            ...taskKey(row),
                            pinned: !row.pinned,
                          })
                        }
                        disabled={locked}
                      >
                        <AppIcon name="pin" />
                      </Stone>
                      <Stone
                        label="移除回退材料"
                        tip={
                          row.pinned
                            ? '请先取消固定'
                            : row.status === 'protected'
                              ? '此任务受保护'
                              : '移除回退材料'
                        }
                        tone="danger"
                        disabled={locked || row.pinned || row.status === 'protected'}
                        onClick={() => setAsk({ report, remove: row })}
                      >
                        <AppIcon name="close" />
                      </Stone>
                    </div>
                  </>
                ) : (
                  <button
                    className="checkpoint-record"
                    type="button"
                    disabled={locked}
                    onClick={() => jump(row)}
                  >
                    <AppIcon name={row.kind === 'project' ? 'workspace' : 'chat'} />
                    <span>{row.kind === 'project' ? row.project : row.title}</span>
                    <span>{row.usage.tasks} 个任务</span>
                    <span>{amount(row.usage.bytes)}</span>
                    <AppIcon name="chevron-right" />
                  </button>
                )}
              </li>
            ))}
          </ul>
        ) : null}
      </div>
      {edit ? (
        <CheckpointPolicyDialog
          initial={edit}
          close={() => setEdit(undefined)}
          changed={(saved) => {
            setNotice(saved ? '保留策略已更新' : '已载入最新策略');
            refresh();
            onUsageChange();
          }}
        />
      ) : null}
      {inspect ? (
        <TurnChanges
          item={{ turn: inspect }}
          busy={false}
          error={undefined}
          onClose={() => setInspect(undefined)}
        />
      ) : null}
      {ask ? (
        <ConfirmationDialog
          busy={busy}
          titleId={confirmId}
          fallbackFocusRef={title}
          title={ask.remove ? '移除这个任务的回退材料？' : '清理可释放的检查点？'}
          description={
            (ask.remove
              ? ask.remove.project + ' / ' + ask.remove.title + ' · ' + taskTitle(ask.remove)
              : collectable(ask.report)) +
            '。清理后无法从这些检查点回退。会话、执行记录和工作区文件都会保留。'
          }
          confirmLabel={ask.remove ? '移除' : '清理'}
          onCancel={() => setAsk(undefined)}
          onConfirm={() =>
            void commit(
              ask.report,
              ask.remove ? { action: 'remove', ...taskKey(ask.remove) } : { action: 'clean' },
            )
          }
        />
      ) : null}
    </section>
  );
}
