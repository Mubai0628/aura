import './segmented.css';

/** A few short choices side by side; the ink block slides to the chosen one. */
export function Segmented<T extends string>({
  label,
  value,
  options,
  disabled = false,
  onChange,
}: {
  label: string;
  /** `undefined` while the value is still being read: nothing is marked. */
  value: T | undefined;
  options: readonly (readonly [T, string])[];
  disabled?: boolean | undefined;
  onChange: (value: T) => void;
}) {
  const at = options.findIndex(([option]) => option === value);
  const step = (by: number) => {
    const next = options[(Math.max(0, at) + by + options.length) % options.length];
    if (next && next[0] !== value) onChange(next[0]);
  };
  return (
    <div
      aria-label={label}
      className="segmented"
      role="radiogroup"
      style={{ gridTemplateColumns: `repeat(${options.length}, 1fr)` }}
      onKeyDown={(event) => {
        const by = { ArrowLeft: -1, ArrowUp: -1, ArrowRight: 1, ArrowDown: 1 }[event.key];
        if (by === undefined || disabled) return;
        event.preventDefault();
        step(by);
        const group = event.currentTarget;
        requestAnimationFrame(() =>
          group.querySelector<HTMLElement>('[aria-checked="true"]')?.focus(),
        );
      }}
    >
      {at < 0 ? null : (
        <span
          aria-hidden="true"
          className="segmented-block"
          style={{
            width: `calc((100% - 2px) / ${options.length})`,
            transform: `translateX(${at * 100}%)`,
          }}
        />
      )}
      {options.map(([option, text], index) => (
        <button
          key={option}
          aria-checked={index === at}
          className="segmented-option"
          disabled={disabled}
          role="radio"
          tabIndex={index === Math.max(0, at) ? 0 : -1}
          type="button"
          onClick={() => {
            if (index !== at) onChange(option);
          }}
        >
          {text}
        </button>
      ))}
    </div>
  );
}
