/**
 * Desktop UI state persisted to `<dataRoot>/desktop/ui-state.v1.json` so workspace expand/collapse
 * states and disclosure states for initial-load recent turns survive restarts and upgrades.
 */
export const DESKTOP_UI_STATE_CHANNEL = 'aura:v1:desktop-ui-state';

export const MAX_PERSISTED_SESSIONS = 200;
export const MAX_PERSISTED_TURNS_PER_SESSION = 8;
const MAX_EXPANDED_WORKSPACES = 500;
const MAX_SECTION_ENTRIES = 128;
const MAX_USER_FOLD_ENTRIES = 128;
const MAX_ID_LENGTH = 256;

const FORBIDDEN_KEYS = new Set(['__proto__', 'constructor', 'prototype']);

export type UserFoldChoice = 'expanded' | 'collapsed';

export interface PersistedTurnDisclosureV1 {
  processShown?: boolean;
  sections?: Record<string, boolean>;
  userFolds?: Record<string, UserFoldChoice>;
}

export interface DesktopUiStateV1 {
  /** `null` means never saved on disk yet (eligible for one-time migration from `localStorage`). */
  expandedWorkspaces: string[] | null;
  /** Map of `sessionId -> turnTaskId -> disclosure` for initial-load recent turns only. */
  recentTurnDisclosures: Record<string, Record<string, PersistedTurnDisclosureV1>>;
}

export const DEFAULT_DESKTOP_UI_STATE: DesktopUiStateV1 = {
  expandedWorkspaces: null,
  recentTurnDisclosures: {},
};

export type DesktopUiStateCommand =
  | { kind: 'get' }
  | { kind: 'set-expanded-workspaces'; workspaceIds: string[] }
  | {
      kind: 'set-turn-disclosure';
      sessionId: string;
      turnTaskId: string;
      disclosure: PersistedTurnDisclosureV1;
    }
  | { kind: 'prune-session-turns'; sessionId: string; keepTurnTaskIds: string[] };

export interface DesktopUiStateApiV1 {
  read(): Promise<DesktopUiStateV1>;
  setExpandedWorkspaces(workspaceIds: readonly string[]): Promise<DesktopUiStateV1>;
  setTurnDisclosure(
    sessionId: string,
    turnTaskId: string,
    disclosure: PersistedTurnDisclosureV1,
  ): Promise<DesktopUiStateV1>;
  pruneSessionTurns(
    sessionId: string,
    keepTurnTaskIds: readonly string[],
  ): Promise<DesktopUiStateV1>;
}

function isPlainRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function isSafeId(value: unknown): value is string {
  return (
    typeof value === 'string' &&
    value.length > 0 &&
    value.length <= MAX_ID_LENGTH &&
    !FORBIDDEN_KEYS.has(value)
  );
}

function readStringList(value: unknown, max: number): string[] | null {
  if (!Array.isArray(value)) return null;
  const seen = new Set<string>();
  const out: string[] = [];
  for (const item of value) {
    if (!isSafeId(item) || seen.has(item)) continue;
    seen.add(item);
    out.push(item);
    if (out.length >= max) break;
  }
  return out;
}

export function isEmptyTurnDisclosure(disclosure: PersistedTurnDisclosureV1): boolean {
  return (
    disclosure.processShown === undefined &&
    (!disclosure.sections || Object.keys(disclosure.sections).length === 0) &&
    (!disclosure.userFolds || Object.keys(disclosure.userFolds).length === 0)
  );
}

export function readTurnDisclosure(value: unknown): PersistedTurnDisclosureV1 {
  if (!isPlainRecord(value)) return {};
  const out: PersistedTurnDisclosureV1 = {};
  if (typeof value.processShown === 'boolean') out.processShown = value.processShown;
  if (isPlainRecord(value.sections)) {
    const sections: Record<string, boolean> = {};
    let count = 0;
    for (const [key, entry] of Object.entries(value.sections)) {
      if (!isSafeId(key) || typeof entry !== 'boolean') continue;
      sections[key] = entry;
      count += 1;
      if (count >= MAX_SECTION_ENTRIES) break;
    }
    if (count > 0) out.sections = sections;
  }
  if (isPlainRecord(value.userFolds)) {
    const userFolds: Record<string, UserFoldChoice> = {};
    let count = 0;
    for (const [key, entry] of Object.entries(value.userFolds)) {
      if (!isSafeId(key) || (entry !== 'expanded' && entry !== 'collapsed')) continue;
      userFolds[key] = entry;
      count += 1;
      if (count >= MAX_USER_FOLD_ENTRIES) break;
    }
    if (count > 0) out.userFolds = userFolds;
  }
  return out;
}

