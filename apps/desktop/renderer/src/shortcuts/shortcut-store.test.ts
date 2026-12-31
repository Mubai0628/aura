import { beforeEach, expect, test } from 'vitest';
import { DEFAULT_SHORTCUTS } from './shortcut-keys';
import {
  findShortcutConflict,
  getShortcuts,
  hasCustomShortcuts,
  resetAllShortcuts,
  resetShortcut,
  resetShortcutsForTests,
  setShortcut,
} from './shortcut-store';

beforeEach(() => {
  localStorage.clear();
  resetShortcutsForTests();
});

test('persists overrides and explicit unbinding in localStorage', () => {
  expect(getShortcuts()).toEqual(DEFAULT_SHORTCUTS);
  expect(hasCustomShortcuts(getShortcuts())).toBe(false);

  expect(setShortcut('appendSend', 'Alt+Enter')).toEqual({ ok: true });
  expect(setShortcut('toolProcess', '')).toEqual({ ok: true });
  expect(hasCustomShortcuts(getShortcuts())).toBe(true);

  resetShortcutsForTests();
  expect(getShortcuts().appendSend).toBe('Alt+Enter');
  expect(getShortcuts().toolProcess).toBe('');

  resetShortcut('appendSend');
  expect(getShortcuts().appendSend).toBe('Ctrl+Enter');

  resetAllShortcuts();
  expect(getShortcuts()).toEqual(DEFAULT_SHORTCUTS);
  expect(localStorage.getItem('aura.ui.v1.shortcuts')).toBeNull();
});

test('detects overlapping conflicts, allows non-overlapping settings key, and replaces on confirm', () => {
  // Ctrl+F belongs to settings scope, so workspace focusComposer may reuse it without conflict.
  expect(findShortcutConflict('focusComposer', 'Ctrl+F')).toBeUndefined();
  expect(setShortcut('focusComposer', 'Ctrl+F')).toEqual({ ok: true });

  const clash = setShortcut('appendSend', 'Ctrl+P');
  expect(clash.ok).toBe(false);
  if (!clash.ok) {
    expect(clash.conflictId).toBe('toolFiles');
    expect(clash.reason).toContain('文件');
  }

  expect(setShortcut('appendSend', 'Ctrl+P', { replaceConflicts: true })).toEqual({ ok: true });
  expect(getShortcuts().appendSend).toBe('Ctrl+P');
  expect(getShortcuts().toolFiles).toBe('');
});

test('rejects external global hotkey conflicts and recovers cleanly from corrupt storage', () => {
  const blocked = setShortcut('stopTask', 'Ctrl+Alt+Q', {
    externalBindings: [{ name: '电脑操控停止快捷键', key: 'Ctrl+Alt+Q' }],
  });
  expect(blocked.ok).toBe(false);
  if (!blocked.ok) expect(blocked.reason).toContain('电脑操控停止快捷键');

  localStorage.setItem('aura.ui.v1.shortcuts', '{not-json');
  resetShortcutsForTests();
  expect(getShortcuts()).toEqual(DEFAULT_SHORTCUTS);
});
