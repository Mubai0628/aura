import { useState, type KeyboardEvent } from 'react';
import { ValueRow } from '../ui/SettingRow';

/** The name of an ordinary key, as Core reads it: a letter, a digit or a function key. */
const ordinary = (code: string): string | undefined =>
  /^(?:Key([A-Z])|Digit(\d)|(F\d{1,2}))$/u.exec(code)?.slice(1).find(Boolean);

/** The keys that take the desktop back: press them in the field to change them. */
export function StopKeys({
  value,
  disabled,
  save,
}: {
  value: string;
  disabled: boolean;
  save: (keys: string) => Promise<boolean>;
}) {
  /** What is held down so far. */
  const [held, setHeld] = useState<string>();
  const press = (event: KeyboardEvent<HTMLInputElement>) => {
    const modifiers = [
      event.ctrlKey ? 'Ctrl' : '',
      event.altKey ? 'Alt' : '',
      event.shiftKey ? 'Shift' : '',
    ].filter(Boolean);
    const key = ordinary(event.code);
    // Tab still leaves the field; any other key is for it alone.
    if (event.key === 'Tab' || (event.type === 'keyup' && held === undefined)) return;
    event.preventDefault();
    event.stopPropagation();
    if (event.type === 'keyup') {
      setHeld(modifiers.length ? `${modifiers.join('+')}+` : undefined);
    } else if (key && (event.ctrlKey || event.altKey)) {
      setHeld(undefined);
      const keys = [...modifiers, key].join('+');
      if (keys !== value) void save(keys);
    } else if (modifiers.length) {
      setHeld(`${modifiers.join('+')}+`);
    }
  };
  return (
    <ValueRow name="停止快捷键" hint="点右侧后按下新的组合键">
      <input
        aria-label="停止快捷键"
        className="small-field computer-stop-keys"
        disabled={disabled}
        readOnly
        value={held ?? value}
        onBlur={() => setHeld(undefined)}
        onKeyDown={press}
        onKeyUp={press}
      />
    </ValueRow>
  );
}
