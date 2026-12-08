import type { ReactNode } from 'react';
import { AppIcon } from '../app-icons';
import { ToolIcon } from '../tool-icon';
import { GroupName } from '../ui/SettingsPage';
import { Mark } from '../ui/Mark';
import { Stone } from '../ui/Stone';
import '../ui/setting-row.css';
import './security-ui.css';

/**
 * The grants of one kind. A kind without any takes no room; one that was not read says so and can
 * be read again.
 */
export function GrantList({
  label,
  name,
  reading,
  problem,
  said,
  onRetry,
  children,
}: {
  label: string;
  name: string;
  reading: boolean;
  problem?: string | undefined;
  /** What the last withdrawal came to. */
  said?: string | undefined;
  onRetry?: (() => void) | undefined;
  children: ReactNode[] | undefined;
}) {
  if (!reading && !problem && !said && !children?.length) return null;
  return (
    <section aria-label={label} className="grant-list">
      {children?.length || problem || said ? <GroupName name={name} /> : null}
      {reading ? (
        <p className="sr-only" role="status">
          正在读取{label}…
        </p>
      ) : null}
      {said ? <p role="status">{said}</p> : null}
      {problem ? (
        <div className="grant-problem">
          <p role="alert">{problem}</p>
          {onRetry ? (
            <Stone label="重试" onClick={onRetry}>
              <AppIcon name="refresh" />
            </Stone>
          ) : null}
        </div>
      ) : null}
      {children?.length ? <ul>{children}</ul> : null}
    </section>
  );
}

const SHARED = '也影响这个工作区的其他会话';

/** One grant on one line: to what, what it allows and for how long, and its withdrawal. */
export function GrantRow({
  name,
  facts = [],
  over,
  revoke,
  shared = false,
  busy,
  disabled,
  onRevoke,
}: {
  name: string;
  facts?: readonly string[] | undefined;
  /** What ended it; a grant in force needs no mark. */
  over?: string | undefined;
  revoke: string;
  /** Withdrawing it also reaches the workspace's other conversations. */
  shared?: boolean | undefined;
  busy: boolean;
  disabled: boolean;
  /** Nothing is left to withdraw without it. */
  onRevoke?: (() => void) | undefined;
}) {
  const about = facts.join(' · ');
  return (
    <li className="grant-row" data-over={over ? '' : undefined}>
      <strong title={name}>{name}</strong>
      <span title={about}>{about}</span>
      <Mark mark={over ? { label: over } : undefined} />
      {onRevoke ? (
        <Stone
          aria-description={shared ? SHARED : undefined}
          busy={busy}
          disabled={disabled}
          label={revoke}
          tip={shared ? `撤销，${SHARED}` : '撤销'}
          tone="danger"
          onClick={onRevoke}
        >
          <ToolIcon name="circle-slash" size={16} />
        </Stone>
      ) : null}
    </li>
  );
}
