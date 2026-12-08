import type { ReactNode } from 'react';
import './settings-page.css';

export interface StateMark {
  readonly label: string;
  readonly tone?: 'warning' | 'danger' | undefined;
  /** The whole of it, beside the pointer. */
  readonly about?: string | undefined;
}

/** A thing's state in a word or two; what its switch already says needs no mark. */
export function Mark({ mark }: { mark: StateMark | undefined }) {
  return mark ? (
    <span className="tag" data-tone={mark.tone} title={mark.about}>
      {mark.label}
    </span>
  ) : null;
}

/** A short list of facts, each with its name. Facts without a value are left out. */
export function Facts({ facts }: { facts: readonly (readonly [string, ReactNode])[] }) {
  return (
    <dl className="facts">
      {facts.map(([name, value]) =>
        value === undefined || value === null || value === '' ? null : (
          <div key={name}>
            <dt>{name}</dt>
            <dd>{value}</dd>
          </div>
        ),
      )}
    </dl>
  );
}
