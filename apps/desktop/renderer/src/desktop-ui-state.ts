import { useSyncExternalStore } from 'react';
import {
  DEFAULT_DESKTOP_UI_STATE,
  isEmptyTurnDisclosure,
  readDesktopUiState,
  type DesktopUiStateV1,
  type PersistedTurnDisclosureV1,
  type UserFoldChoice,
} from '../../shared/ui-state';
import { rememberExpandedWorkspaces } from './sidebar-expansion';

export interface DesktopUiStateSnapshot {
  state: DesktopUiStateV1;
  hydrated: boolean;
  available: boolean;
}

const listeners = new Set<() => void>();

let currentApi: Window['aura']['v1']['uiState'] | undefined;
let started = false;
let snapshot: DesktopUiStateSnapshot = {
  state: DEFAULT_DESKTOP_UI_STATE,
  hydrated: false,
  available: false,
};
// Tracks local mutations issued before hydration completes so a late initial read cannot clobber them.
let pendingExpandedWrite: string[] | undefined;
const pendingTurnWrites = new Map<string, PersistedTurnDisclosureV1>();
const pendingPrunes = new Map<string, Set<string>>();

const turnKey = (sessionId: string, turnTaskId: string) => `${sessionId}\0${turnTaskId}`;

function notify() {
  for (const listener of listeners) listener();
}

function getApi(): Window['aura']['v1']['uiState'] | undefined {
  if (typeof window === 'undefined') return undefined;
  return window.aura?.v1?.uiState;
}

function ensureLoaded() {
  const api = getApi();
  if (started && currentApi === api) return;
  currentApi = api;
  started = true;
  if (!api) {
    snapshot = {
      state: snapshot.state,
      hydrated: true,
      available: false,
    };
    return;
  }
  snapshot = {
    state: snapshot.state,
    hydrated: false,
    available: true,
  };
  void api
    .read()
    .then((raw) => {
      if (currentApi !== api) return;
      const disk = readDesktopUiState(raw);
      const mergedTurns: Record<string, Record<string, PersistedTurnDisclosureV1>> = {};
      for (const [sessionId, turns] of Object.entries(disk.recentTurnDisclosures)) {
        const keep = pendingPrunes.get(sessionId);
        const copied: Record<string, PersistedTurnDisclosureV1> = {};
        for (const [turnId, disclosure] of Object.entries(turns)) {
          if (keep && !keep.has(turnId)) continue;
          copied[turnId] = disclosure;
        }
        if (Object.keys(copied).length > 0) mergedTurns[sessionId] = copied;
      }
      for (const [key, disclosure] of pendingTurnWrites.entries()) {
        const sep = key.indexOf('\0');
        const sessionId = key.slice(0, sep);
        const turnTaskId = key.slice(sep + 1);
        if (isEmptyTurnDisclosure(disclosure)) {
          if (mergedTurns[sessionId]) {
            delete mergedTurns[sessionId][turnTaskId];
            if (Object.keys(mergedTurns[sessionId]).length === 0) delete mergedTurns[sessionId];
          }
        } else {
          mergedTurns[sessionId] = {
            ...(mergedTurns[sessionId] ?? {}),
            [turnTaskId]: disclosure,
          };
        }
      }
      snapshot = {
        state: {
          expandedWorkspaces: pendingExpandedWrite ?? disk.expandedWorkspaces,
          recentTurnDisclosures: mergedTurns,
        },
        hydrated: true,
        available: true,
      };
      pendingExpandedWrite = undefined;
      pendingTurnWrites.clear();
      pendingPrunes.clear();
      notify();
    })
    .catch(() => {
      if (currentApi !== api) return;
      snapshot = {
        ...snapshot,
        hydrated: true,
        available: true,
      };
      notify();
    });
}

