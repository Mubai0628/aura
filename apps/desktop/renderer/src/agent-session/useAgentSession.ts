import { prunePersistedSessionTurns } from '../desktop-ui-state';
import { coreUnreachable, READ_RETRYING, userMessage } from './user-message';
import { failedAction } from './failure-text';
import { hydrateTurnsText } from './hydrate-turn-texts';
import { hasActiveFlight } from './message-flight';
import {
  clearSessionViewportMemory,
  findAnchorTurnIndex,
  isSessionFollowing,
  readSessionViewportMemory,
  writeSessionViewportMemory,
} from './session-viewport-memory';
import type { AgentSessionProjection, AgentTurnView } from '@aura/contracts/generated';
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';

/** What an earlier page that was not read says; what is shown stays. */
const OLDER_UNREAD = '更早的消息没有读到';
const OLDER_NEXT = '已显示的内容不受影响；再向上滚动会重新读取。';

const sessions = new Map<string, AgentSessionProjection>();
/**
 * A conversation opens with its newest turns, read and drawn at once; earlier turns come a few at
 * a time as the top of the conversation nears (`HistorySentinel`). The polls that follow a running
 * turn read only the newest turns too; what was already read stays in memory.
 */
export const NEWEST_TURNS = 2;
const EARLIER_TURNS = 5;
export const INITIAL_TAIL_WINDOW = 6;
export const MAX_MOUNTED_TURNS = 16;
const ANCHOR_WINDOW_ABOVE = 4;
const ANCHOR_WINDOW_BELOW = 6;
const WINDOW_STEP = 5;
const IDLE_PREFETCH_AHEAD = 15;
const IDLE_PREFETCH_DELAY_MS = 2500;
const EMPTY_ID_SET: ReadonlySet<string> = new Set();

interface WindowBounds {
  sessionId: string;
  start: number;
  end: number;
}

interface SessionState {
  sessionId: string;
  full: AgentSessionProjection | undefined;
  bounds: WindowBounds;
  loading: boolean;
  error: string | undefined;
}

function computeInitialWindow(
  sessionId: string,
  full: AgentSessionProjection | undefined,
): WindowBounds {
  if (!full || full.session_id !== sessionId) {
    return { sessionId, start: 0, end: 0 };
  }
  const total = full.turns.length;
  const memory = readSessionViewportMemory(sessionId, full.runtime_instance_id);
  if (memory && !memory.following && memory.anchorTurnId) {
    const idx = findAnchorTurnIndex(full.turns, memory.anchorTurnId);
    if (idx >= 0) {
      return {
        sessionId,
        start: Math.max(0, idx - ANCHOR_WINDOW_ABOVE),
        end: Math.min(total, idx + ANCHOR_WINDOW_BELOW + 1),
      };
    }
  }
  return {
    sessionId,
    start: Math.max(0, total - INITIAL_TAIL_WINDOW),
    end: total,
  };
}

function initSessionState(sessionId: string): SessionState {
  const cached = sessions.get(sessionId);
  return {
    sessionId,
    full: cached,
    bounds: computeInitialWindow(sessionId, cached),
    loading: !cached,
    error: undefined,
  };
}

function clampBounds(
  bounds: WindowBounds,
  sessionId: string,
  total: number,
): { start: number; end: number } {
  if (bounds.sessionId !== sessionId) {
    return { start: Math.max(0, total - INITIAL_TAIL_WINDOW), end: total };
  }
  const end = Math.max(0, Math.min(bounds.end, total));
  const start = Math.max(0, Math.min(bounds.start, end));
  return { start, end };
}

function sliceProjection(
  full: AgentSessionProjection | undefined,
  start: number,
  end: number,
): AgentSessionProjection | undefined {
  if (!full) return undefined;
  const total = full.turns.length;
  const safeEnd = Math.max(0, Math.min(end, total));
  const safeStart = Math.max(0, Math.min(start, safeEnd));
  if (safeStart === 0 && safeEnd === total) return full;
  const turns = full.turns.slice(safeStart, safeEnd);
  const firstTurnId = turns[0]?.turn.turn_task_id;
  const nextBefore =
    safeStart > 0 && firstTurnId
      ? `cached:${firstTurnId}`
      : (full.next_before_turn_task_id ?? null);
  return { ...full, turns, next_before_turn_task_id: nextBefore };
}

