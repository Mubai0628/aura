import { useEffect } from 'react';
import {
  DEFAULT_SHORTCUTS,
  isRecordingShortcutTarget,
  matchesShortcut,
  type ShortcutId,
} from '../shortcuts/shortcut-keys';
import { getShortcuts } from '../shortcuts/shortcut-store';
import type { ToolKind } from './tool-tabs';

/** Maps each right-sidebar tool to its configurable shortcut id. */
export const TOOL_SHORTCUT_IDS: Partial<Record<ToolKind, ShortcutId>> = {
  review: 'toolReview',
  terminal: 'toolTerminal',
  browser: 'toolBrowser',
  files: 'toolFiles',
  process: 'toolProcess',
  agents: 'toolAgents',
};

/** The default shortcut each tool shows in the tool menu. */
export const TOOL_SHORTCUTS: Partial<Record<ToolKind, string>> = Object.fromEntries(
  Object.entries(TOOL_SHORTCUT_IDS).map(([kind, id]) => [kind, DEFAULT_SHORTCUTS[id!]]),
) as Partial<Record<ToolKind, string>>;

/** Opens (or shows) a tool from its configured shortcut; modals and recorders keep the keyboard. */
export function useToolShortcuts(show: (kind: ToolKind) => void) {
  useEffect(() => {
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
      for (const [kind, id] of Object.entries(TOOL_SHORTCUT_IDS) as [
        ToolKind,
        ShortcutId | undefined,
      ][]) {
        if (!id) continue;
        if (matchesShortcut(event, bindings[id])) {
          event.preventDefault();
          show(kind);
          return;
        }
      }
    };
    window.addEventListener('keydown', keydown);
    return () => window.removeEventListener('keydown', keydown);
  }, [show]);
}
