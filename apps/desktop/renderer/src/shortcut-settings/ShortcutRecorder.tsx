import { useState, type KeyboardEvent } from 'react';
import { shortcutFromEvent, type ShortcutDefinition } from '../shortcuts/shortcut-keys';
import { ValueRow } from '../ui/SettingRow';

/** Records, clears, or resets one configurable keyboard shortcut. */
export function ShortcutRecorder({
  definition,
  value,
  onCapture,
  onClear,
  onReset,
}: {
  definition: ShortcutDefinition;
  value: string;
  onCapture: (binding: string) => void;
  onClear: () => void;
  onReset: () => void;
}) {
  const [recording, setRecording] = useState(false);
  const [held, setHeld] = useState<string>();
  const modified = value !== definition.defaultKey;

  const stopRecording = () => {
    setRecording(false);
    setHeld(undefined);
  };

  const handleKey = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key === 'Tab') {
      stopRecording();
      return;
    }
    if (event.type === 'keyup') {
      if (!recording || held === undefined) return;
      event.preventDefault();
      event.stopPropagation();
      const modifiers = [
        event.ctrlKey ? 'Ctrl' : '',
        event.altKey ? 'Alt' : '',
        event.shiftKey ? 'Shift' : '',
      ].filter(Boolean);
      setHeld(modifiers.length ? `${modifiers.join('+')}+` : undefined);
      return;
    }
    if (event.nativeEvent.isComposing) return;
    event.preventDefault();
    event.stopPropagation();

    if (event.key === 'Escape' && !event.ctrlKey && !event.altKey && !event.shiftKey) {
      stopRecording();
      event.currentTarget.blur();
      return;
    }
    if (
      (event.key === 'Backspace' || event.key === 'Delete') &&
      !event.ctrlKey &&
      !event.altKey &&
      !event.shiftKey
    ) {
      stopRecording();
      onClear();
      return;
    }

    const modifiers = [
      event.ctrlKey ? 'Ctrl' : '',
      event.altKey ? 'Alt' : '',
      event.shiftKey ? 'Shift' : '',
    ].filter(Boolean);
    const combo = shortcutFromEvent(event);
    if (combo) {
      stopRecording();
      onCapture(combo);
      return;
    }
    setRecording(true);
    setHeld(modifiers.length ? `${modifiers.join('+')}+` : '请按下组合键');
  };

  return (
    <ValueRow name={definition.name} hint={definition.hint}>
      <div className="shortcut-row-controls">
        <input
          aria-label={`${definition.name}快捷键`}
          className={
            recording
              ? 'small-field shortcut-key-input is-recording'
              : 'small-field shortcut-key-input'
          }
          data-shortcut-recorder="true"
          onBlur={stopRecording}
          onFocus={() => setRecording(true)}
          onKeyDown={handleKey}
          onKeyUp={handleKey}
          placeholder="未设置"
          readOnly
          title="点击后按下新的组合键；按 Backspace 清空，按 Esc 取消"
          value={held ?? (recording && !value ? '请按下组合键' : value)}
        />
        {value ? (
          <button
            aria-label={`清空${definition.name}快捷键`}
            className="shortcut-action-button"
            onClick={onClear}
            type="button"
          >
            清空
          </button>
        ) : null}
        {modified ? (
          <button
            aria-label={`恢复${definition.name}默认快捷键`}
            className="shortcut-action-button"
            onClick={onReset}
            type="button"
          >
            恢复默认
          </button>
        ) : null}
      </div>
    </ValueRow>
  );
}