function recoverBranchCursor(
  previous: AgentSessionProjection,
  next: AgentSessionProjection,
  currentCursor: string | null,
): string | null {
  if (currentCursor) return currentCursor;
  const oldestId = next.turns[0]?.turn.turn_task_id ?? null;
  if (!oldestId) return null;
  let importedCount = 0;
  for (const turn of next.turns) {
    if (turn.imported) importedCount += 1;
  }
  if (next.branch_copying && importedCount < next.branch_copying.copied_turns) {
    return oldestId;
  }
  if (
    previous.branch_copying &&
    !next.branch_copying &&
    importedCount < previous.branch_copying.total_turns
  ) {
    return oldestId;
  }
  return null;
}

function mergeMessages(older: AgentTurnView, newer: AgentTurnView): AgentTurnView {
  const users = new Map(older.user_messages.map((m) => [m.event_id, m]));
  const assistants = new Map(older.assistant_messages.map((m) => [m.model_step_id, m]));
  for (const message of newer.user_messages) users.set(message.event_id, message);
  for (const message of newer.assistant_messages) assistants.set(message.model_step_id, message);
  return {
    ...newer,
    user_messages: [...users.values()],
    assistant_messages: [...assistants.values()],
    next_messages: older.next_messages ?? null,
  };
}

function remember(view: AgentSessionProjection) {
  sessions.delete(view.session_id);
  sessions.set(view.session_id, view);
  if (sessions.size > 20) {
    const oldest = sessions.keys().next().value;
    if (oldest) sessions.delete(oldest);
  }
}

const reading = new Map<string, Promise<void>>();

export function hasCachedAgentSession(sessionId: string): boolean {
  return Boolean(sessionId && sessions.has(sessionId));
}

function startSessionPrefetch(sessionId: string): Promise<void> {
  const existing = reading.get(sessionId);
  if (existing) return existing;
  if (typeof window === 'undefined' || typeof window.aura?.v1?.readAgentHistory !== 'function') {
    return Promise.resolve();
  }
  const promise = window.aura.v1
    .readAgentHistory({ session_id: sessionId, before_turn_task_id: null, limit: NEWEST_TURNS })
    .then((result) => {
      if (result.ok && result.value.session_id === sessionId && !sessions.has(sessionId)) {
        remember(result.value);
      }
    })
    .catch(() => undefined)
    .finally(() => {
      reading.delete(sessionId);
    });
  reading.set(sessionId, promise);
  return promise;
}

/**
 * A conversation the pointer rests on, or the keyboard reaches, in the navigation is read ahead —
 * its newest turns, into the window's cache — so a click shows it at once.
 */
export function prefetchAgentSession(sessionId: string): void {
  if (!sessionId || sessions.has(sessionId) || reading.has(sessionId)) return;
  void startSessionPrefetch(sessionId);
}

/** Waits briefly for an uncached session's newest turns before starting a view transition. */
export async function ensureAgentSessionReady(sessionId: string, maxWaitMs = 140): Promise<void> {
  if (!sessionId || sessions.has(sessionId)) return;
  if (typeof window === 'undefined' || typeof window.aura?.v1?.readAgentHistory !== 'function') {
    return;
  }
  const fetchPromise = startSessionPrefetch(sessionId);
  let timer: number | undefined;
  const timeoutPromise = new Promise<void>((resolve) => {
    timer = window.setTimeout(resolve, maxWaitMs);
  });
  try {
    await Promise.race([fetchPromise, timeoutPromise]);
  } finally {
    if (timer !== undefined) window.clearTimeout(timer);
  }
}

function scheduleIdle(callback: () => void): () => void {
  if (typeof window !== 'undefined' && typeof window.requestIdleCallback === 'function') {
    const handle = window.requestIdleCallback(callback, { timeout: 2000 });
    return () => window.cancelIdleCallback(handle);
  }
  const timer = window.setTimeout(callback, 0);
  return () => window.clearTimeout(timer);
}

/**
 * One serialized session read loop with bidirectional windowed rendering and idle background
 * pre-caching. Full loaded history stays in memory while only a compact slice around the viewport
 * anchor (or tail) is mounted in the DOM.
 */
