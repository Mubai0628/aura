import { useId, type ReactNode } from 'react';
import { HintName } from './HintName';
import { ToggleSwitch } from './ToggleSwitch';
import './setting-row.css';

/** One option with a switch, on one line. */
export function SwitchRow({
  name,
  label = name,
  hint,
  checked,
  disabled = false,
  onChange,
  children,
}: {
  name: string;
  /** What a screen reader calls it, when the card around it says the rest. */
  label?: string | undefined;
  hint?: string | undefined;
  /** `undefined` while the value is still being read. */
  checked: boolean | undefined;
  disabled?: boolean | undefined;
  onChange: (value: boolean) => void;
  /** What else stands on the line, at its end. */
  children?: ReactNode;
}) {
  const id = useId();
  const usable = !disabled && checked !== undefined;
  return (
    <div className="setting-row">
      <ToggleSwitch
        checked={checked}
        describedBy={hint ? id : undefined}
        disabled={disabled}
        label={label}
        onCheckedChange={onChange}
      />
      <HintName
        id={id}
        name={name}
        hint={hint}
        onPress={usable ? () => onChange(!checked) : undefined}
      />
      {children}
    </div>
  );
}

/** An option's name and its value, on one line. */
export function ValueRow({
  name,
  hint,
  children,
}: {
  name: string;
  hint?: string | undefined;
  children: ReactNode;
}) {
  return (
    <div className="setting-row">
      <HintName name={name} hint={hint} />
      {children}
    </div>
  );
}

/** Something Aura found, with a mark for whether it can be used. */
export function StateRow({
  name,
  tone = 'ready',
  children,
}: {
  name: ReactNode;
  tone?: 'ready' | 'idle' | 'warning' | 'danger';
  children?: ReactNode;
}) {
  return (
    <div className="setting-row">
      <i aria-hidden="true" className="state-dot" data-tone={tone} />
      <span className="setting-row-name">{name}</span>
      {children}
    </div>
  );
}
