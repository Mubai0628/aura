import type { ApprovalDecisionKind, ExecutionApprovalView } from '@aura/contracts/generated';
import { Fragment, useState, type ReactNode } from 'react';
import { Wipe } from '../ui/Wipe';
import type { ApprovalAbout } from './approval-about';
import { ALWAYS_COVERS, answerCovers, answerName } from './approval-covers';

/** Until when the question can be answered, in the user's local time. */
function Deadline({ at }: { at: string }) {
  const date = new Date(at);
  const today = new Date().toDateString() === date.toDateString();
  const shown = Number.isNaN(date.getTime())
    ? at
    : date.toLocaleString('zh-CN', {
        ...(today ? {} : { month: 'numeric', day: 'numeric' }),
        hour: '2-digit',
        minute: '2-digit',
        hour12: false,
      });
  return (
    <>
      <time dateTime={at} title={at}>
        {shown}
      </time>{' '}
      前有效
    </>
  );
}

/**
 * The answers, and beside them one line: until when the question stands, or what the answer under
 * the pointer or the keyboard covers.
 */
export function ApprovalAnswers({
  view,
  about,
  deadline,
  busy,
  onDecide,
  onAlways,
}: {
  view: ExecutionApprovalView;
  about: ApprovalAbout;
  deadline: string;
  busy: boolean;
  onDecide: (decision: ApprovalDecisionKind) => void;
  /** Puts the program on the list of those always allowed; only for a call on a program. */
  onAlways: (() => void) | undefined;
}) {
  const [over, setOver] = useState<string>();
  // The words stay while they wipe away.
  const [said, setSaid] = useState('');
  const { allowed_decisions: decisions, state } = view.approval;
  const suggested = decisions.find((decision) => decision !== 'deny');
  const answer = (name: string, covers: string, tone: string, onClick: () => void): ReactNode => {
    const show = () => {
      setOver(covers);
      setSaid(covers);
    };
    return (
      <button
        aria-busy={busy || undefined}
        aria-description={covers}
        className={`button is-small${tone}`}
        disabled={busy || state !== 'pending'}
        onBlur={() => setOver(undefined)}
        onClick={onClick}
        onFocus={show}
        onPointerEnter={show}
        onPointerLeave={() => setOver(undefined)}
        type="button"
      >
        {name}
      </button>
    );
  };
  return (
    <footer className="dock-card-answers">
      {decisions.map((decision) => (
        <Fragment key={decision}>
          {answer(
            answerName(decision, about),
            answerCovers(decision, view, about),
            decision === 'deny' ? ' is-danger' : decision === suggested ? ' is-primary' : '',
            () => onDecide(decision),
          )}
          {onAlways && decision === 'allow_session'
            ? answer('总是允许', ALWAYS_COVERS, '', onAlways)
            : null}
        </Fragment>
      ))}
      <span className="approval-says">
        <Wipe over={over !== undefined} other={<span title={said}>{said}</span>}>
          <span>
            <Deadline at={deadline} />
          </span>
        </Wipe>
      </span>
    </footer>
  );
}