/** Validates and normalizes untrusted JSON into a bounded `DesktopUiStateV1` snapshot. */
export function readDesktopUiState(value: unknown): DesktopUiStateV1 {
  if (!isPlainRecord(value)) {
    return { expandedWorkspaces: null, recentTurnDisclosures: {} };
  }
  const expandedWorkspaces =
    value.expandedWorkspaces === null
      ? null
      : readStringList(value.expandedWorkspaces, MAX_EXPANDED_WORKSPACES);

  const recentTurnDisclosures: Record<string, Record<string, PersistedTurnDisclosureV1>> = {};
  if (isPlainRecord(value.recentTurnDisclosures)) {
    let sessionCount = 0;
    for (const [sessionId, rawTurns] of Object.entries(value.recentTurnDisclosures)) {
      if (!isSafeId(sessionId) || !isPlainRecord(rawTurns)) continue;
      const turns: Record<string, PersistedTurnDisclosureV1> = {};
      let turnCount = 0;
      for (const [turnId, rawDisclosure] of Object.entries(rawTurns)) {
        if (!isSafeId(turnId)) continue;
        const disclosure = readTurnDisclosure(rawDisclosure);
        if (isEmptyTurnDisclosure(disclosure)) continue;
        turns[turnId] = disclosure;
        turnCount += 1;
        if (turnCount >= MAX_PERSISTED_TURNS_PER_SESSION) break;
      }
      if (turnCount > 0) {
        recentTurnDisclosures[sessionId] = turns;
        sessionCount += 1;
        if (sessionCount >= MAX_PERSISTED_SESSIONS) break;
      }
    }
  }
  return { expandedWorkspaces, recentTurnDisclosures };
}

function isValidTurnDisclosureInput(value: unknown): value is PersistedTurnDisclosureV1 {
  if (!isPlainRecord(value)) return false;
  for (const key of Object.keys(value)) {
    if (key !== 'processShown' && key !== 'sections' && key !== 'userFolds') return false;
  }
  if (value.processShown !== undefined && typeof value.processShown !== 'boolean') return false;
  if (value.sections !== undefined) {
    if (!isPlainRecord(value.sections)) return false;
    for (const [key, entry] of Object.entries(value.sections)) {
      if (!isSafeId(key) || typeof entry !== 'boolean') return false;
    }
  }
  if (value.userFolds !== undefined) {
    if (!isPlainRecord(value.userFolds)) return false;
    for (const [key, entry] of Object.entries(value.userFolds)) {
      if (!isSafeId(key) || (entry !== 'expanded' && entry !== 'collapsed')) return false;
    }
  }
  return true;
}

export function isDesktopUiStateCommand(value: unknown): value is DesktopUiStateCommand {
  if (!isPlainRecord(value) || typeof value.kind !== 'string') return false;
  if (value.kind === 'get') return Object.keys(value).length === 1;
  if (value.kind === 'set-expanded-workspaces') {
    return (
      Object.keys(value).length === 2 &&
      Array.isArray(value.workspaceIds) &&
      value.workspaceIds.every((id) => isSafeId(id))
    );
  }
  if (value.kind === 'set-turn-disclosure') {
    return (
      Object.keys(value).length === 4 &&
      isSafeId(value.sessionId) &&
      isSafeId(value.turnTaskId) &&
      isValidTurnDisclosureInput(value.disclosure)
    );
  }
  if (value.kind === 'prune-session-turns') {
    return (
      Object.keys(value).length === 3 &&
      isSafeId(value.sessionId) &&
      Array.isArray(value.keepTurnTaskIds) &&
      value.keepTurnTaskIds.every((id) => isSafeId(id))
    );
  }
  return false;
}
