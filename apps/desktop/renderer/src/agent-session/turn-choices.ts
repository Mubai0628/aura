import { useCallback, useState } from 'react';
import {
  patchPersistedTurnDisclosure,
  readPersistedTurnDisclosure,
  useDesktopUiState,
} from '../desktop-ui-state';
import type { UserFoldChoice } from '../../../shared/ui-state';

export type TurnChoiceField =
  { kind: 'processShown' } | { kind: 'sections' } | { kind: 'userFold'; eventId: string };

export interface TurnChoicePersistence {
  sessionId: string;
  turnTaskId: string;
  /** When true, choices survive exits, restarts, and upgrades via `desktop/ui-state.v1.json`. */
  persistToDisk: boolean;
  field: TurnChoiceField;
}

/**
 * In-memory choices kept for the current app run so leaving a conversation and coming back
 * preserves toggles for both recent turns and dynamically-loaded history. Only recent initial-load
 * turns are mirrored to disk via `desktop-ui-state`.
 */
const kept = new Map<string, unknown>();
const REMEMBERED = 500;

function readDiskValue<T>(persistence: TurnChoicePersistence | undefined): T | undefined {
  if (!persistence?.persistToDisk) return undefined;
  const saved = readPersistedTurnDisclosure(persistence.sessionId, persistence.turnTaskId);
  if (!saved) return undefined;
  if (persistence.field.kind === 'processShown') {
    return saved.processShown as T | undefined;
  }
  if (persistence.field.kind === 'sections') {
    return saved.sections as T | undefined;
  }
  return saved.userFolds?.[persistence.field.eventId] as T | undefined;
}

function writeDiskValue(persistence: TurnChoicePersistence, value: unknown): void {
  if (!persistence.persistToDisk) return;
  if (persistence.field.kind === 'processShown') {
    patchPersistedTurnDisclosure(persistence.sessionId, persistence.turnTaskId, {
      processShown: typeof value === 'boolean' ? value : undefined,
    });
    return;
  }
  if (persistence.field.kind === 'sections') {
    const sections =
      typeof value === 'object' && value !== null && !Array.isArray(value)
        ? (value as Record<string, boolean>)
        : {};
    patchPersistedTurnDisclosure(persistence.sessionId, persistence.turnTaskId, { sections });
    return;
  }
  const current = readPersistedTurnDisclosure(persistence.sessionId, persistence.turnTaskId);
  const nextFolds: Record<string, UserFoldChoice> = { ...(current?.userFolds ?? {}) };
  if (value === 'expanded' || value === 'collapsed') {
    nextFolds[persistence.field.eventId] = value;
  } else {
    delete nextFolds[persistence.field.eventId];
  }
  patchPersistedTurnDisclosure(persistence.sessionId, persistence.turnTaskId, {
    userFolds: nextFolds,
  });
}

export function useTurnChoice<T>(
  key: string,
  initial: T,
  persistence?: TurnChoicePersistence,
): [T, (value: T) => void] {
  // Subscribe so recent turns reflect disk hydration after a restart.
  useDesktopUiState();
  const [, setVersion] = useState(0);

  const value = kept.has(key) ? (kept.get(key) as T) : (readDiskValue<T>(persistence) ?? initial);

  const sessionId = persistence?.sessionId;
  const turnTaskId = persistence?.turnTaskId;
  const persistToDisk = persistence?.persistToDisk ?? false;
  const fieldKind = persistence?.field.kind;
  const fieldEventId = persistence?.field.kind === 'userFold' ? persistence.field.eventId : '';

  const choose = useCallback(
    (next: T) => {
      kept.delete(key);
      kept.set(key, next);
      if (kept.size > REMEMBERED) kept.delete(kept.keys().next().value!);
      if (persistToDisk && sessionId && turnTaskId && fieldKind) {
        const target: TurnChoicePersistence = {
          sessionId,
          turnTaskId,
          persistToDisk,
          field:
            fieldKind === 'userFold'
              ? { kind: 'userFold', eventId: fieldEventId }
              : { kind: fieldKind },
        };
        writeDiskValue(target, next);
      }
      setVersion((n) => n + 1);
    },
    [key, persistToDisk, sessionId, turnTaskId, fieldKind, fieldEventId],
  );
  return [value, choose];
}

/**
 * What the user chose for one stretch of a turn's process, by the keys of its parts, first part
 * first. A stretch is named by its first part, and a long turn's earlier steps are read later, in
 * front of the stretch that was first: a choice kept under any of its parts is the stretch's.
 */
export function sectionChoice(
  chosen: Record<string, boolean>,
  keys: readonly string[],
): boolean | undefined {
  const key = keys.find((key) => Object.hasOwn(chosen, key));
  return key === undefined ? undefined : chosen[key];
}

/** The turn's choices with this stretch set to `open`, kept under its first part only. */
export function withSectionChoice(
  chosen: Record<string, boolean>,
  keys: readonly string[],
  open: boolean,
): Record<string, boolean> {
  const next = Object.fromEntries(Object.entries(chosen).filter(([key]) => !keys.includes(key)));
  next[keys[0]!] = open;
  return next;
}

/** Tests start from a window that kept nothing. */
export function forgetTurnChoices(): void {
  kept.clear();
}
