import { useRef, useState } from 'react';
import type { AgentChangePreview, AgentTurnView, ContentHash } from '@aura/contracts/generated';
import { AppIcon } from '../app-icons';
import { SmallDialog } from '../ui/SmallDialog';
import { Stone } from '../ui/Stone';
import { AttemptMeter } from './AttemptMeter';
import { InterruptionReview } from './InterruptionReview';
import { canRestoreFile } from './turn-continuation';
import { TurnChangeFiles } from './TurnChangeFiles';
import { useTurnChanges } from './useTurnChanges';
import './turn-changes.css';

const hasLiveWork = (preview?: AgentChangePreview) =>
  !!preview?.review?.interruption &&
  ((preview.review.interruption.commands?.some((row) => row.process_state !== 'ended') ?? false) ||
    (preview.review.interruption.active_operations?.length ?? 0) > 0);

type Props = {
  item: { turn: Pick<AgentTurnView['turn'], 'session_id' | 'turn_task_id'> };
  busy: boolean;
  error: string | undefined;
  earlier?: boolean;
  reviewFirst?: boolean;
  onClearError?: () => void;
  onContinue?: (
    before?: () => Promise<boolean>,
    confirmedThrough?: AgentTurnView['turn']['turn_task_id'],
    reviewedInterruption?: ContentHash,
  ) => Promise<boolean>;
  onFilesChanged?: () => void;
  edit?: { eventId: string; send: (restore: () => Promise<boolean>) => Promise<void> };
  onClose: () => void;
};

type Action = 'keep' | 'rollback' | 'reapply';

