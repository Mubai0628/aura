import type { ReactNode } from 'react';
import { Wipe } from './Wipe';
import './settings-page.css';

/** A list of things, one line each. */
export function Items({ label, children }: { label?: string | undefined; children: ReactNode }) {
  return (
    <ul aria-label={label} className="items">
      {children}
    </ul>
  );
}

/** A short fact about a thing, such as how many tools a server has; an empty one is left out. */
export type ItemFact = readonly [name: string, value: string | number | null | undefined];

/**
 * One thing on one line: its switch or mark, its name, one fact about it and its buttons. In a wide
 * window it is a card, with more facts along its foot.
 */
export function Item({
  label,
  lead,
  name,
  about,
  tags,
  value,
  code = false,
  actions,
  facts,
  ask,
  asking = false,
  state,
  children,
}: {
  /** What a screen reader calls the line. */
  label?: string | undefined;
  lead?: ReactNode;
  name: ReactNode;
  /** More about it, beside the pointer. */
  about?: string | undefined;
  tags?: ReactNode;
  value?: ReactNode;
  /** The fact is a path or an address. */
  code?: boolean | undefined;
  actions?: ReactNode;
  facts?: readonly ItemFact[] | undefined;
  /** The question about one of its actions, asked over the line while `asking`. */
  ask?: ReactNode;
  asking?: boolean | undefined;
  /** For the page's tests and styles. */
  state?: string | undefined;
  /** What it still has to say, under its line. */
  children?: ReactNode;
}) {
  const line = (
    <div className="item">
      {lead}
      <div className="item-words">
        <strong title={about}>{name}</strong>
        <span
          className={code ? 'setting-value is-code is-wide' : 'setting-value is-wide'}
          title={typeof value === 'string' ? value : undefined}
        >
          {value}
        </span>
      </div>
      {tags}
      {actions}
    </div>
  );
  const told = facts?.filter(([, fact]) => fact !== undefined && fact !== null && fact !== 0);
  return (
    <li aria-label={label} data-state={state}>
      {ask ? (
        <Wipe over={asking} other={ask}>
          {line}
        </Wipe>
      ) : (
        line
      )}
      {children ? <div className="item-more">{children}</div> : null}
      {told?.length ? (
        <dl className="item-facts">
          {told.map(([fact, words]) => (
            <div key={fact}>
              <dt>{fact}</dt>
              <dd>{words}</dd>
            </div>
          ))}
        </dl>
      ) : null}
    </li>
  );
}
