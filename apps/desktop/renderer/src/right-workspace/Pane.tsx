import type { ReactNode } from 'react';
import './pane.css';

/** The first line of a page in the right sidebar: what it lists, how many, and its buttons. */
export function PaneBar({
  name,
  count,
  children,
}: {
  name: string;
  count?: number | undefined;
  children?: ReactNode;
}) {
  return (
    <div className="pane-bar">
      <h3>{name}</h3>
      {count === undefined ? null : <b>{count}</b>}
      <div>{children}</div>
    </div>
  );
}
