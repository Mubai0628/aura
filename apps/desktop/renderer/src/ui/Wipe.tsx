import { useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { AppIcon } from '../app-icons';
import { still } from '../motion/still';
import { Stone } from './Stone';
import './wipe.css';

/** A line that wipes over to another reading of itself, as a question does over a row. */
export function Wipe({
  over,
  other,
  children,
}: {
  over: boolean;
  other: ReactNode;
  children: ReactNode;
}) {
  // The other reading stays until it has wiped away; at rest only one of them is there.
  const [held, setHeld] = useState(over);
  if (over && !held) setHeld(true);
  const line = useRef<HTMLDivElement>(null);
  const asked = useRef<HTMLElement>(null);
  const was = useRef(over);
  // The keyboard goes along: to the question's last answer, and back to what asked it.
  useLayoutEffect(() => {
    if (was.current === over) return;
    was.current = over;
    const at = document.activeElement;
    if (over) {
      if (!(at instanceof HTMLElement) || !line.current?.contains(at)) return;
      asked.current = at;
      line.current.querySelector<HTMLElement>('.is-other .ask > .stone:last-child')?.focus();
    } else if (at === document.body || line.current?.querySelector('.is-other')?.contains(at)) {
      asked.current?.focus();
    }
  }, [over]);
  return (
    <div
      ref={line}
      className="wipe"
      data-over={over ? '' : undefined}
      onTransitionEnd={(event) => {
        if (event.target === event.currentTarget && !over) setHeld(false);
      }}
    >
      <div className="wipe-side" inert={over}>
        {children}
      </div>
      {over || (held && !still()) ? (
        <div className="wipe-side is-other" inert={!over}>
          {other}
        </div>
      ) : null}
    </div>
  );
}

/** A question on a line of its own words, with its two answers. */
export function Ask({
  question,
  about,
  yes,
  no = '取消',
  tone = 'danger',
  busy = false,
  onYes,
  onNo,
}: {
  question: ReactNode;
  /** What agreeing means, when the question alone does not say it all. */
  about?: string | undefined;
  yes: string;
  no?: string | undefined;
  /** `ink` when nothing is lost by it. */
  tone?: 'danger' | 'ink' | undefined;
  busy?: boolean | undefined;
  onYes: () => void;
  onNo: () => void;
}) {
  return (
    <div
      className="ask"
      role="group"
      aria-label={typeof question === 'string' ? question : yes}
      onKeyDown={(event) => {
        // Escape answers the question; what it stands in stays open.
        if (event.key !== 'Escape') return;
        event.preventDefault();
        event.stopPropagation();
        if (!busy) onNo();
      }}
    >
      <span className="ask-words" data-tone={tone} title={about}>
        {question}
      </span>
      <Stone busy={busy} label={yes} tone={tone} onClick={onYes}>
        <AppIcon name="check" />
      </Stone>
      <Stone disabled={busy} label={no} onClick={onNo}>
        <AppIcon name="close" />
      </Stone>
    </div>
  );
}
