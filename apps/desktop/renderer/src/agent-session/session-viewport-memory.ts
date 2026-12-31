import type { AgentTurnView } from '@aura/contracts/generated';

export interface SessionViewportMemoryEntry {
  runtimeInstanceId: string;
  following: boolean;
  anchorTurnId: string | null;
  anchorViewportOffset: number;
  scrollTop: number;
}

const MAX_ENTRIES = 40;
const entries = new Map<string, SessionViewportMemoryEntry>();
const followingStates = new Map<string, boolean>();

export function setSessionFollowing(sessionId: string, following: boolean): void {
  if (!sessionId) return;
  followingStates.delete(sessionId);
  followingStates.set(sessionId, following);
  if (followingStates.size > MAX_ENTRIES) {
    const oldest = followingStates.keys().next().value;
    if (oldest !== undefined) followingStates.delete(oldest);
  }
}

export function clearSessionFollowing(sessionId?: string): void {
  if (sessionId === undefined) {
    followingStates.clear();
  } else {
    followingStates.delete(sessionId);
  }
}

export function isSessionFollowing(sessionId: string): boolean | undefined {
  return sessionId ? followingStates.get(sessionId) : undefined;
}

export function readSessionViewportMemory(
  sessionId: string,
  runtimeInstanceId?: string,
): SessionViewportMemoryEntry | undefined {
  if (!sessionId) return undefined;
  const entry = entries.get(sessionId);
  if (!entry) return undefined;
  if (runtimeInstanceId && entry.runtimeInstanceId !== runtimeInstanceId) {
    entries.delete(sessionId);
    return undefined;
  }
  entries.delete(sessionId);
  entries.set(sessionId, entry);
  return entry;
}

export function writeSessionViewportMemory(
  sessionId: string,
  entry: SessionViewportMemoryEntry,
): void {
  if (!sessionId) return;
  entries.delete(sessionId);
  entries.set(sessionId, entry);
  if (entries.size > MAX_ENTRIES) {
    const oldest = entries.keys().next().value;
    if (oldest !== undefined) entries.delete(oldest);
  }
}

export function clearSessionViewportMemory(sessionId?: string): void {
  if (sessionId === undefined) {
    entries.clear();
  } else {
    entries.delete(sessionId);
  }
  clearSessionFollowing(sessionId);
}

/**
 * Captures the topmost visible turn anchor inside the conversation viewport for
 * in-memory restoration when switching between sessions during the same Aura run.
 */
export function captureViewportScrollMemory(
  viewport: HTMLElement | null,
  runtimeInstanceId: string,
  following: boolean,
): SessionViewportMemoryEntry | undefined {
  if (!viewport || !runtimeInstanceId) return undefined;
  const viewportRect = viewport.getBoundingClientRect();
  let anchorTurnId: string | null = null;
  let anchorViewportOffset = 0;
  const turnEls = viewport.querySelectorAll<HTMLElement>('.agent-turn');
  let lo = 0;
  let hi = turnEls.length - 1;
  let found = -1;
  while (lo <= hi) {
    const mid = (lo + hi) >> 1;
    const rect = turnEls[mid]!.getBoundingClientRect();
    if (rect.bottom > viewportRect.top + 1) {
      found = mid;
      hi = mid - 1;
    } else {
      lo = mid + 1;
    }
  }
  if (found >= 0) {
    const el = turnEls[found]!;
    const rect = el.getBoundingClientRect();
    if (rect.height > 0) {
      anchorTurnId = el.dataset.turnId ?? null;
      anchorViewportOffset = rect.top - viewportRect.top;
    }
  }
  return {
    runtimeInstanceId,
    following,
    anchorTurnId,
    anchorViewportOffset,
    scrollTop: viewport.scrollTop,
  };
}

export function findTurnElement(viewport: HTMLElement | null, turnId: string): HTMLElement | null {
  if (!viewport || !turnId) return null;
  for (const el of viewport.querySelectorAll<HTMLElement>('.agent-turn')) {
    if (el.dataset.turnId === turnId) return el;
  }
  return null;
}

export function findAnchorTurnIndex(
  turns: readonly AgentTurnView[],
  anchorTurnId: string | null,
): number {
  if (!anchorTurnId) return -1;
  return turns.findIndex((turn) => turn.turn.turn_task_id === anchorTurnId);
}
