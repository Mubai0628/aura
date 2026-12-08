import { useState } from 'react';
import { Segmented } from './Segmented';
import { ValueRow } from './SettingRow';
import { Ask, Wipe } from './Wipe';

/** A choice with one answer that is asked about on the same line before it counts. */
export function GuardedChoice<T extends string>({
  name,
  hint,
  label = name,
  options,
  value,
  guarded,
  ask,
  about,
  yes,
  disabled = false,
  onChange,
}: {
  name: string;
  hint?: string | undefined;
  label?: string | undefined;
  options: readonly (readonly [T, string])[];
  value: T | undefined;
  guarded: T;
  ask: string;
  /** All that the answer allows, beside the question. */
  about?: string | undefined;
  yes: string;
  disabled?: boolean | undefined;
  onChange: (value: T) => void;
}) {
  const [asking, setAsking] = useState(false);
  return (
    <Wipe
      over={asking}
      other={
        <Ask
          about={about}
          question={ask}
          yes={yes}
          onNo={() => setAsking(false)}
          onYes={() => {
            setAsking(false);
            onChange(guarded);
          }}
        />
      }
    >
      <ValueRow name={name} hint={hint}>
        <Segmented
          disabled={disabled}
          label={label}
          options={options}
          value={value}
          onChange={(next) => (next === guarded ? setAsking(true) : onChange(next))}
        />
      </ValueRow>
    </Wipe>
  );
}
