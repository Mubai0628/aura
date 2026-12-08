import type { ReactNode } from 'react';

/** One fact in an approval's details; a fact without a value is left out. */
export function Fact({
  name,
  wide = false,
  children,
}: {
  name: string;
  /** Takes the whole width: a text, a list. */
  wide?: boolean;
  children?: ReactNode;
}) {
  return children === undefined || children === null || children === '' ? null : (
    <div className={wide ? 'is-wide' : undefined}>
      <dt>{name}</dt>
      <dd>{children}</dd>
    </div>
  );
}