export function useAgentSession(sessionId: string) {
  const [sessionState, setSessionState] = useState<SessionState>(() => initSessionState(sessionId));
  const [loadingOlder, setLoadingOlder] = useState(false);

  if (sessionState.sessionId !== sessionId) {
    setSessionState(initSessionState(sessionId));
  }

  const current = useRef<AgentSessionProjection | undefined>(sessions.get(sessionId));
  const boundsRef = useRef<WindowBounds>(sessionState.bounds);
  const generation = useRef(0);
  const turnReads = useRef(new Set<string>());
  const loadingOlderRef = useRef(false);
  const loadingNewerRef = useRef(false);
  const prefetchBusyRef = useRef(false);

  useLayoutEffect(() => {
    const cached = sessions.get(sessionId);
    current.current = cached;
    boundsRef.current = computeInitialWindow(sessionId, cached);
  }, [sessionId]);

  const setError = useCallback(
    (error: string | undefined) => {
      setSessionState((prev) => (prev.sessionId === sessionId ? { ...prev, error } : prev));
    },
    [sessionId],
  );

  const setProjectionAndBounds = useCallback(
    (
      nextFull: AgentSessionProjection | undefined,
      nextBounds?: WindowBounds,
      extra?: { loading?: boolean; error?: string | undefined },
    ) => {
      if (nextFull !== undefined) current.current = nextFull;
      if (nextBounds !== undefined) boundsRef.current = nextBounds;
      setSessionState((prev) => {
        if (prev.sessionId !== sessionId) return prev;
        return {
          ...prev,
          full: nextFull ?? prev.full,
          bounds:
            nextBounds ??
            (boundsRef.current.sessionId === sessionId ? boundsRef.current : prev.bounds),
          loading: extra?.loading ?? prev.loading,
          error: extra && 'error' in extra ? extra.error : prev.error,
        };
      });
    },
    [sessionId],
  );

  const [loadedHistory, setLoadedHistory] = useState<{
    sessionId: string;
    steps: ReadonlySet<string>;
    users: ReadonlySet<string>;
  }>(() => ({ sessionId, steps: EMPTY_ID_SET, users: EMPTY_ID_SET }));
  const dynamicallyLoadedSteps =
    loadedHistory.sessionId === sessionId ? loadedHistory.steps : EMPTY_ID_SET;
  const dynamicallyLoadedUsers =
    loadedHistory.sessionId === sessionId ? loadedHistory.users : EMPTY_ID_SET;
  const watchedMemoryTurns = useRef<{
    sessionId: string;
    turns: Map<string, { sawRunning: boolean; since: number }>;
  }>({ sessionId, turns: new Map() });
  const [refreshKey, setRefreshKey] = useState(0);
  const refresh = useCallback(() => setRefreshKey((n) => n + 1), []);
  const watchTurnMemory = useCallback(
    (turnTaskId: string) => {
      if (watchedMemoryTurns.current.sessionId !== sessionId) {
        watchedMemoryTurns.current = { sessionId, turns: new Map() };
      }
      watchedMemoryTurns.current.turns.set(turnTaskId, {
        sawRunning: false,
        since: Date.now(),
      });
      refresh();
    },
    [sessionId, refresh],
  );

  useEffect(() => {
    let alive = true;
    const token = ++generation.current;
    let timer: number;
    const read = async () => {
      try {
        const result = await window.aura.v1.readAgentHistory({
          session_id: sessionId,
          before_turn_task_id: null,
          limit: NEWEST_TURNS,
        });
        if (!alive || generation.current !== token) return;
        if (!result.ok) {
          setError(
            coreUnreachable(result.error)
              ? READ_RETRYING
              : userMessage(result.error, READ_RETRYING),
          );
          return;
        }
        const next = result.value;
        if (next.session_id !== sessionId) return;
        const previous = current.current;
        if (watchedMemoryTurns.current.sessionId !== sessionId) {
          watchedMemoryTurns.current = { sessionId, turns: new Map() };
        }
        const liveOlderTurns: AgentTurnView[] = [];
        if (previous?.session_id === sessionId) {
          const nextIds = new Set(next.turns.map((turn) => turn.turn.turn_task_id));
          const watched = watchedMemoryTurns.current.turns;
          const now = Date.now();
          const olderToPoll: Array<{ id: string; before: string }> = [];
          for (let index = 0; index < previous.turns.length; index += 1) {
            const turn = previous.turns[index]!;
            const turnId = turn.turn.turn_task_id;
            if (nextIds.has(turnId) || turn.imported) continue;
            const entry = watched.get(turnId);
            const isRunning = turn.memory_organization?.state === 'running';
            if (!entry && !isRunning) continue;
            const successor = previous.turns[index + 1]?.turn.turn_task_id;
            if (successor) olderToPoll.push({ id: turnId, before: successor });
            if (olderToPoll.length >= 4) break;
          }
          for (const target of olderToPoll) {
            const olderRes = await window.aura.v1
              .readAgentHistory({
                session_id: sessionId,
                before_turn_task_id: target.before,
                limit: 1,
              })
              .catch(() => undefined);
            if (!alive || generation.current !== token) return;
            const updated = olderRes?.ok
              ? olderRes.value.turns.find((turn) => turn.turn.turn_task_id === target.id)
              : undefined;
            if (!updated) continue;
            liveOlderTurns.push(updated);
            const entry = watched.get(target.id);
            if (entry) {
              const orgState = updated.memory_organization?.state;
              if (orgState === 'running') {
                entry.sawRunning = true;
              } else if (
                orgState === 'completed' ||
                entry.sawRunning ||
                now - entry.since > 120_000
              ) {
                watched.delete(target.id);
              }
            }
          }
        }
        const liveNext =
          liveOlderTurns.length > 0 ? { ...next, turns: [...next.turns, ...liveOlderTurns] } : next;
        const sameRuntime =
          previous?.session_id === sessionId &&
          previous.runtime_instance_id === next.runtime_instance_id;
        let nextBounds: WindowBounds | undefined;

        if (sameRuntime) {
          if (BigInt(previous.revision) > BigInt(next.revision)) return;
          if (previous.revision === next.revision) {
            const live = withLiveTurnFields(previous, liveNext);
            if (live !== previous) {
              remember(live);
              setProjectionAndBounds(live, undefined, { error: undefined });
            } else {
              setError(undefined);
            }
            return;
          }
          const newest = new Map(next.turns.map((turn) => [turn.turn.turn_task_id, turn]));
          const liveOlderById = new Map(
            liveOlderTurns.map((turn) => [turn.turn.turn_task_id, turn]),
          );
          const older = new Map(previous.turns.map((turn) => [turn.turn.turn_task_id, turn]));
          next.turns = next.turns.map((turn) => {
            const old = older.get(turn.turn.turn_task_id);
            return old ? mergeMessages(old, turn) : turn;
          });
          const retained = previous.turns
            .filter((turn) => !newest.has(turn.turn.turn_task_id))
            .map((turn) => {
              const live = liveOlderById.get(turn.turn.turn_task_id);
              return live ? mergeMessages(turn, live) : turn;
            });
          next.turns = [...retained, ...next.turns];
          if (retained.length) {
            next.next_before_turn_task_id = recoverBranchCursor(
              previous,
              next,
              previous.next_before_turn_task_id ?? null,
            );
          }
          const prevClamped = clampBounds(boundsRef.current, sessionId, previous.turns.length);
          if (prevClamped.end >= previous.turns.length) {
            const nextEnd = next.turns.length;
            const followingState = isSessionFollowing(sessionId);
            const canTrimTop =
              nextEnd - prevClamped.start > MAX_MOUNTED_TURNS &&
              followingState === true &&
              !hasActiveFlight(sessionId);
            nextBounds = {
              sessionId,
              start: canTrimTop ? nextEnd - MAX_MOUNTED_TURNS : prevClamped.start,
              end:
                !canTrimTop &&
                nextEnd - prevClamped.start > MAX_MOUNTED_TURNS &&
                followingState === false
                  ? prevClamped.start + MAX_MOUNTED_TURNS
                  : nextEnd,
            };
          }
        } else {
          if (previous?.session_id === sessionId) {
            clearSessionViewportMemory(sessionId);
          }
          nextBounds = computeInitialWindow(sessionId, next);
        }

        remember(next);
        setProjectionAndBounds(next, nextBounds, { error: undefined });
        void hydrateTurnsText(sessionId, next.turns.slice(-INITIAL_TAIL_WINDOW), {
          concurrency: 4,
        });
        prunePersistedSessionTurns(
          sessionId,
          next.turns.slice(-NEWEST_TURNS).map((turn) => turn.turn.turn_task_id),
        );
      } catch (reason) {
        if (alive) {
          setError(failedAction(reason, '暂时读不到这个会话', '会自动重试；一直这样请重启 Aura。'));
        }
      } finally {
        if (alive && generation.current === token) {
          setSessionState((prev) =>
            prev.sessionId === sessionId && prev.loading ? { ...prev, loading: false } : prev,
          );
          timer = window.setTimeout(() => void read(), current.current?.active ? 250 : 1000);
        }
      }
    };
    void read();
    return () => {
      alive = false;
      window.clearTimeout(timer);
    };
  }, [sessionId, refreshKey, setError, setProjectionAndBounds]);

  const activeState =
    sessionState.sessionId === sessionId ? sessionState : initSessionState(sessionId);
  const visibleFull = activeState.full?.session_id === sessionId ? activeState.full : undefined;
  const hasFull = visibleFull !== undefined;
  const isActive = Boolean(visibleFull?.active);
  const runtimeId = visibleFull?.runtime_instance_id;

  // Idle background prefetch fills RAM cache without shifting the mounted slice or re-rendering.
  useEffect(() => {
    if (activeState.loading || !hasFull || isActive || !runtimeId) {
      return;
    }
    let alive = true;
    const token = generation.current;
    const controller = new AbortController();
    let cancelIdle: (() => void) | undefined;
    const timer = window.setTimeout(() => {
      cancelIdle = scheduleIdle(() => {
        if (!alive || generation.current !== token || prefetchBusyRef.current) return;
        const base = current.current;
        if (!base || base.session_id !== sessionId || base.active) return;
        if (base.branch_copying && !base.branch_copying.failed) return;
        if (loadingOlderRef.current || hasActiveFlight(sessionId)) return;
        const { start } = clampBounds(boundsRef.current, sessionId, base.turns.length);
        prefetchBusyRef.current = true;
        void (async () => {
          try {
            if (start > 0) {
              const from = Math.max(0, start - IDLE_PREFETCH_AHEAD);
              await hydrateTurnsText(sessionId, base.turns.slice(from, start), {
                concurrency: 1,
                signal: controller.signal,
              });
              return;
            }
            if (!base.next_before_turn_task_id || loadingOlderRef.current) return;
            const result = await window.aura.v1.readAgentHistory({
              session_id: sessionId,
              before_turn_task_id: base.next_before_turn_task_id,
              limit: EARLIER_TURNS,
            });
            if (
              !alive ||
              controller.signal.aborted ||
              generation.current !== token ||
              !result.ok ||
              result.value.session_id !== sessionId ||
              result.value.runtime_instance_id !== runtimeId
            ) {
              return;
            }
            const latest = current.current;
            if (!latest || latest.runtime_instance_id !== runtimeId) return;
            const rows = new Map<string, AgentTurnView>(
              result.value.turns.map((t) => [t.turn.turn_task_id, t]),
            );
            const addedTurns = [...rows.values()].filter(
              (t) =>
                !latest.turns.some(
                  (existing) => existing.turn.turn_task_id === t.turn.turn_task_id,
                ),
            );
            if (addedTurns.length === 0) return;
            for (const row of latest.turns) rows.set(row.turn.turn_task_id, row);
            const next: AgentSessionProjection = {
              ...latest,
              turns: [...rows.values()],
              next_before_turn_task_id: result.value.next_before_turn_task_id ?? null,
            };
            const addedCount = next.turns.length - latest.turns.length;
            if (addedCount > 0) {
              current.current = next;
              remember(next);
              boundsRef.current = {
                sessionId,
                start: boundsRef.current.start + addedCount,
                end: boundsRef.current.end + addedCount,
              };
              await hydrateTurnsText(sessionId, addedTurns, {
                concurrency: 1,
                signal: controller.signal,
              });
            }
          } catch {
            // Speculative idle prefetch never surfaces errors to the active view.
          } finally {
            prefetchBusyRef.current = false;
          }
        })();
      });
    }, IDLE_PREFETCH_DELAY_MS);
    return () => {
      alive = false;
      controller.abort();
      window.clearTimeout(timer);
      cancelIdle?.();
    };
  }, [sessionId, activeState.loading, hasFull, isActive, runtimeId]);

  /** Read or reveal one page of earlier turns. */
  const loadOlder = useCallback(
    async (beforeCommit?: () => void): Promise<boolean | undefined> => {
      const base = current.current;
      if (
        !base ||
        base.session_id !== sessionId ||
        loadingOlderRef.current ||
        loadingNewerRef.current
      ) {
        return undefined;
      }
      const clamped = clampBounds(boundsRef.current, sessionId, base.turns.length);
      const token = generation.current;
      if (clamped.start > 0) {
        loadingOlderRef.current = true;
        setLoadingOlder(true);
        try {
          const initialStart = Math.max(0, clamped.start - WINDOW_STEP);
          await hydrateTurnsText(sessionId, base.turns.slice(initialStart, clamped.start), {
            concurrency: 4,
          });
          const latest = current.current;
          if (
            generation.current !== token ||
            !latest ||
            latest.runtime_instance_id !== base.runtime_instance_id
          ) {
            return undefined;
          }
          const cur = clampBounds(boundsRef.current, sessionId, latest.turns.length);
          if (cur.start <= 0) return undefined;
          const nextStart = Math.max(0, cur.start - WINDOW_STEP);
          const nextEnd = Math.min(
            latest.turns.length,
            Math.min(cur.end, nextStart + MAX_MOUNTED_TURNS),
          );
          beforeCommit?.();
          setProjectionAndBounds(latest, {
            sessionId,
            start: nextStart,
            end: nextEnd,
          });
          return true;
        } finally {
          loadingOlderRef.current = false;
          setLoadingOlder(false);
        }
      }
      if (!base.next_before_turn_task_id) return undefined;
      loadingOlderRef.current = true;
      setLoadingOlder(true);
      try {
        const result = await window.aura.v1.readAgentHistory({
          session_id: sessionId,
          before_turn_task_id: base.next_before_turn_task_id,
          limit: EARLIER_TURNS,
        });
        if (
          generation.current !== token ||
          current.current?.runtime_instance_id !== base.runtime_instance_id
        ) {
          return undefined;
        }
        if (!result.ok) {
          setError(failedAction(result.error, OLDER_UNREAD, OLDER_NEXT));
          return false;
        }
        if (
          result.value.runtime_instance_id !== base.runtime_instance_id ||
          result.value.session_id !== sessionId
        ) {
          return undefined;
        }
        const rows = new Map<string, AgentTurnView>(
          result.value.turns.map((t) => [t.turn.turn_task_id, t]),
        );
        const existingIds = new Set(current.current.turns.map((t) => t.turn.turn_task_id));
        const addedTurns = [...rows.values()].filter((t) => !existingIds.has(t.turn.turn_task_id));
        if (addedTurns.length > 0) {
          await hydrateTurnsText(sessionId, addedTurns, { concurrency: 4 });
        }
        if (
          generation.current !== token ||
          current.current?.runtime_instance_id !== base.runtime_instance_id
        ) {
          return undefined;
        }
        for (const row of current.current.turns) rows.set(row.turn.turn_task_id, row);
        const mergedTurns = [...rows.values()];
        const next: AgentSessionProjection = {
          ...current.current,
          turns: mergedTurns,
          next_before_turn_task_id: result.value.next_before_turn_task_id ?? null,
        };
        if (result.value.branch_copying !== undefined) {
          next.branch_copying = result.value.branch_copying;
        }
        next.next_before_turn_task_id = recoverBranchCursor(
          current.current,
          next,
          next.next_before_turn_task_id ?? null,
        );
        const latest = current.current;
        const cur = clampBounds(boundsRef.current, sessionId, latest.turns.length);
        const delta = next.turns.length - latest.turns.length;
        const moved = delta > 0 || next.next_before_turn_task_id !== base.next_before_turn_task_id;
        const rawEnd = cur.end + Math.max(0, delta);
        const nextEnd = Math.min(next.turns.length, Math.min(rawEnd, MAX_MOUNTED_TURNS));
        const nextBounds = moved ? { sessionId, start: 0, end: nextEnd } : undefined;
        if (moved) beforeCommit?.();
        remember(next);
        setProjectionAndBounds(next, nextBounds);
        return moved;
      } catch (reason) {
        setError(failedAction(reason, OLDER_UNREAD, OLDER_NEXT));
        return false;
      } finally {
        loadingOlderRef.current = false;
        setLoadingOlder(false);
      }
    },
    [sessionId, setError, setProjectionAndBounds],
  );

  /** Reveal one cached page of newer turns while browsing an anchored historical window. */
  const loadNewer = useCallback(
    async (beforeCommit?: () => void): Promise<boolean | undefined> => {
      const base = current.current;
      if (
        !base ||
        base.session_id !== sessionId ||
        loadingOlderRef.current ||
        loadingNewerRef.current
      ) {
        return undefined;
      }
      const clamped = clampBounds(boundsRef.current, sessionId, base.turns.length);
      if (clamped.end >= base.turns.length) return undefined;
      const token = generation.current;
      const initialEnd = Math.min(base.turns.length, clamped.end + WINDOW_STEP);
      loadingNewerRef.current = true;
      try {
        await hydrateTurnsText(sessionId, base.turns.slice(clamped.end, initialEnd), {
          concurrency: 4,
        });
        const latest = current.current;
        if (
          generation.current !== token ||
          !latest ||
          latest.runtime_instance_id !== base.runtime_instance_id
        ) {
          return undefined;
        }
        const cur = clampBounds(boundsRef.current, sessionId, latest.turns.length);
        if (cur.end >= latest.turns.length) return undefined;
        const nextEnd = Math.min(latest.turns.length, cur.end + WINDOW_STEP);
        const nextStart = Math.max(cur.start, nextEnd - MAX_MOUNTED_TURNS);
        beforeCommit?.();
        setProjectionAndBounds(latest, { sessionId, start: nextStart, end: nextEnd });
        return true;
      } finally {
        loadingNewerRef.current = false;
      }
    },
    [sessionId, setProjectionAndBounds],
  );

  const jumpToLatest = useCallback(() => {
    const base = current.current;
    if (!base || base.session_id !== sessionId) return;
    const total = base.turns.length;
    writeSessionViewportMemory(sessionId, {
      runtimeInstanceId: base.runtime_instance_id,
      following: true,
      anchorTurnId: null,
      anchorViewportOffset: 0,
      scrollTop: 0,
    });
    setProjectionAndBounds(base, {
      sessionId,
      start: Math.max(0, total - INITIAL_TAIL_WINDOW),
      end: total,
    });
  }, [sessionId, setProjectionAndBounds]);

  /** Read one page of earlier messages inside one turn. */
  const loadTurnOlder = useCallback(
    async (id: string, beforeCommit?: () => void): Promise<boolean | undefined> => {
      const base = current.current;
      const cursor = base?.turns.find((t) => t.turn.turn_task_id === id)?.next_messages;
      if (!base || !cursor || turnReads.current.has(id)) return undefined;
      const token = generation.current;
      turnReads.current.add(id);
      try {
        const result = await window.aura.v1.readAgentHistory({
          session_id: sessionId,
          before_turn_task_id: null,
          within_turn: cursor,
          limit: 10,
        });
        if (
          generation.current !== token ||
          current.current?.runtime_instance_id !== base.runtime_instance_id
        ) {
          return undefined;
        }
        if (!result.ok) {
          setError(failedAction(result.error, OLDER_UNREAD, OLDER_NEXT));
          return false;
        }
        if (
          result.value.session_id !== sessionId ||
          result.value.runtime_instance_id !== base.runtime_instance_id
        ) {
          return undefined;
        }
        const older = result.value.turns.find((t) => t.turn.turn_task_id === id);
        if (!older) return false;
        const before = current.current.turns.find((t) => t.turn.turn_task_id === id);
        const existingStepIds = new Set(
          before?.assistant_messages.map((message) => message.model_step_id) ?? [],
        );
        const existingUserIds = new Set(
          before?.user_messages.map((message) => message.event_id) ?? [],
        );
        const addedSteps = older.assistant_messages
          .map((message) => message.model_step_id)
          .filter((stepId) => !existingStepIds.has(stepId));
        const addedUsers = older.user_messages
          .map((message) => message.event_id)
          .filter((eventId) => !existingUserIds.has(eventId));
        const merged = before ? mergeMessages(older, before) : older;
        const next = {
          ...current.current,
          turns: current.current.turns.map((t) =>
            t.turn.turn_task_id === id ? mergeMessages(older, t) : t,
          ),
        };
        const moved = !before
          ? true
          : merged.user_messages.length > before.user_messages.length ||
            merged.assistant_messages.length > before.assistant_messages.length ||
            merged.next_messages !== before.next_messages;
        if (moved) {
          if (addedSteps.length > 0 || addedUsers.length > 0) {
            setLoadedHistory((prev) => {
              const steps = prev.sessionId === sessionId ? new Set(prev.steps) : new Set<string>();
              const users = prev.sessionId === sessionId ? new Set(prev.users) : new Set<string>();
              for (const stepId of addedSteps) steps.add(stepId);
              for (const eventId of addedUsers) users.add(eventId);
              return { sessionId, steps, users };
            });
          }
          beforeCommit?.();
        }
        remember(next);
        setProjectionAndBounds(next);
        return moved;
      } catch (reason) {
        setError(failedAction(reason, OLDER_UNREAD, OLDER_NEXT));
        return false;
      } finally {
        turnReads.current.delete(id);
      }
    },
    [sessionId, setError, setProjectionAndBounds],
  );

  const totalTurnsCount = visibleFull?.turns.length ?? 0;
  const clamped = clampBounds(activeState.bounds, sessionId, totalTurnsCount);
  const projection = useMemo(
    () => sliceProjection(visibleFull, clamped.start, clamped.end),
    [visibleFull, clamped.start, clamped.end],
  );
  const hasNewerTurns = visibleFull !== undefined && clamped.end < totalTurnsCount;
  const newerCursor = hasNewerTurns
    ? `cached-newer:${visibleFull.turns[clamped.end]?.turn.turn_task_id ?? clamped.end}`
    : null;

  return {
    projection,
    latestTurn: visibleFull?.turns.at(-1),
    fullTurns: visibleFull?.turns,
    loading: activeState.loading,
    error: activeState.error,
    refresh,
    loadOlder,
    loadingOlder,
    loadNewer,
    hasNewerTurns,
    newerCursor,
    jumpToLatest,
    totalTurnsCount,
    windowStart: clamped.start,
    loadTurnOlder,
    watchTurnMemory,
    dynamicallyLoadedSteps,
    dynamicallyLoadedUsers,
  };
}

