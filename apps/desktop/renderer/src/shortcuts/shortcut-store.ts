import { useSyncExternalStore } from 'react';
import {
  DEFAULT_SHORTCUTS,
  SHORTCUT_BY_ID,
  SHORTCUT_DEFINITIONS,
  normalizeShortcut,
  scopesOverlap,
  validateShortcutBinding,
  type ShortcutBindings,
  type ShortcutId,
} from './shortcut-keys';

const STORAGE_KEY = 'aura.ui.v1.shortcuts';

export interface ExternalShortcutBinding {
  name: string;
  key: string;
}

export type SetShortcutResult =
  | { ok: true }
  | {
      ok: false;
      reason: string;
      conflictId?: ShortcutId | undefined;
    };

let initialized = false;
let currentBindings: ShortcutBindings = { ...DEFAULT_SHORTCUTS };
const listeners = new Set<() => void>();

function readStoredBindings(): ShortcutBindings {
  const result: ShortcutBindings = { ...DEFAULT_SHORTCUTS };
  try {
    const raw = window.localStorage.getItem(STORAGE_KEY);
    if (!raw) return result;
    const parsed: unknown = JSON.parse(raw);
    if (typeof parsed !== 'object' || parsed === null || Array.isArray(parsed)) return result;
    const record = parsed as Record<string, unknown>;
    for (const def of SHORTCUT_DEFINITIONS) {
      const value = record[def.id];
      if (typeof value !== 'string') continue;
      const normalized = normalizeShortcut(value);
      if (normalized === undefined) continue;
      if (validateShortcutBinding(normalized) !== undefined) continue;
      result[def.id] = normalized;
    }
  } catch {
    // Missing or unreadable storage starts cleanly from defaults.
  }
  return result;
}

function ensureLoaded(): ShortcutBindings {
  if (!initialized) {
    initialized = true;
    currentBindings = readStoredBindings();
  }
  return currentBindings;
}

function persist(next: ShortcutBindings): void {
  const overrides: Partial<Record<ShortcutId, string>> = {};
  for (const def of SHORTCUT_DEFINITIONS) {
    if (next[def.id] !== def.defaultKey) overrides[def.id] = next[def.id];
  }
  try {
    if (Object.keys(overrides).length === 0) window.localStorage.removeItem(STORAGE_KEY);
    else window.localStorage.setItem(STORAGE_KEY, JSON.stringify(overrides));
  } catch {
    // Best-effort persistence keeps live bindings active for the current window.
  }
}

function commit(next: ShortcutBindings): void {
  currentBindings = next;
  initialized = true;
  persist(next);
  for (const listener of listeners) listener();
}

export function getShortcuts(): ShortcutBindings {
  return ensureLoaded();
}

export function subscribeShortcuts(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function useShortcuts(): ShortcutBindings {
  return useSyncExternalStore(subscribeShortcuts, getShortcuts);
}

export function findShortcutConflict(
  id: ShortcutId,
  binding: string,
  externalBindings: readonly ExternalShortcutBinding[] = [],
): { name: string; conflictId?: ShortcutId | undefined } | undefined {
  const normalized = normalizeShortcut(binding);
  if (!normalized) return undefined;
  const target = SHORTCUT_BY_ID[id];
  const map = ensureLoaded();
  for (const def of SHORTCUT_DEFINITIONS) {
    if (def.id === id) continue;
    if (!scopesOverlap(target.scope, def.scope)) continue;
    if (normalizeShortcut(map[def.id]) === normalized) {
      return { name: def.name, conflictId: def.id };
    }
  }
  for (const ext of externalBindings) {
    if (normalizeShortcut(ext.key) === normalized) {
      return { name: ext.name };
    }
  }
  return undefined;
}

export function setShortcut(
  id: ShortcutId,
  binding: string,
  options: {
    replaceConflicts?: boolean;
    externalBindings?: readonly ExternalShortcutBinding[];
  } = {},
): SetShortcutResult {
  const normalized = normalizeShortcut(binding);
  if (normalized === undefined) {
    return { ok: false, reason: '无法识别这个快捷键组合，请重新按下。' };
  }
  const invalid = validateShortcutBinding(normalized);
  if (invalid) return { ok: false, reason: invalid };

  const current = ensureLoaded();
  if (normalized === '') {
    if (current[id] !== '') commit({ ...current, [id]: '' });
    return { ok: true };
  }

  for (const ext of options.externalBindings ?? []) {
    if (normalizeShortcut(ext.key) === normalized) {
      return {
        ok: false,
        reason: `${normalized} 已被「${ext.name}」使用，请先修改该全局快捷键或换一个组合。`,
      };
    }
  }

  const target = SHORTCUT_BY_ID[id];
  const conflicts = SHORTCUT_DEFINITIONS.filter(
    (def) =>
      def.id !== id &&
      scopesOverlap(target.scope, def.scope) &&
      normalizeShortcut(current[def.id]) === normalized,
  );
  if (conflicts.length > 0 && !options.replaceConflicts) {
    const first = conflicts[0]!;
    return {
      ok: false,
      reason: `${normalized} 已被「${first.name}」使用。`,
      conflictId: first.id,
    };
  }

  const next: ShortcutBindings = { ...current, [id]: normalized };
  if (options.replaceConflicts) {
    for (const conflict of conflicts) next[conflict.id] = '';
  }
  commit(next);
  return { ok: true };
}

export function resetShortcut(id: ShortcutId): SetShortcutResult {
  return setShortcut(id, DEFAULT_SHORTCUTS[id], { replaceConflicts: false });
}

export function resetAllShortcuts(): void {
  commit({ ...DEFAULT_SHORTCUTS });
}

export function hasCustomShortcuts(map: ShortcutBindings): boolean {
  return SHORTCUT_DEFINITIONS.some((def) => map[def.id] !== def.defaultKey);
}

export function resetShortcutsForTests(): void {
  initialized = false;
  currentBindings = { ...DEFAULT_SHORTCUTS };
  listeners.clear();
}
