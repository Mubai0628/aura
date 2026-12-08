import type { ReactNode } from 'react';
import { AppIcon, type IconName } from '../app-icons';
import './dock-card.css';

/** A card on the composer that says in a line or two what waits for the user, and the answers. */
export function DockCard({
  label,
  icon,
  title,
  about,
  actions,
  children,
  error,
  answers,
  onSubmit,
}: {
  label: string;
  icon: IconName;
  title: string;
  /** Stands after the title, on its line. */
  about?: ReactNode;
  /** Small buttons at the line's end. */
  actions?: ReactNode;
  children?: ReactNode;
  error?: string | undefined;
  answers?: ReactNode;
  /** The card is a form, and its answer sends it. */
  onSubmit?: (() => void) | undefined;
}) {
  const card = (
    <>
      <header>
        <AppIcon name={icon} />
        <strong title={title}>{title}</strong>
        {about}
        {actions ? <div className="tile-actions">{actions}</div> : null}
      </header>
      {children ? <div className="dock-card-text">{children}</div> : null}
      {error ? (
        <p className="dock-card-error" role="alert">
          {error}
        </p>
      ) : null}
      {answers ? <div className="dock-card-answers">{answers}</div> : null}
    </>
  );
  return onSubmit ? (
    <form
      aria-label={label}
      className="dock-card is-brief"
      noValidate
      onSubmit={(event) => {
        event.preventDefault();
        onSubmit();
      }}
    >
      {card}
    </form>
  ) : (
    <section aria-label={label} className="dock-card is-brief">
      {card}
    </section>
  );
}