/** Merge the live fields of the reported turns even while their stored revision is unchanged. */
function withLiveTurnFields(
  previous: AgentSessionProjection,
  next: AgentSessionProjection,
): AgentSessionProjection {
  const reported = new Map(
    next.turns.flatMap((turn) =>
      turn.assistant_messages.map((message) => [message.model_step_id, message.tool_input ?? []]),
    ),
  );
  const reportedTurns = new Map(next.turns.map((turn) => [turn.turn.turn_task_id, turn]));
  let changed = false;
  const turns = previous.turns.map((turn) => {
    const latest = reportedTurns.get(turn.turn.turn_task_id);
    if (!latest) return turn;
    const diagnostic = latest.diagnostic;
    const memoryOrg = latest.memory_organization;
    const modelRetrying = latest.model_retrying;
    const memoryOrgChanged =
      JSON.stringify(memoryOrg ?? null) !== JSON.stringify(turn.memory_organization ?? null);
    const modelRetryingChanged =
      JSON.stringify(modelRetrying ?? null) !== JSON.stringify(turn.model_retrying ?? null);
    const messages = turn.assistant_messages.map((message) => {
      const input = reported.get(message.model_step_id);
      if (input === undefined || JSON.stringify(input) === JSON.stringify(message.tool_input ?? []))
        return message;
      return { ...message, tool_input: input };
    });
    if (
      diagnostic === turn.diagnostic &&
      !memoryOrgChanged &&
      !modelRetryingChanged &&
      messages.every((message, index) => message === turn.assistant_messages[index])
    ) {
      return turn;
    }
    changed = true;
    const updated = { ...turn, assistant_messages: messages };
    if (diagnostic === undefined) {
      delete updated.diagnostic;
    } else {
      updated.diagnostic = diagnostic;
    }
    if (memoryOrg === undefined) {
      delete updated.memory_organization;
    } else {
      updated.memory_organization = memoryOrg;
    }
    if (modelRetrying === undefined) {
      delete updated.model_retrying;
    } else {
      updated.model_retrying = modelRetrying;
    }
    return updated;
  });
  const branchCopyingChanged =
    JSON.stringify(previous.branch_copying ?? null) !== JSON.stringify(next.branch_copying ?? null);
  if (!changed && !branchCopyingChanged) return previous;
  const updated: AgentSessionProjection = changed ? { ...previous, turns } : { ...previous };
  if (branchCopyingChanged) {
    if (next.branch_copying === undefined) {
      delete updated.branch_copying;
    } else {
      updated.branch_copying = next.branch_copying;
    }
    updated.next_before_turn_task_id = recoverBranchCursor(
      previous,
      updated,
      previous.next_before_turn_task_id ?? null,
    );
  }
  return updated;
}
