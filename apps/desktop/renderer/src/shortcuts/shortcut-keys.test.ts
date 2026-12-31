import { expect, test } from 'vitest';
import {
  DEFAULT_SHORTCUTS,
  SHORTCUT_DEFINITIONS,
  canonicalKeyFromEvent,
  matchesShortcut,
  normalizeShortcut,
  scopesOverlap,
  shortcutFromEvent,
  validateShortcutBinding,
} from './shortcut-keys';

test('normalizes shortcut strings and matches events with or without physical code', () => {
  expect(normalizeShortcut('ctrl+return')).toBe('Ctrl+Enter');
  expect(normalizeShortcut('control + shift + m')).toBe('Ctrl+Shift+M');
  expect(normalizeShortcut('  ')).toBe('');
  expect(canonicalKeyFromEvent({ key: 'g', code: 'KeyG' })).toBe('G');
  expect(canonicalKeyFromEvent({ key: 'Enter', code: '' })).toBe('Enter');
  expect(
    shortcutFromEvent({
      key: 'Enter',
      code: 'NumpadEnter',
      ctrlKey: true,
      altKey: false,
      shiftKey: false,
    }),
  ).toBe('Ctrl+Enter');

  const withCode = new KeyboardEvent('keydown', {
    key: 'Enter',
    code: 'Enter',
    ctrlKey: true,
    cancelable: true,
  });
  expect(matchesShortcut(withCode, 'Ctrl+Enter')).toBe(true);

  const withoutCode = new KeyboardEvent('keydown', {
    key: 'l',
    ctrlKey: true,
    cancelable: true,
  });
  expect(matchesShortcut(withoutCode, 'Ctrl+L')).toBe(true);
  expect(matchesShortcut(withoutCode, 'Ctrl+Shift+L')).toBe(false);
});

test('rejects bare keys, Shift+Enter, and reserved OS edit shortcuts', () => {
  expect(validateShortcutBinding('')).toBeUndefined();
  expect(validateShortcutBinding('Ctrl+Enter')).toBeUndefined();
  expect(validateShortcutBinding('Alt+V')).toBeUndefined();
  expect(validateShortcutBinding('Enter')).toMatch(/Ctrl 或 Alt/u);
  expect(validateShortcutBinding('Shift+Enter')).toMatch(/Ctrl 或 Alt/u);
  expect(validateShortcutBinding('Ctrl+C')).toMatch(/系统编辑快捷键/u);
  expect(validateShortcutBinding('Ctrl+V')).toMatch(/系统编辑快捷键/u);
});

test('scopes overlap properly and default bindings have zero internal conflicts', () => {
  expect(scopesOverlap('global', 'settings')).toBe(true);
  expect(scopesOverlap('settings', 'workspace')).toBe(false);
  expect(scopesOverlap('composer', 'workspace')).toBe(true);

  for (let i = 0; i < SHORTCUT_DEFINITIONS.length; i += 1) {
    const a = SHORTCUT_DEFINITIONS[i]!;
    expect(validateShortcutBinding(DEFAULT_SHORTCUTS[a.id])).toBeUndefined();
    for (let j = i + 1; j < SHORTCUT_DEFINITIONS.length; j += 1) {
      const b = SHORTCUT_DEFINITIONS[j]!;
      if (!scopesOverlap(a.scope, b.scope)) continue;
      expect(a.defaultKey).not.toBe(b.defaultKey);
    }
  }
});

test('matchesShortcut ignores composing, repeated, prevented, and meta-modified keys', () => {
  const repeated = new KeyboardEvent('keydown', {
    key: 'Enter',
    ctrlKey: true,
    repeat: true,
  });
  const composing = new KeyboardEvent('keydown', {
    key: 'Enter',
    ctrlKey: true,
    isComposing: true,
  });
  const withMeta = new KeyboardEvent('keydown', {
    key: 'Enter',
    ctrlKey: true,
    metaKey: true,
  });
  const prevented = new KeyboardEvent('keydown', {
    key: 'Enter',
    ctrlKey: true,
    cancelable: true,
  });
  prevented.preventDefault();
  expect(matchesShortcut(repeated, 'Ctrl+Enter')).toBe(false);
  expect(matchesShortcut(composing, 'Ctrl+Enter')).toBe(false);
  expect(matchesShortcut(withMeta, 'Ctrl+Enter')).toBe(false);
  expect(matchesShortcut(prevented, 'Ctrl+Enter')).toBe(false);
});
