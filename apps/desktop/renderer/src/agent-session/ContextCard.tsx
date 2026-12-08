import type { ReactNode } from 'react';
import { AppIcon } from '../app-icons';
import { ToolIcon } from '../tool-icon';
import { Stone } from '../ui/Stone';
import './dock-card.css';
import './context-card.css';

/** A task paused because its context does not fit: why, what can be done, and the answers. */
export function ContextCard({
  label,
  title,
  about,
  details,
  feedback,
  refreshing,
  busy,
  onOpenModelSettings,
  onRefresh,
  onStop,
  answers,
  children,
}: {
  label: string;
  title: string;
  /** Stands after the title, on its line. */
  about?: ReactNode;
  /** Names the part that scrolls. */
  details: string;
  feedback: ReactNode;
  refreshing: boolean;
  busy: boolean;
  onOpenModelSettings: () => void;
  onRefresh: () => void;
  onStop: () => void;
  answers: ReactNode;
  children: ReactNode;
}) {
  return (
    <section aria-label={label} className="dock-card context-card">
      <header>
        <AppIcon name="warning" />
        <strong>{title}</strong>
        {about}
        <div className="tile-actions">
          <Stone label="模型设置" onClick={onOpenModelSettings}>
            <AppIcon name="settings" />
          </Stone>
          <Stone
            busy={refreshing}
            disabled={busy || refreshing}
            label="刷新状态"
            onClick={onRefresh}
          >
            <AppIcon name="refresh" />
          </Stone>
          <Stone label="停止任务" tone="danger" onClick={onStop}>
            <ToolIcon name="circle-slash" size={16} />
          </Stone>
        </div>
      </header>
      <div aria-label={details} className="context-card-body" role="region" tabIndex={0}>
        {children}
      </div>
      {feedback}
      <div className="dock-card-answers">{answers}</div>
    </section>
  );
}
