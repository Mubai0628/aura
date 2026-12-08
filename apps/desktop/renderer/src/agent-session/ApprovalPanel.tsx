import type { ApprovalDecisionKind, ExecutionApprovalView } from '@aura/contracts/generated';
import { useCallback, useEffect, useId, useMemo, useRef, useState } from 'react';
import { AppIcon } from '../app-icons';
import { computerControl } from '../computer/bridge';
import { Mark } from '../ui/Mark';
import { Stone } from '../ui/Stone';
import { approvalAbout, approvalTarget } from './approval-about';
import { approvalActionLabel } from './approval-action-label';
import { ApprovalAnswers } from './ApprovalAnswers';
import { ApprovalDetails } from './ApprovalDetails';
import { ApprovalNotes } from './ApprovalNotes';
import { leaveDock } from './dock-card';
import { connectionCause, failedAction } from './failure-text';
import { useHumanWait } from './human-wait';
import { useUncovered } from './uncovered';
import { userMessage } from './user-message';
import { WaitCountdown } from './WaitCountdown';
import './dock-card.css';
import './approval.css';

const READ_RETRYING = '这一步仍在等你批准；会自动重新读取。';
const READ_NEXT = '这一步仍在等你批准；请稍后重新打开这个会话。';
const READ_RETRY_MS = 5_000;

/** A program 总是允许 did not put on the list: why, and that the call still waits. */
function notListed(name: string, reason: unknown): string {
  const said = reason === null ? '' : userMessage(reason, '');
  const cause = connectionCause(reason) ?? (said.replace(/[。.]+$/u, '') || undefined);
  return `没能把「${name}」加入总是允许${cause ? `（${cause}）` : ''}，这次调用仍在等你批准；可以点“本会话允许”，或再试一次。`;
}

/**
 * A call that waits for the user: what it does, on what and why, on one line; what has to be seen
 * before answering; the rest behind 详情; and the answers.
 */
