import type { RefObject } from 'react';
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { endGlide } from './end-glide';
import { hasActiveFlight } from './message-flight';
import {
  captureViewportScrollMemory,
  clearSessionFollowing,
  findTurnElement,
  readSessionViewportMemory,
  setSessionFollowing,
  writeSessionViewportMemory,
} from './session-viewport-memory';

/** How close to the bottom still counts as following the conversation. */
const FOLLOW_SLACK = 90;
/** Content further below the window than this offers the way back to the latest message. */
const AWAY_SLACK = 24;

/** Whether the conversation is taller than its window, so some of it can be below. */
function overflows(viewport: HTMLElement) {
  return viewport.scrollHeight - viewport.clientHeight > AWAY_SLACK;
}

function isFoldAnimating(viewport: HTMLElement) {
  return viewport.querySelector('.agent-user-message-clip[data-animating="true"]') !== null;
}

function isComposerResizing(viewport: HTMLElement) {
  return viewport.parentElement?.querySelector('.composer[data-resizing="true"]') !== null;
}

/**
 * Keeps the conversation at its last message while the reader follows it, and restores each
 * session's browsing position in memory while switching conversations during the same Aura run.
 * Nothing is written to disk, so restarting Aura (new runtime instance) reopens at the latest.
 */
export function useConversationScroll(
  viewportRef: RefObject<HTMLDivElement | null>,
  session: string,
  runtime: string | undefined,
  contentVersion: string,
  flightPending = false,
  hasNewerTurns = false,
  onJumpToLatest?: () => void,
  viewportElement?: HTMLDivElement | null,
) {
  const following = useRef(true);
  const manualHold = useRef(false);
  const lastTop = useRef(0);
  const lastBelowRef = useRef(0);
  const flightPendingRef = useRef(flightPending);
  const hasNewerTurnsRef = useRef(hasNewerTurns);
  const onJumpToLatestRef = useRef(onJumpToLatest);
  useLayoutEffect(() => {
    flightPendingRef.current = flightPending;
    hasNewerTurnsRef.current = hasNewerTurns;
    onJumpToLatestRef.current = onJumpToLatest;
  }, [flightPending, hasNewerTurns, onJumpToLatest]);
  const [end] = useState(endGlide);
  const shown = useRef<string | undefined>(undefined);
  const previousContent = useRef(contentVersion);
  const currentKey = runtime ? `${session}:${runtime}` : '';
  const [hasNewKey, setHasNewKey] = useState<string | null>(null);
  const [away, setAway] = useState(false);
  const hasNew = hasNewKey !== null && hasNewKey === currentKey && (away || hasNewerTurns);
  const flightOwnsScroll = useCallback(
    () => flightPendingRef.current || hasActiveFlight(session),
    [session],
  );
  const getViewport = useCallback(
    () => (viewportElement !== undefined ? viewportElement : viewportRef.current),
    [viewportElement, viewportRef],
  );
  const syncScrollMetrics = useCallback(() => {
    const viewport = getViewport();
    if (!viewport) return;
    lastTop.current = viewport.scrollTop;
    lastBelowRef.current = viewport.scrollHeight - viewport.clientHeight - viewport.scrollTop;
  }, [getViewport]);
  const saveMemory = useCallback(
    (viewport: HTMLElement | null) => {
      if (!viewport || !session || !runtime) return;
      const entry = captureViewportScrollMemory(viewport, runtime, following.current);
      if (entry) writeSessionViewportMemory(session, entry);
    },
    [session, runtime],
  );
  const setFollowing = useCallback(
    (next: boolean) => {
      following.current = next;
      if (session) setSessionFollowing(session, next);
    },
    [session],
  );
  const restoreSessionPosition = useCallback(
    (viewport: HTMLElement, key: string): boolean => {
      end.forget();
      manualHold.current = false;
      shown.current = key;
      const saved = readSessionViewportMemory(session, runtime);
      if (saved && !saved.following) {
        setFollowing(false);
        manualHold.current = true;
        if (saved.anchorTurnId) {
          const anchorEl = findTurnElement(viewport, saved.anchorTurnId);
          if (anchorEl) {
            const viewportRect = viewport.getBoundingClientRect();
            const anchorRect = anchorEl.getBoundingClientRect();
            viewport.scrollTop += anchorRect.top - viewportRect.top - saved.anchorViewportOffset;
          } else {
            viewport.scrollTop = saved.scrollTop;
          }
        } else {
          viewport.scrollTop = saved.scrollTop;
        }
        const below = viewport.scrollHeight - viewport.scrollTop - viewport.clientHeight;
        setAway(hasNewerTurnsRef.current || below > AWAY_SLACK);
        syncScrollMetrics();
        return true;
      }
      setFollowing(!hasNewerTurnsRef.current);
      return false;
    },
    [end, session, runtime, setFollowing, syncScrollMetrics],
  );
  const isFollowing = useCallback(() => following.current, []);
  useLayoutEffect(() => {
    const viewport = getViewport();
    if (!viewport) return;
    if (!runtime) {
      if (following.current && !flightOwnsScroll() && overflows(viewport)) {
        end.snap(viewport);
        syncScrollMetrics();
      }
      return;
    }
    const key = `${session}:${runtime}`;
    if (shown.current !== key) {
      if (restoreSessionPosition(viewport, key)) return;
    } else if (hasNewerTurnsRef.current) {
      setFollowing(false);
      setAway(true);
      syncScrollMetrics();
      return;
    } else if (!overflows(viewport) && !manualHold.current && !isFoldAnimating(viewport)) {
      setFollowing(true);
    }
    if (following.current) setAway(false);
    if (!flightOwnsScroll()) {
      end.resized(viewport, () => following.current, isComposerResizing(viewport));
    }
    syncScrollMetrics();
    if (following.current) saveMemory(viewport);
  }, [
    getViewport,
    restoreSessionPosition,
    session,
    runtime,
    contentVersion,
    end,
    syncScrollMetrics,
    flightOwnsScroll,
    saveMemory,
    setFollowing,
  ]);
  useEffect(() => {
    if (previousContent.current !== contentVersion && !following.current && currentKey) {
      setHasNewKey(currentKey);
    }
    previousContent.current = contentVersion;
  }, [contentVersion, currentKey]);
  useEffect(() => {
    const viewport = getViewport();
    if (!viewport || !runtime) return;
    const key = `${session}:${runtime}`;
    // Fallback for callers whose ancestor ref attached after the initial layout effect.
    if (shown.current !== key) {
      const restoredAway = restoreSessionPosition(viewport, key);
      if (!restoredAway) {
        if (following.current) setAway(false);
        if (!flightOwnsScroll()) {
          end.resized(viewport, () => following.current, isComposerResizing(viewport));
        }
        syncScrollMetrics();
        if (following.current) saveMemory(viewport);
      }
    } else {
      syncScrollMetrics();
    }
    let memoryTimer: ReturnType<typeof setTimeout> | null = null;
    // Snapshot the latest scroll state inside this session's closure so cleanup never
    // reads the viewport after a switch has already repositioned it for the next session.
    const existing = readSessionViewportMemory(session, runtime);
    const matchesExisting = existing !== undefined && existing.following === following.current;
    let lastSavedScrollTop = viewport.scrollTop;
    let lastSavedFollowing = following.current;
    let lastFlushedScrollTop = viewport.scrollTop;
    let lastFlushedScrollHeight = viewport.scrollHeight;
    let lastFlushedFollowing = following.current;
    let lastSavedAnchorTurnId: string | null = matchesExisting ? existing.anchorTurnId : null;
    let lastSavedAnchorOffset = matchesExisting ? existing.anchorViewportOffset : 0;
    let lastFlushedAnchorOffset = lastSavedAnchorOffset;
    const flushMemory = () => {
      const entry = captureViewportScrollMemory(viewport, runtime, following.current);
      if (entry) {
        lastSavedScrollTop = entry.scrollTop;
        lastSavedFollowing = entry.following;
        lastFlushedScrollTop = entry.scrollTop;
        lastFlushedScrollHeight = viewport.scrollHeight;
        lastFlushedFollowing = entry.following;
        lastSavedAnchorTurnId = entry.anchorTurnId;
        lastSavedAnchorOffset = entry.anchorViewportOffset;
        lastFlushedAnchorOffset = entry.anchorViewportOffset;
        writeSessionViewportMemory(session, entry);
      }
    };
    const scheduleSaveMemory = () => {
      const nextScrollTop = viewport.scrollTop;
      const nextScrollHeight = viewport.scrollHeight;
      const nextFollowing = following.current;
      if (
        memoryTimer === null &&
        Math.abs(nextScrollTop - lastFlushedScrollTop) < 0.5 &&
        nextFollowing === lastFlushedFollowing
      ) {
        return;
      }
      lastSavedScrollTop = nextScrollTop;
      lastSavedFollowing = nextFollowing;
      if (
        Math.abs(nextScrollHeight - lastFlushedScrollHeight) >= 0.5 &&
        Math.abs(nextScrollTop - lastFlushedScrollTop) > 1
      ) {
        if (memoryTimer !== null) {
          clearTimeout(memoryTimer);
          memoryTimer = null;
        }
        flushMemory();
        return;
      }
      if (lastSavedAnchorTurnId !== null) {
        lastSavedAnchorOffset = lastFlushedAnchorOffset - (nextScrollTop - lastFlushedScrollTop);
      }
      if (memoryTimer !== null) return;
      memoryTimer = setTimeout(() => {
        memoryTimer = null;
        flushMemory();
      }, 150);
    };
    const recordScrollIfMoved = (userMoved: boolean) => {
      if (userMoved || following.current !== lastFlushedFollowing) {
        scheduleSaveMemory();
      } else if (memoryTimer === null) {
        lastFlushedScrollTop = viewport.scrollTop;
        lastFlushedScrollHeight = viewport.scrollHeight;
      }
    };
    const save = () => {
      const userMoved = Math.abs(viewport.scrollTop - lastTop.current) >= 0.5;
      const wasFollowing = following.current;
      const below = viewport.scrollHeight - viewport.scrollTop - viewport.clientHeight;
      const down =
        viewport.scrollTop > lastTop.current && (below <= 1 || below < lastBelowRef.current - 1);
      const up = viewport.scrollTop < lastTop.current - 1 && below > lastBelowRef.current + 1;
      lastBelowRef.current = below;
      lastTop.current = viewport.scrollTop;
      if (hasNewerTurnsRef.current) {
        setFollowing(false);
        setAway(true);
        recordScrollIfMoved(userMoved);
        return;
      }
      if (following.current && flightOwnsScroll()) return;
      if (following.current && end.put(viewport)) return;
      if (end.gliding()) {
        if (following.current && !up) return;
        setFollowing(false);
        setAway(below > AWAY_SLACK);
        scheduleSaveMemory();
        return;
      }
      setFollowing(below < FOLLOW_SLACK && (following.current || down));
      if (following.current) {
        if (!wasFollowing) end.syncRoom(viewport);
        if (down && below < FOLLOW_SLACK) manualHold.current = false;
        setHasNewKey(null);
      }
      setAway(below > AWAY_SLACK);
      recordScrollIfMoved(userMoved);
    };
    const leave = (event: WheelEvent) => {
      if (event.deltaY < 0 && (overflows(viewport) || hasNewerTurnsRef.current)) {
        setFollowing(false);
      }
    };
    viewport.addEventListener('scroll', save, { passive: true });
    viewport.addEventListener('wheel', leave, { passive: true });
    const resized =
      typeof ResizeObserver === 'undefined'
        ? undefined
        : new ResizeObserver(() => {
            if (hasNewerTurnsRef.current) {
              setFollowing(false);
              setAway(true);
              syncScrollMetrics();
              return;
            }
            if (!overflows(viewport) && !manualHold.current && !isFoldAnimating(viewport)) {
              setFollowing(true);
              setHasNewKey(null);
            }
            if (following.current) {
              setAway(false);
              if (!flightOwnsScroll()) {
                end.resized(viewport, () => following.current, isComposerResizing(viewport));
              }
            } else {
              const below = viewport.scrollHeight - viewport.scrollTop - viewport.clientHeight;
              setAway(below > AWAY_SLACK);
            }
            syncScrollMetrics();
          });
    resized?.observe(viewport);
    for (const child of viewport.children) resized?.observe(child);
    return () => {
      if (memoryTimer !== null) {
        clearTimeout(memoryTimer);
        writeSessionViewportMemory(session, {
          runtimeInstanceId: runtime,
          following: lastSavedFollowing,
          anchorTurnId: lastSavedAnchorTurnId,
          anchorViewportOffset: lastSavedAnchorOffset,
          scrollTop: lastSavedScrollTop,
        });
      }
      viewport.removeEventListener('scroll', save);
      viewport.removeEventListener('wheel', leave);
      resized?.disconnect();
      clearSessionFollowing(session);
    };
  }, [
    getViewport,
    restoreSessionPosition,
    session,
    runtime,
    end,
    syncScrollMetrics,
    flightOwnsScroll,
    saveMemory,
    setFollowing,
  ]);
  return {
    isFollowing,
    syncScrollMetrics,
    stopFollowing: useCallback(() => {
      const viewport = getViewport();
      if (viewport && (overflows(viewport) || hasNewerTurnsRef.current)) {
        setFollowing(false);
      }
    }, [getViewport, setFollowing]),
    stopForEdit: useCallback(() => {
      setFollowing(false);
      manualHold.current = true;
      end.cancel();
    }, [end, setFollowing]),
    hasNew,
    /** Some of the conversation is below the window. */
    away: away || hasNewerTurns,
    follow: useCallback(() => {
      manualHold.current = false;
      setFollowing(true);
      setHasNewKey(null);
      setAway(false);
      if (hasNewerTurnsRef.current && onJumpToLatestRef.current) {
        onJumpToLatestRef.current();
      }
      const viewport = getViewport();
      if (viewport) {
        end.snap(viewport);
        syncScrollMetrics();
        saveMemory(viewport);
      }
    }, [getViewport, end, syncScrollMetrics, saveMemory, setFollowing]),
  };
}
