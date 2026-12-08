import type { ReactNode } from 'react';
import './form-row.css';

/** The fields of a form in two columns, one when there is no room. */
export function FormRows({ children }: { children: ReactNode }) {
  return <div className="form-rows">{children}</div>;
}

/** A field on one line: its name and the control. What is wrong with it stands under it. */
export function FormRow({
  name,
  hint,
  wide = false,
  plain = false,
  unit,
  issue,
  children,
}: {
  name: string;
  /** More about it, beside the pointer. */
  hint?: string | undefined;
  /** Takes both columns. */
  wide?: boolean | undefined;
  /** Holds several controls, which name themselves: pressing the row's name presses none. */
  plain?: boolean | undefined;
  unit?: string | undefined;
  issue?: ReactNode;
  children: ReactNode;
}) {
  const Row = plain ? 'div' : 'label';
  return (
    <Row className={wide ? 'form-row is-wide' : 'form-row'}>
      <span className="form-row-name" title={hint ?? name}>
        {name}
      </span>
      <span className="form-row-field">
        {children}
        {unit ? <span className="setting-unit">{unit}</span> : null}
      </span>
      {issue}
    </Row>
  );
}