export function ApprovalPanel({
  sessionId,
  approvalId,
  from,
  onChanged,
}: {
  sessionId: string;
  approvalId: string;
  /** Who asked, when it is not the conversation's own agent. */
  from?: string;
  onChanged: () => void;
}) {
  const [view, setView] = useState<ExecutionApprovalView>();
  const target = useMemo(
    () => ({ kind: 'approval' as const, approval_id: approvalId }),
    [approvalId],
  );
  const { mount, focus, blur, touch, deadlineAt, focusedUntil, held } = useHumanWait(
    sessionId,
    target,
    view?.approval.state === 'pending',
  );
  const [error, setError] = useState<string>();
  const [busy, setBusy] = useState(false);
  const [open, setOpen] = useState(false);
  const detailsId = useId();
  const card = useRef<HTMLElement | null>(null);
  const measure = useUncovered(card, open);
  const place = useCallback(
    (node: HTMLElement | null) => {
      card.current = node;
      mount(node);
    },
    [mount],
  );
  // A read that failed because Core did not answer is tried again until the card shows.
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    let alive = true;
    let again: number | undefined;
    const failed = (reason: unknown) => {
      if (!alive) return;
      const retry = connectionCause(reason) !== undefined;
      setError(failedAction(reason, '审批内容没有读到', retry ? READ_RETRYING : READ_NEXT));
      if (retry) again = window.setTimeout(() => setAttempt((count) => count + 1), READ_RETRY_MS);
    };
    void window.aura.v1
      .getAgentApproval({ session_id: sessionId, approval_id: approvalId })
      .then((result) => {
        if (!alive) return;
        if (!result.ok) return failed(result.error);
        setView(result.value);
        setError(undefined);
      })
      .catch(failed);
    return () => {
      alive = false;
      window.clearTimeout(again);
    };
  }, [sessionId, approvalId, attempt]);
  const decide = async (decision: ApprovalDecisionKind) => {
    if (!view || busy) return;
    setBusy(true);
    try {
      const result = await window.aura.v1.resolveAgentApproval({
        session_id: sessionId,
        approval_id: approvalId,
        expected_revision: view.approval.revision,
        decision,
      });
      if (!result.ok)
        setError(
          userMessage(
            result.error,
            '这项审批已经处理过、已过期或已作废，你的选择没有生效；请看最新的审批。',
          ),
        );
      else {
        setError(undefined);
        await leaveDock(card.current);
      }
      onChanged();
    } catch (reason) {
      const cause = connectionCause(reason) ?? '与 Aura Core 的连接出了问题';
      setError(
        `你的选择是否送达没有确认（${cause}），没有自动重发；请看这一步是否还在等你批准，还在就再选一次。`,
      );
      onChanged();
    } finally {
      setBusy(false);
    }
  };
  const about = useMemo(() => (view ? approvalAbout(view) : undefined), [view]);
  const computer = about?.computer;
  // 总是允许: the program goes on the settings' list, then this call goes ahead as this
  // session's answer.
  const alwaysAllow = async () => {
    if (!view || busy || !computer) return;
    setBusy(true);
    let listed = false;
    try {
      const result = await computerControl()?.alwaysAllow({
        app_id: computer.appId,
        name: computer.name,
      });
      listed = result?.ok === true;
      if (!listed) setError(notListed(computer.name, result && !result.ok ? result.error : null));
    } catch (reason) {
      setError(notListed(computer.name, reason));
    } finally {
      setBusy(false);
    }
    if (listed) await decide('allow_session');
  };
  const named = about ? approvalTarget(about) : undefined;
  return (
    <section
      aria-label="当前任务审批"
      className="dock-card agent-approval"
      ref={place}
      onBlurCapture={blur}
      onFocusCapture={focus}
      onPointerDownCapture={touch}
    >
      <header>
        <AppIcon name="shield" />
        <strong>
          {about
            ? about.installed
              ? '运行已安装的工具'
              : approvalActionLabel(about.tool)
            : '操作需要确认'}
        </strong>
        {named ? (
          <span className="approval-target">
            <code title={named.first}>{named.first}</code>
            {named.more ? <span>{named.more}</span> : null}
          </span>
        ) : null}
        {view ? (
          <p className="approval-purpose">{view.operation.content.purpose || '模型没有说明目的'}</p>
        ) : error ? (
          <span className="approval-purpose" />
        ) : (
          <p className="approval-purpose" role="status">
            读取审批中…
          </p>
        )}
        <Mark mark={from ? { label: from } : undefined} />
        {view?.approval.state === 'pending' ? (
          <WaitCountdown
            approval
            deadlineAt={deadlineAt ?? view.approval.expires_at}
            focusedUntil={focusedUntil}
            held={held}
          />
        ) : null}
        {view ? (
          <Stone
            aria-controls={detailsId}
            aria-expanded={open}
            label="详情"
            onClick={() => {
              measure();
              setOpen(!open);
            }}
          >
            <AppIcon name="list" />
          </Stone>
        ) : null}
      </header>
      {view && about ? (
        <>
          <div className="approval-body" id={detailsId}>
            <ApprovalNotes
              about={about}
              delegated={from !== undefined}
              sessionId={sessionId}
              view={view}
            />
            {open ? <ApprovalDetails about={about} view={view} /> : null}
          </div>
          {error ? (
            <p className="dock-card-error" role="alert">
              {error}
            </p>
          ) : null}
          <ApprovalAnswers
            about={about}
            busy={busy}
            deadline={deadlineAt ?? view.approval.expires_at}
            view={view}
            onAlways={computer ? () => void alwaysAllow() : undefined}
            onDecide={(decision) => void decide(decision)}
          />
        </>
      ) : error ? (
        <p className="dock-card-error" role="alert">
          {error}
        </p>
      ) : null}
    </section>
  );
}
