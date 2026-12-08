import { failedAction, isConflict } from '../agent-session/failure-text';
import type { ApprovalDecisionKind, ApprovalView } from '@aura/contracts/generated';
import { useMemo, useState } from 'react';
import * as Collapsible from '@radix-ui/react-collapsible';
import { AppIcon } from '../app-icons';
import type { useSecurityControl } from '../security-control-store';
import '../agent-session/dock-card.css';
import './security-ui.css';
import { useHumanWait } from '../agent-session/human-wait';
import { WaitCountdown } from '../agent-session/WaitCountdown';

/** An approval answered elsewhere, expired or no longer there. */
const GONE = ['approval.stale_request', 'approval.already_resolved', 'approval.not_found'];

const LABELS: Record<ApprovalDecisionKind, string> = {
  allow_for_current_turn: '本轮允许',
  allow_once: '仅此一次',
  allow_session: '本会话允许',
  allow_workspace: '本工作区允许',
  deny: '拒绝',
};

function TrayApproval({
  approval,
  sessionId,
  pending,
  onDecision,
}: {
  approval: ApprovalView;
  sessionId: string;
  pending: string | undefined;
  onDecision: (approval: ApprovalView, decision: ApprovalDecisionKind) => Promise<void>;
}) {
  const target = useMemo(
    () => ({ kind: 'legacy_approval' as const, approval_id: approval.id }),
    [approval.id],
  );
  const { mount, focus, blur, touch, deadlineAt, focusedUntil, held } = useHumanWait<HTMLLIElement>(
    sessionId,
    target,
  );
  return (
    <li
      ref={mount}
      tabIndex={0}
      onFocusCapture={focus}
      onBlurCapture={blur}
      onPointerDownCapture={touch}
    >
      <p>
        <strong>{approval.title}</strong> {approval.actual_operation_summary}
      </p>
      <WaitCountdown approval deadlineAt={deadlineAt} focusedUntil={focusedUntil} held={held} />
      <div className="approval-tray-answers">
        {approval.allowed_decisions.map((decision) => (
          <button
            aria-busy={pending === approval.id || undefined}
            type="button"
            disabled={pending !== undefined}
            key={decision}
            className={`button is-small${decision === 'deny' ? ' is-danger' : ''}`}
            onClick={() => void onDecision(approval, decision)}
          >
            {LABELS[decision]}
          </button>
        ))}
      </div>
    </li>
  );
}

export function SessionApprovalTray({
  sessionId,
  security,
}: {
  sessionId: string;
  security: Pick<ReturnType<typeof useSecurityControl>, 'approvals' | 'resolveApproval'>;
}) {
  const approvals = security.approvals.filter((item) => item.session_id === sessionId);
  const [pending, setPending] = useState<string>();
  const [error, setError] = useState<string>();
  if (approvals.length === 0) return null;
  const resolve = async (approval: ApprovalView, decision: ApprovalDecisionKind) => {
    if (pending !== undefined) return;
    setPending(approval.id);
    setError(undefined);
    try {
      await security.resolveApproval(approval, decision);
    } catch (reason) {
      setError(
        GONE.includes((reason as { code?: unknown } | null)?.code as string) || isConflict(reason)
          ? '这项审批已经处理过或已过期，你的选择没有生效；请看最新的审批。'
          : failedAction(reason, '你的选择没有提交', '这项审批仍在等你确认；请再选一次。'),
      );
    } finally {
      setPending(undefined);
    }
  };
  return (
    <Collapsible.Root className="dock-card session-approval-tray">
      <Collapsible.Trigger className="approval-tray-trigger">
        <AppIcon name="shield" />
        <strong>{approvals.length} 项操作等待你确认</strong>
        <AppIcon name="chevron-down" />
      </Collapsible.Trigger>
      <Collapsible.Content className="approval-tray-content">
        <ul>
          {approvals.map((approval) => (
            <TrayApproval
              key={approval.id}
              approval={approval}
              sessionId={sessionId}
              pending={pending}
              onDecision={resolve}
            />
          ))}
        </ul>
      </Collapsible.Content>
      {error === undefined ? null : (
        <p className="dock-card-error" role="alert">
          {error}
        </p>
      )}
    </Collapsible.Root>
  );
}
