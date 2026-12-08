import { useState, type ReactNode } from 'react';
import { ValueRow } from './SettingRow';

/**
 * An option's name and its number, on one line. The number is saved when the field is left or
 * Enter is pressed; one out of its range is marked and not saved, and Escape brings the saved one
 * back.
 */
export function NumberRow({
  name,
  hint,
  label = name,
  value,
  unit,
  min,
  max,
  step = 1,
  disabled = false,
  invalid = false,
  onSave,
  children,
}: {
  name: string;
  hint?: string | undefined;
  label?: string | undefined;
  /** `undefined` while it is still being read, `null` when there is none yet. */
  value: number | null | undefined;
  unit?: string | undefined;
  min: number;
  max: number;
  step?: number | undefined;
  disabled?: boolean | undefined;
  /** Core refused the last one. */
  invalid?: boolean | undefined;
  /** Answers whether it was saved; what was typed stays when it was not. */
  onSave: (value: number) => Promise<boolean>;
  /** What else stands on the line, after the name. */
  children?: ReactNode;
}) {
  const [draft, setDraft] = useState<string>();
  const [refused, setRefused] = useState<string>();
  const number = draft === undefined || draft.trim() === '' ? Number.NaN : Number(draft);
  const steps = number / step;
  const wrong =
    draft !== undefined &&
    draft !== '' &&
    !(number >= min && number <= max && Math.abs(steps - Math.round(steps)) < 1e-6);
  const save = () => {
    if (draft === undefined || wrong) return;
    if (draft === '' || number === value) return setDraft(undefined);
    setRefused(undefined);
    void onSave(number).then((saved) => {
      if (!saved) return setRefused(draft);
      // Typing that went on meanwhile is the next one's.
      setDraft((now) => (now === draft ? undefined : now));
    });
  };
  return (
    <ValueRow name={name} hint={wrong ? `${min} 到 ${max}` : hint}>
      {children}
      <input
        aria-invalid={wrong || invalid || (refused !== undefined && refused === draft) || undefined}
        aria-label={label}
        className="small-field is-number"
        disabled={disabled || value === undefined}
        max={max}
        min={min}
        step={step}
        title={wrong ? `请输入 ${min} 到 ${max}` : undefined}
        type="number"
        value={draft ?? value ?? ''}
        onBlur={() => {
          // One that was refused is sent again only when the user asks for it.
          if (draft !== refused) save();
        }}
        onChange={(event) => setDraft(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === 'Enter') save();
          if (event.key !== 'Escape' || draft === undefined) return;
          event.stopPropagation();
          setDraft(undefined);
        }}
      />
      {unit ? <span className="setting-unit">{unit}</span> : null}
    </ValueRow>
  );
}
