import { MessageActionsRef } from './message-action-distance';
import { useContext, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import type { AgentAutoContinuedView, AgentTurnView, ContentHash } from '@aura/contracts/generated';
import { userMessage } from './user-message';
import { ToolIcon } from '../tool-icon';
import { answerMissing, failedAction } from './failure-text';
import { useContinuationFlight } from './continuation-flight';
import { useActionNotice } from './useActionNotice';
import { TurnChanges } from './TurnChanges';
import { restartTime } from './turn-continuation';

/** Why Core restarted, as the note on the turn Aura continued by itself says it. */
const CAUSE: Record<AgentAutoContinuedView['cause'], string> = {
  crash: '意外退出',
  unresponsive: '长时间无响应',
  transport_lost: '连接中断',
  user_restart: '你点了立即重启',
};

/** Above the "继续" Aura sent by itself: when Core restarted, and why. */
export function AutoContinuedNote({ view }: { view: AgentAutoContinuedView }) {
  return (
    <p className="agent-auto-continued" role="note">
      {`Aura Core 在 ${restartTime(view.restarted_at)} 重启（${CAUSE[view.cause]}），已自动继续`}
    </p>
  );
}

/** Core's refusals of 继续 that say what to do instead; they carry no sentence of their own. */
const REFUSALS: Record<string, string> = {
  'agent.continue_review_changed': '文件或操作状态已变化，请刷新后再继续。',
  'agent.continue_review_required': '上次命令进程仍在运行或状态未确认，请先查看进程状态。',
  'agent.continue_live_operation': '仍有操作或进程正在执行中，请先查看并在结束后再继续。',
  'agent.continue_unsettled': '还有操作的结果待核对。请先检查文件、进程和操作记录，避免重复执行。',
  'agent.continue_peer_unavailable': '原派发的授权或任务状态已变化，请先和发起会话核对。',
  'agent.continue_mode_changed': '任务模式已暂停或改变。请先在近期活动里核对模式和待办。',
  'agent.continue_stale': '这条消息的进度已更新。请查看最新执行和队列，确认下一步。',
  'agent.continue_budget_exhausted': '任务预算已用完。请在近期活动里调整预算后再继续。',
  'agent.continuation_requires_checkpoint': '这一轮没有可以接着做的位置，请在输入框说明下一步。',
  'agent.continuation_invalid':
    '这一轮的进度记录对不上，没法从中断处接着做；请在输入框说明下一步。',
};

function refusalCode(error: unknown) {
  const text =
    typeof error === 'object' && error !== null
      ? `${String((error as { code?: unknown }).code ?? '')} ${String((error as { message?: unknown }).message ?? '')}`
      : String(error);
  return Object.keys(REFUSALS).find((code) => text.includes(code));
}

/** Why 继续 did not go ahead, and what to do. */
function continueFailure(error: unknown): string {
  if (answerMissing(error)) return '继续请求的结果待确认。请先核对最新进度，Aura 不会自动重发。';
  return (
    REFUSALS[refusalCode(error) ?? ''] ??
    failedAction(error, '没能继续', '任务仍停在这里；可以再点“继续”，或在输入框说明下一步。')
  );
}

/** A revision-bound continuation, independent of the draft and the input queue. */
export function ContinueButton({
  item,
  onChanged,
  composer = false,
  earlier = false,
  noticeHost,
}: {
  item: AgentTurnView;
  onChanged: () => void;
  composer?: boolean;
  earlier?: boolean;
  noticeHost?: HTMLElement | null | undefined;
}) {
  const actionsRef = useContext(MessageActionsRef);
  const { key, phase, run } = useContinuationFlight(item);
  const trigger = useRef<HTMLButtonElement>(null);
  const { begin, dismiss, notice, description, review } = useActionNotice(key, trigger);
  const busy = phase !== 'idle';
  const [dialogError, setDialogError] = useState<string>();
  const [changesKey, setChangesKey] = useState<string>();
  const dialogOpen = review || changesKey === key;
  const reviewable = !composer && !!item.turn.root_user_event_id;
  const openReview = () => {
    dismiss();
    setDialogError(undefined);
    setChangesKey(key);
  };
  const press = (
    before?: () => Promise<boolean>,
    confirmedThrough?: AgentTurnView['turn']['turn_task_id'],
    reviewedInterruption?: ContentHash,
  ) =>
    run(async () => {
      const report = dialogOpen ? undefined : begin();
      setDialogError(undefined);
      let failure: string | undefined;
      let needsReview = false;
      try {
        if (before && !(await before())) return false;
        const result = await window.aura.v1.continueAgent({
          session_id: item.turn.session_id,
          turn_task_id: item.turn.turn_task_id,
          ...(confirmedThrough && { confirmed_through: confirmedThrough }),
          ...(reviewedInterruption && { reviewed_interruption: reviewedInterruption }),
          ...(item.turn.root_user_event_id && {
            root_user_event_id: item.turn.root_user_event_id,
            expected_revision: item.turn.revision,
          }),
        });
        if (!result.ok) {
          const code = refusalCode(result.error);
          needsReview =
            !dialogOpen &&
            !!item.turn.root_user_event_id &&
            !answerMissing(result.error) &&
            (code === 'agent.continue_review_required' || code === 'agent.continue_live_operation');
          if (!needsReview) failure = continueFailure(result.error);
        }
        return result.ok;
      } catch (reason) {
        failure = userMessage(
          reason,
          '“继续”的结果没有确认（与 Aura Core 的连接出了问题），没有自动重发；请稍后看这一轮是否已经接着在做。',
        );
        return false;
      } finally {
        if (report) report(failure, needsReview);
        else setDialogError(failure);
        if (!needsReview) onChanged();
      }
    });
  return (
    <span
      ref={composer ? undefined : actionsRef}
      className={composer ? 'agent-continue agent-continue-composer' : 'agent-continue'}
    >
      <button
        ref={trigger}
        type="button"
        className={composer ? 'send-button' : 'agent-reply-action'}
        aria-label="继续"
        aria-describedby={description}
        title={earlier ? '先核对后续对话再继续' : '保留当前文件，从中断处继续'}
        aria-busy={phase === 'pending'}
        aria-disabled={busy}
        disabled={phase === 'accepted'}
        onClick={() => {
          if (!busy) {
            if (earlier) openReview();
            else void press();
          }
        }}
      >
        <ToolIcon name="play" size={14} />
      </button>
      {reviewable ? (
        <button
          type="button"
          className="agent-reply-action"
          title="查看改动"
          aria-label="查看改动"
          aria-haspopup="dialog"
          disabled={busy}
          onClick={openReview}
        >
          <ToolIcon name="file-diff" size={14} />
        </button>
      ) : null}
      {dialogOpen ? (
        <TurnChanges
          key={key}
          item={item}
          busy={busy}
          earlier={earlier}
          reviewFirst={review}
          error={dialogError}
          onContinue={press}
          onClearError={() => setDialogError(undefined)}
          onClose={() => {
            dismiss();
            setChangesKey(undefined);
          }}
        />
      ) : null}
      {!dialogOpen && notice ? (noticeHost ? createPortal(notice, noticeHost) : notice) : null}
    </span>
  );
}

export function CompletedChanges({
  item,
  onChanged,
  standalone,
}: {
  item: AgentTurnView;
  onChanged: () => void;
  standalone: boolean;
}) {
  const [open, show] = useState(false);
  const row = useContext(MessageActionsRef);
  return (
    <>
      <button
        className="agent-reply-action"
        ref={standalone ? row : undefined}
        aria-label="查看改动"
        aria-haspopup="dialog"
        title="查看改动"
        onClick={() => show(true)}
        type="button"
      >
        <ToolIcon name="file-diff" size={14} />
      </button>
      {open ? (
        <TurnChanges
          item={item}
          busy={false}
          error={undefined}
          onFilesChanged={onChanged}
          onClose={() => show(false)}
        />
      ) : null}
    </>
  );
}
