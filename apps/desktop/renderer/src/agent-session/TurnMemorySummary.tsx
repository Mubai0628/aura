import type {
  AgentTurnMemoryOrganizationAction,
  AgentTurnMemoryOrganizationView,
} from '@aura/contracts/generated';
import { useId, useRef, useState } from 'react';
import { useDismissablePopover } from '../useDismissablePopover';
import './turn-memory-summary.css';

const ACTION_LABELS: Record<AgentTurnMemoryOrganizationAction, string> = {
  created: '新增',
  updated: '更新',
  superseded: '替代',
  conflicted: '冲突',
  event: '事件',
};

function labelFor(org: AgentTurnMemoryOrganizationView): string {
  if (org.state === 'running') return '正在整理记忆…';
  if (org.state === 'failed' || org.state === 'interrupted') return '记忆整理未完成';
  const total = org.created + org.updated + org.events;
  return total > 0 ? `已整理 ${total} 条记忆` : '记忆已检查 · 无新增';
}

interface BreakdownItem {
  key: string;
  label: string;
  count?: number;
}

function breakdownItemsFor(org: AgentTurnMemoryOrganizationView): BreakdownItem[] {
  if (org.state === 'failed' || org.state === 'interrupted') {
    return [{ key: 'failed', label: '未完成' }];
  }
  const items: BreakdownItem[] = [];
  if (org.created > 0) items.push({ key: 'created', label: '新增', count: org.created });
  if (org.updated > 0) items.push({ key: 'updated', label: '更新', count: org.updated });
  if (org.events > 0) items.push({ key: 'events', label: '事件', count: org.events });
  return items.length > 0 ? items : [{ key: 'empty', label: '无新增' }];
}

export type TurnMemoryRetryResult = { completed: boolean; message?: string };

/** Compact end-of-turn memory organization badge with an anchored detail popover. */
export function TurnMemorySummary({
  memoryOrganization,
  onRetry,
}: {
  memoryOrganization?: AgentTurnMemoryOrganizationView | null | undefined;
  onRetry?: (() => Promise<TurnMemoryRetryResult>) | undefined;
}) {
  const anchorRef = useRef<HTMLDivElement>(null);
  const [open, setOpen] = useDismissablePopover(anchorRef);
  const [retrying, setRetrying] = useState(false);
  const [retryFailure, setRetryFailure] = useState<{ key: string; message: string }>();
  const retryingRef = useRef(false);
  const popoverId = useId();
  const orgKey = `${memoryOrganization?.state ?? ''}:${memoryOrganization?.updated_at ?? ''}`;
  const retryError = open && retryFailure?.key === orgKey ? retryFailure.message : undefined;

  if (!memoryOrganization || memoryOrganization.state === 'skipped') return null;

  if (memoryOrganization.state === 'running') {
    return (
      <span className="agent-memory-summary is-running" role="status">
        {labelFor(memoryOrganization)}
      </span>
    );
  }

  const failed =
    memoryOrganization.state === 'failed' || memoryOrganization.state === 'interrupted';
  const items = memoryOrganization.items ?? [];
  const breakdownItems = breakdownItemsFor(memoryOrganization);

  const handleRetry = async () => {
    if (!onRetry || retryingRef.current) return;
    retryingRef.current = true;
    setRetrying(true);
    setRetryFailure(undefined);
    try {
      const outcome = await onRetry();
      if (outcome.completed) {
        setOpen(false);
      } else {
        setRetryFailure({
          key: orgKey,
          message: outcome.message?.trim() || '未能重新开始记忆整理，请稍后再试。',
        });
      }
    } catch (reason) {
      setRetryFailure({
        key: orgKey,
        message:
          reason instanceof Error && reason.message.trim()
            ? reason.message
            : '未能重新开始记忆整理，请稍后再试。',
      });
    } finally {
      retryingRef.current = false;
      setRetrying(false);
    }
  };

  return (
    <div className="agent-memory-summary-anchor" ref={anchorRef}>
      <button
        aria-controls={open ? popoverId : undefined}
        aria-expanded={open}
        className={`agent-memory-summary${failed ? ' is-failed' : ''}`}
        type="button"
        onClick={() => {
          setRetryFailure(undefined);
          setOpen((current) => !current);
        }}
      >
        {labelFor(memoryOrganization)}
      </button>
      {open ? (
        <section
          aria-label="本轮记忆整理"
          className="agent-memory-popover"
          id={popoverId}
          role="dialog"
        >
          <header className="agent-memory-popover-head">
            <strong>本轮记忆整理</strong>
            <div className="agent-memory-breakdown">
              {breakdownItems.map((entry) => (
                <span className="agent-memory-stat" key={entry.key}>
                  {entry.count === undefined ? (
                    entry.label
                  ) : (
                    <>
                      {entry.label} <span className="agent-memory-stat-count">{entry.count}</span>
                    </>
                  )}
                </span>
              ))}
            </div>
          </header>
          {failed ? (
            <>
              <p className="agent-memory-popover-note">
                {memoryOrganization.reason ?? '整理没有完成；原任务结果不变。'}
              </p>
              {retryError ? (
                <p className="agent-memory-popover-error" role="alert">
                  {retryError}
                </p>
              ) : null}
              {onRetry ? (
                <div className="agent-memory-popover-actions">
                  <button
                    className="button is-small agent-memory-retry"
                    disabled={retrying}
                    type="button"
                    onClick={() => void handleRetry()}
                  >
                    {retrying ? '正在重试…' : '重试整理'}
                  </button>
                </div>
              ) : null}
            </>
          ) : items.length === 0 ? (
            <p className="agent-memory-popover-note">本轮对话没有需要长期保留的新记忆。</p>
          ) : (
            <ul className="agent-memory-popover-list">
              {items.map((item, index) => (
                <li
                  className="agent-memory-popover-item"
                  key={`${item.action}-${item.title}-${index}`}
                >
                  <div className="agent-memory-popover-meta">
                    <span className={`agent-memory-tag is-${item.action}`}>
                      {ACTION_LABELS[item.action]}
                    </span>
                    <span className="agent-memory-scope">
                      {item.scope === 'global' ? '全局' : '项目'}
                    </span>
                    <strong className="agent-memory-title">{item.title}</strong>
                  </div>
                  {item.summary ? (
                    <p className="agent-memory-item-summary">{item.summary}</p>
                  ) : null}
                </li>
              ))}
            </ul>
          )}
        </section>
      ) : null}
    </div>
  );
}