/** Storage inspection stays read-only. Only explicit continuation actions may start another turn. */
export function TurnChanges({
  item,
  busy,
  error,
  onContinue,
  onClose,
  earlier,
  reviewFirst,
  onClearError,
  onFilesChanged,
  edit,
}: Props) {
  const { session_id, turn_task_id } = item.turn;
  const changes = useTurnChanges({
    session_id,
    turn_task_id,
    ...(edit && { since_user_event_id: edit.eventId }),
  });
  const { preview, reading, notice, invalidated, selection, receipt, rollbackCount, reapplyCount } =
    changes;
  const [saving, setSaving] = useState<Action>();
  const [checking, setChecking] = useState(!!reviewFirst);
  const [initialPath, setInitialPath] = useState<string>();
  const inFlight = useRef(false);
  const review = preview?.review;
  const locked = busy || !!saving;
  const interactive = !!(edit || onContinue || onFilesChanged);
  const confirmTimeline = !!(edit || earlier || review?.later_turns);
  const ready = !locked && !reading && (!confirmTimeline || (!!review && !invalidated));
  const canWrite = ready && interactive && !invalidated;
  const canUndo = !invalidated && preview?.entries.some(canRestoreFile);
  const canRedo = !invalidated && !edit && preview?.entries.some((e) => e.can_reapply);
  const hasLiveInterruption = hasLiveWork(preview);
  const uncertainCount = review?.attempts.at(-1)?.uncertain_operations ?? 0;
  const resume = !!onContinue && !hasLiveInterruption && !reapplyCount;
  const mixed = !!rollbackCount && !!reapplyCount;
  const lockReason = invalidated
    ? '文件状态已变化或操作结果未确认，请先点击右上角“刷新文件改动”。'
    : hasLiveInterruption
      ? '仍有进程或操作正在运行，暂不支持回退文件；仍可点击下方文件查看差异。'
      : !canUndo && !canRedo && uncertainCount > 0
        ? `本轮有 ${uncertainCount} 项操作在中断时未确认，暂不支持自动回退文件；仍可点击下方文件查看差异。`
        : !canUndo && !canRedo && preview?.entries[0]?.reason
          ? preview.entries[0].reason
          : !interactive
            ? '历史记录仅支持查看文件差异。'
            : undefined;
  const refresh = () => {
    onClearError?.();
    changes.refresh();
  };

  async function submit(action: Action) {
    if (inFlight.current || !ready || !interactive) return;
    if (
      action === 'keep'
        ? !resume
        : !canWrite || !(action === 'rollback' ? rollbackCount : reapplyCount)
    )
      return;
    inFlight.current = true;
    setSaving(action);
    try {
      if (edit) {
        if (action === 'rollback')
          await edit.send(async () => !!(await changes.write('rollback', true)));
        return;
      }
      if (action === 'keep' || (action === 'rollback' && onContinue && !mixed)) {
        if (!onContinue) return;
        const before = async () => {
          const result = await changes.write('rollback', confirmTimeline);
          // A file-only action cannot start a turn, even if another receipt just arrived.
          return !!result && resume && !hasLiveWork(result);
        };
        const reviewedRevision =
          action === 'keep' && !hasLiveInterruption
            ? (review?.interruption?.revision ?? undefined)
            : undefined;
        if (
          await onContinue(
            action === 'keep' ? undefined : before,
            confirmTimeline ? review?.confirmed_through : undefined,
            reviewedRevision,
          )
        )
          onClose();
        return;
      }
      await changes.write(action, confirmTimeline);
      onFilesChanged?.();
    } finally {
      inFlight.current = false;
      setSaving(undefined);
    }
  }
  const intervening =
    review?.later_turns && (onContinue || edit) ? (
      <section className="continuation-intervening">
        <strong>
          {edit ? '回退范围包含本轮和后续 ' : '此后还有 '}
          {review.later_turns} 轮对话
        </strong>
        {review.later_inputs.map((text, index) => (
          <p key={index}>{text}</p>
        ))}
        {review.later_turns > review.later_inputs.length ? (
          <small>这里只显示最近几轮摘要，可返回会话查看完整内容。</small>
        ) : null}
      </section>
    ) : null;
  if (checking && onContinue) {
    return (
      <InterruptionReview
        sessionId={session_id}
        preview={preview}
        reading={reading}
        busy={locked}
        error={notice || error}
        onRefresh={refresh}
        onPoll={changes.poll}
        onFiles={(path) => {
          if (error || invalidated) refresh();
          setInitialPath(path);
          setChecking(false);
        }}
        onClose={onClose}
        onConfirm={async (revision) => {
          if (!ready || invalidated || inFlight.current) return;
          inFlight.current = true;
          try {
            if (
              await onContinue(
                undefined,
                confirmTimeline ? review?.confirmed_through : undefined,
                revision,
              )
            )
              onClose();
          } finally {
            inFlight.current = false;
          }
        }}
      >
        {intervening}
      </InterruptionReview>
    );
  }
  const undoLabel = edit
    ? '回退并发送'
    : resume
      ? '回退所选改动并继续'
      : hasLiveInterruption
        ? '仅回退所选改动'
        : '回退所选改动';
  return (
    <SmallDialog
      title={edit ? '回退并发送' : interactive ? '查看改动' : '执行记录'}
      locked={locked}
      onClose={onClose}
      className="turn-changes"
      actions={
        <Stone label="刷新文件改动" side="below" disabled={locked || reading} onClick={refresh}>
          <AppIcon name="refresh" />
        </Stone>
      }
    >
      <div className="turn-change-summary" role="region" aria-label="执行进度" tabIndex={0}>
        {intervening}
        {review?.attempts.length ? <AttemptMeter attempts={review.attempts} /> : null}
        {reading && !preview ? <p role="status">正在读取文件改动…</p> : null}
        {preview?.gaps?.map((gap, index) => (
          <p className="is-warning" key={index}>
            {gap}
          </p>
        ))}
        {preview && !preview.entries.length ? <p>这次没有可回退的文件改动。</p> : null}
      </div>
      {preview?.entries.length ? (
        <TurnChangeFiles
          entries={preview.entries}
          initialPath={initialPath}
          selection={selection}
          disabled={!canWrite}
          allowReapply={!edit}
          lockReason={lockReason}
          onSelect={changes.select}
        />
      ) : null}
      {notice || error ? <p role="alert">{notice || error}</p> : null}
      {interactive ? (
        <footer>
          {selection.size || !receipt ? (
            canUndo || canRedo ? (
              <span>已选 {selection.size} 项</span>
            ) : null
          ) : (
            <span role="status" className="change-receipt">
              {receipt}
            </span>
          )}
          {onContinue && hasLiveInterruption ? (
            <button
              className="button"
              type="button"
              disabled={locked || reading}
              onClick={() => setChecking(true)}
            >
              查看运行中的进程
            </button>
          ) : null}
          {edit ? (
            <button className="button" type="button" disabled={locked} onClick={onClose}>
              返回编辑
            </button>
          ) : null}
          {resume ? (
            <button
              type="button"
              className="button"
              disabled={!ready}
              onClick={() => void submit('keep')}
            >
              保留当前文件并继续
            </button>
          ) : null}
          {canRedo && (!rollbackCount || mixed) ? (
            <button
              type="button"
              className="button"
              disabled={!canWrite || !reapplyCount}
              aria-busy={saving === 'reapply'}
              onClick={() => void submit('reapply')}
            >
              {mixed ? '重新应用 ' + reapplyCount + ' 项' : '重新应用所选改动'}
            </button>
          ) : null}
          {canUndo && (!reapplyCount || mixed) ? (
            <button
              type="button"
              className="button is-danger"
              disabled={!canWrite || !rollbackCount}
              aria-busy={saving === 'rollback'}
              onClick={() => void submit('rollback')}
            >
              {mixed ? '回退 ' + rollbackCount + ' 项' : undoLabel}
            </button>
          ) : null}
        </footer>
      ) : null}
    </SmallDialog>
  );
}
