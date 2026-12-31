import { useEffect, useRef } from 'react';
import { isRecordingShortcutTarget, matchesShortcut, type ShortcutId } from './shortcut-keys';
import { getShortcuts } from './shortcut-store';

/** Listens for configured window-level shortcuts while respecting modals, IME, and recorders. */
export function useWindowShortcuts(
  handlers: Partial<Record<ShortcutId, () => void>>,
  enabled = true,
): void {
  const latest = useRef(handlers);
  useEffect(() => {
    latest.current = handlers;
  });

  useEffect(() => {
    if (!enabled) return;
    const keydown = (event: KeyboardEvent) => {
      if (
        event.defaultPrevented ||
        event.isComposing ||
        event.repeat ||
        event.metaKey ||
        isRecordingShortcutTarget() ||
        document.querySelector('dialog[open]')
      ) {
        return;
      }
      const bindings = getShortcuts();
      for (const [id, handler] of Object.entries(latest.current) as [
        ShortcutId,
        (() => void) | undefined,
      ][]) {
        if (!handler) continue;
        if (matchesShortcut(event, bindings[id])) {
          event.preventDefault();
          handler();
          return;
        }
      }
    };
    window.addEventListener('keydown', keydown);
    return () => window.removeEventListener('keydown', keydown);
  }, [enabled]);
}
