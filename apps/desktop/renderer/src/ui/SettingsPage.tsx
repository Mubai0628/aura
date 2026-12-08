import type { ReactNode } from 'react';
import { AppIcon, type IconName } from '../app-icons';
import { Wipe } from './Wipe';
import './settings-page.css';

/** What an action came to. */
export interface Notice {
  readonly alert: boolean;
  readonly text: string;
}

/** A settings page: its title, the buttons for the whole page beside it, and its cards. */
export function SettingsPage({
  title,
  actions,
  ask,
  asking = false,
  said,
  className,
  children,
}: {
  title: string;
  actions?: ReactNode;
  /** The question about one of its actions, asked over the title while `asking`. */
  ask?: ReactNode;
  asking?: boolean | undefined;
  /** What the last action came to: beside the title, so nothing moves; a failure under it. */
  said?: Notice | undefined;
  className?: string | undefined;
  children: ReactNode;
}) {
  const heading = (
    <header className="page-title">
      <h2>{title}</h2>
      <Done said={said} />
      {actions ? <div className="page-actions">{actions}</div> : null}
    </header>
  );
  return (
    <div className={className ? `settings-page ${className}` : 'settings-page'}>
      {ask ? (
        <Wipe over={asking} other={ask}>
          {heading}
        </Wipe>
      ) : (
        heading
      )}
      {said?.alert ? <PageAlert>{said.text}</PageAlert> : null}
      {children}
    </div>
  );
}

/** What went well, in the free room of a title's line. */
export function Done({ said }: { said: Notice | undefined }) {
  return said && !said.alert ? (
    <p className="title-said" role="status" title={said.text}>
      {said.text}
    </p>
  ) : null;
}

/** Cards in two or three columns, fewer when the window is narrow. */
export function Tiles({
  left,
  right,
  third,
}: {
  left: ReactNode;
  right: ReactNode;
  third?: ReactNode;
}) {
  return (
    <div className="tiles">
      <div>{left}</div>
      <div>{right}</div>
      {third ? <div>{third}</div> : null}
    </div>
  );
}

/** Cards of one size beside each other: four, two or one to a line. */
export function TileGrid({ children }: { children: ReactNode }) {
  return <div className="tile-grid">{children}</div>;
}

/** One small card. Its heading is left out when the page's title already says it. */
export function Tile({
  name,
  label,
  count,
  actions,
  ask,
  asking = false,
  className,
  children,
}: {
  name?: string | undefined;
  /** What a screen reader calls it, when its heading does not say it or is left out. */
  label?: string | undefined;
  count?: ReactNode;
  actions?: ReactNode;
  /** The question about one of its actions, asked over the heading while `asking`. */
  ask?: ReactNode;
  asking?: boolean | undefined;
  className?: string | undefined;
  children?: ReactNode;
}) {
  const heading = name ? (
    <header className="tile-name">
      <h3>{name}</h3>
      {count === undefined ? null : <b>{count}</b>}
      {actions ? <div className="tile-actions">{actions}</div> : null}
    </header>
  ) : null;
  return (
    <section aria-label={label ?? name} className={className ? `tile ${className}` : 'tile'}>
      {ask ? (
        <Wipe over={asking} other={ask}>
          {heading}
        </Wipe>
      ) : (
        heading
      )}
      {children}
    </section>
  );
}

/** The heading of a list that follows on a page. */
export function GroupName({
  name,
  count,
  children,
}: {
  name: ReactNode;
  count?: ReactNode;
  /** Buttons for the whole list. */
  children?: ReactNode;
}) {
  return (
    <header className="group-name">
      <h3>{name}</h3>
      {count === undefined ? null : <b>{count}</b>}
      {children ? <div className="tile-actions">{children}</div> : null}
    </header>
  );
}

/** What went wrong on the page, with what can be done about it. */
export function PageAlert({ children }: { children: ReactNode }) {
  return (
    <p className="page-alert" role="alert">
      {children}
    </p>
  );
}

/** An empty list, in its place; one that is the whole page has the page's picture too. */
export function Empty({ icon, children }: { icon?: IconName | undefined; children: ReactNode }) {
  return (
    <p className="page-empty">
      {icon ? <AppIcon name={icon} size={48} /> : null}
      <span>{children}</span>
    </p>
  );
}
