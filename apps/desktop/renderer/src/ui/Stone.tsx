import type { ButtonHTMLAttributes, ReactNode, Ref } from 'react';
import './stone.css';

/**
 * An icon button standing out of its card like a slab of stone: no frame, and it sinks when
 * pressed. Its name shows beside it while the pointer or the keyboard rests on it.
 */
export function Stone({
  label,
  tip,
  tone,
  side = 'above',
  busy = false,
  submit = false,
  children,
  ...button
}: Omit<ButtonHTMLAttributes<HTMLButtonElement>, 'aria-label' | 'className' | 'type'> & {
  /** What it does, and to what. */
  label: string;
  /** The shorter name shown beside it. */
  tip?: string | undefined;
  tone?: 'danger' | 'ink' | undefined;
  /** Where its name shows; below when something above would cut it off. */
  side?: 'above' | 'below' | undefined;
  busy?: boolean | undefined;
  /** Sends the form it stands in. */
  submit?: boolean | undefined;
  ref?: Ref<HTMLButtonElement> | undefined;
  children: ReactNode;
}) {
  return (
    <button
      {...button}
      aria-busy={busy || undefined}
      aria-label={label}
      className="stone"
      data-side={side}
      data-tip={tip ?? label}
      data-tone={tone}
      type={submit ? 'submit' : 'button'}
    >
      <span className="stone-face">{children}</span>
    </button>
  );
}