function subscribe(listener: () => void): () => void {
  ensureLoaded();
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function getDesktopUiStateSnapshot(): DesktopUiStateSnapshot {
  ensureLoaded();
  return snapshot;
}

export function useDesktopUiState(): DesktopUiStateSnapshot {
  return useSyncExternalStore(subscribe, getDesktopUiStateSnapshot, getDesktopUiStateSnapshot);
}

export function saveExpandedWorkspaces(ids: readonly string[]): void {
  ensureLoaded();
  const normalized = [...new Set(ids)];
  rememberExpandedWorkspaces(normalized);
  if (!snapshot.hydrated) pendingExpandedWrite = normalized;
  snapshot = {
    ...snapshot,
    state: {
      ...snapshot.state,
      expandedWorkspaces: normalized,
    },
  };
  notify();
  const api = getApi();
  if (api) {
    void api.setExpandedWorkspaces(normalized).catch(() => undefined);
  }
}

const EMPTY_SECTIONS: Readonly<Record<string, boolean>> = Object.freeze({});

export function readPersistedTurnDisclosure(
  sessionId: string,
  turnTaskId: string,
): PersistedTurnDisclosureV1 | undefined {
  ensureLoaded();
  return snapshot.state.recentTurnDisclosures[sessionId]?.[turnTaskId];
}

export function usePersistedTurnSections(
  sessionId: string,
  turnTaskId: string,
  enabled: boolean,
): Readonly<Record<string, boolean>> {
  return useSyncExternalStore(
    subscribe,
    () => {
      if (!enabled) return EMPTY_SECTIONS;
      ensureLoaded();
      return (
        snapshot.state.recentTurnDisclosures[sessionId]?.[turnTaskId]?.sections ?? EMPTY_SECTIONS
      );
    },
    () => EMPTY_SECTIONS,
  );
}

export function patchPersistedTurnDisclosure(
  sessionId: string,
  turnTaskId: string,
  patch: {
    processShown?: boolean | undefined;
    sections?: Record<string, boolean> | undefined;
    userFolds?: Record<string, UserFoldChoice> | undefined;
  },
): void {
  ensureLoaded();
  const current = snapshot.state.recentTurnDisclosures[sessionId]?.[turnTaskId] ?? {};
  const next: PersistedTurnDisclosureV1 = {};
  const processShown = Object.hasOwn(patch, 'processShown')
    ? patch.processShown
    : current.processShown;
  if (processShown !== undefined) next.processShown = processShown;
  const sections = Object.hasOwn(patch, 'sections') ? patch.sections : current.sections;
  if (sections && Object.keys(sections).length > 0) next.sections = { ...sections };
  const userFolds = Object.hasOwn(patch, 'userFolds') ? patch.userFolds : current.userFolds;
  if (userFolds && Object.keys(userFolds).length > 0) next.userFolds = { ...userFolds };

  const nextSessions = { ...snapshot.state.recentTurnDisclosures };
  const nextTurns = { ...(nextSessions[sessionId] ?? {}) };
  if (isEmptyTurnDisclosure(next)) {
    delete nextTurns[turnTaskId];
  } else {
    nextTurns[turnTaskId] = next;
  }
  if (Object.keys(nextTurns).length > 0) nextSessions[sessionId] = nextTurns;
  else delete nextSessions[sessionId];

  if (!snapshot.hydrated) {
    pendingTurnWrites.set(turnKey(sessionId, turnTaskId), next);
  }
  snapshot = {
    ...snapshot,
    state: {
      ...snapshot.state,
      recentTurnDisclosures: nextSessions,
    },
  };
  notify();
  const api = getApi();
  if (api) {
    void api.setTurnDisclosure(sessionId, turnTaskId, next).catch(() => undefined);
  }
}

export function prunePersistedSessionTurns(
  sessionId: string,
  keepTurnTaskIds: readonly string[],
): void {
  ensureLoaded();
  if (!snapshot.hydrated) return;
  const existing = snapshot.state.recentTurnDisclosures[sessionId];
  if (!existing) return;
  const keep = new Set(keepTurnTaskIds);
  const nextTurns: Record<string, PersistedTurnDisclosureV1> = {};
  let removed = false;
  for (const [turnId, disclosure] of Object.entries(existing)) {
    if (keep.has(turnId)) nextTurns[turnId] = disclosure;
    else removed = true;
  }
  if (!removed) return;

  const nextSessions = { ...snapshot.state.recentTurnDisclosures };
  if (Object.keys(nextTurns).length > 0) nextSessions[sessionId] = nextTurns;
  else delete nextSessions[sessionId];

  snapshot = {
    ...snapshot,
    state: {
      ...snapshot.state,
      recentTurnDisclosures: nextSessions,
    },
  };
  notify();
  const api = getApi();
  if (api) {
    void api.pruneSessionTurns(sessionId, [...keep]).catch(() => undefined);
  }
}

/** Tests reset the module-level desktop UI state cache between runs. */
export function resetDesktopUiStateForTests(): void {
  currentApi = undefined;
  started = false;
  pendingExpandedWrite = undefined;
  pendingTurnWrites.clear();
  pendingPrunes.clear();
  snapshot = {
    state: DEFAULT_DESKTOP_UI_STATE,
    hydrated: false,
    available: false,
  };
  notify();
}
