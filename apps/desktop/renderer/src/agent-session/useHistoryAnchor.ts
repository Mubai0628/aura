import type { AgentTurnView } from '@aura/contracts/generated';
import { useCallback, useEffect, useLayoutEffect, useRef, type RefObject } from 'react';

const FOLLOW_SLACK = 90;

export interface HistoryAnchorScope {
  turnId?: string;
}

interface AnchorSnapshot {
  kind: 'conversation' | 'turn';
  anchorEl: HTMLElement | null;
  anchorDocTop: number;
  oldScrollHeight: number;
  oldScrollTop: number;
}

interface LiveAnchor {
  el: HTMLElement;
  docTop: number;
}

function docTopOf(el: HTMLElement, viewportRect: DOMRect, scrollTop: number): number {
  return el.getBoundingClientRect().top - viewportRect.top + scrollTop;
}

function findBlockInsideTurn(turnEl: HTMLElement, viewportTop: number): HTMLElement {
  const candidates = turnEl.querySelectorAll<HTMLElement>(
    ':scope > :not(.agent-history-sentinel):not(.agent-process), .agent-turn-status, .agent-process-body > :not(.agent-steps), .agent-steps > li',
  );
  for (const el of candidates) {
    if (el.classList.contains('agent-history-sentinel')) continue;
    const rect = el.getBoundingClientRect();
    if (rect.height <= 0 || rect.bottom <= viewportTop + 1) continue;
    return el;
  }
  return turnEl;
}

function findTurnAnchor(
  messages: HTMLElement,
  turnId: string,
  viewportTop: number,
): HTMLElement | null {
  for (const candidate of messages.querySelectorAll<HTMLElement>('.agent-turn')) {
    if (candidate.dataset.turnId === turnId) {
      return findBlockInsideTurn(candidate, viewportTop);
    }
  }
  return null;
}

function pickAnchorFromTurn(turnEl: HTMLElement, rect: DOMRect, viewportTop: number): HTMLElement {
  // When the topmost visible turn extends above the viewport, anchor to the first visible
  // block inside it so async height shifts earlier in the same long turn cannot jump the view.
  return rect.top < viewportTop - 4 ? findBlockInsideTurn(turnEl, viewportTop) : turnEl;
}

function findConversationAnchor(
  messages: HTMLElement,
  viewportTop: number,
  hintEl?: HTMLElement | null,
): HTMLElement | null {
  if (hintEl?.isConnected) {
    const hintTurn = hintEl.closest<HTMLElement>('.agent-turn');
    if (hintTurn && messages.contains(hintTurn)) {
      const hintRect = hintTurn.getBoundingClientRect();
      if (hintRect.height > 0 && hintRect.bottom > viewportTop + 1) {
        if (hintRect.top <= viewportTop + 1) {
          return pickAnchorFromTurn(hintTurn, hintRect, viewportTop);
        }
        const prev = hintTurn.previousElementSibling?.matches('.agent-turn')
          ? (hintTurn.previousElementSibling as HTMLElement)
          : null;
        if (prev) {
          const prevRect = prev.getBoundingClientRect();
          if (prevRect.height > 0 && prevRect.bottom <= viewportTop + 1) {
            return pickAnchorFromTurn(hintTurn, hintRect, viewportTop);
          }
        }
      } else {
        const next = hintTurn.nextElementSibling?.matches('.agent-turn')
          ? (hintTurn.nextElementSibling as HTMLElement)
          : null;
        if (next) {
          const nextRect = next.getBoundingClientRect();
          if (nextRect.height > 0 && nextRect.bottom > viewportTop + 1) {
            return pickAnchorFromTurn(next, nextRect, viewportTop);
          }
        }
      }
    }
  }
  const turnEls = messages.querySelectorAll<HTMLElement>('.agent-turn');
  let lo = 0;
  let hi = turnEls.length - 1;
  let found = -1;
  while (lo <= hi) {
    const mid = (lo + hi) >> 1;
    const rect = turnEls[mid]!.getBoundingClientRect();
    if (rect.bottom > viewportTop + 1) {
      found = mid;
      hi = mid - 1;
    } else {
      lo = mid + 1;
    }
  }
  for (let i = Math.max(0, found); i < turnEls.length && found >= 0; i += 1) {
    const turnEl = turnEls[i]!;
    const rect = turnEl.getBoundingClientRect();
    if (rect.height <= 0) continue;
    if (rect.bottom > viewportTop + 1) {
      return pickAnchorFromTurn(turnEl, rect, viewportTop);
    }
  }
  return null;
}

function captureSnapshot(
  viewport: HTMLElement | null,
  messages: HTMLElement | null,
  scope?: HistoryAnchorScope,
): AnchorSnapshot {
  const viewportRect = viewport?.getBoundingClientRect();
  const viewportTop = viewportRect?.top ?? 0;
  const oldScrollTop = viewport?.scrollTop ?? 0;
  let anchorEl: HTMLElement | null = null;
  if (messages) {
    anchorEl = scope?.turnId
      ? findTurnAnchor(messages, scope.turnId, viewportTop)
      : findConversationAnchor(messages, viewportTop);
  }
  const anchorDocTop =
    anchorEl && viewportRect ? docTopOf(anchorEl, viewportRect, oldScrollTop) : 0;
  return {
    kind: scope?.turnId ? 'turn' : 'conversation',
    anchorEl,
    anchorDocTop,
    oldScrollHeight: viewport?.scrollHeight ?? 0,
    oldScrollTop,
  };
}

function captureLiveAnchor(
  viewport: HTMLElement | null,
  messages: HTMLElement | null,
  hintEl?: HTMLElement | null,
): LiveAnchor | null {
  if (!viewport || !messages) return null;
  const viewportRect = viewport.getBoundingClientRect();
  const anchorEl = findConversationAnchor(messages, viewportRect.top, hintEl);
  if (!anchorEl) return null;
  return {
    el: anchorEl,
    docTop: docTopOf(anchorEl, viewportRect, viewport.scrollTop),
  };
}

/**
 * Coordinates pre-paint scroll anchoring for prepended history pages and settles subsequent
 * async layout growth above the viewport while native `overflow-anchor` is disabled.
 */
export function useHistoryAnchor({
  viewportRef,
  viewportElement,
  messagesRef,
  turns,
  isFollowing,
  stopFollowing,
  syncScrollMetrics,
}: {
  viewportRef: RefObject<HTMLDivElement | null>;
  viewportElement?: HTMLDivElement | null | undefined;
  messagesRef: RefObject<HTMLDivElement | null>;
  turns: readonly AgentTurnView[] | undefined;
  isFollowing: () => boolean;
  stopFollowing: () => void;
  syncScrollMetrics: () => void;
}) {
  const getViewport = useCallback(
    () => (viewportElement !== undefined ? viewportElement : viewportRef.current),
    [viewportElement, viewportRef],
  );
  const pendingRef = useRef<AnchorSnapshot | null>(null);
  const liveAnchorRef = useRef<LiveAnchor | null>(null);
  const lastScrollHeightRef = useRef(0);

  const applyAnchor = useCallback(
    (viewport: HTMLElement | null, snapshot: AnchorSnapshot) => {
      if (!viewport) return;
      if (isFollowing()) {
        viewport.scrollTop = viewport.scrollHeight;
        lastScrollHeightRef.current = viewport.scrollHeight;
        syncScrollMetrics();
        liveAnchorRef.current = null;
        return;
      }
      const viewportRect = viewport.getBoundingClientRect();
      const anchorRect = snapshot.anchorEl?.isConnected
        ? snapshot.anchorEl.getBoundingClientRect()
        : undefined;
      if (viewportRect.height > 0 && anchorRect && anchorRect.height > 0) {
        const newDocTop = anchorRect.top - viewportRect.top + viewport.scrollTop;
        const delta = newDocTop - snapshot.anchorDocTop;
        if (Math.abs(delta) > 0.5) {
          viewport.scrollTop += delta;
        }
      } else {
        const delta = viewport.scrollHeight - snapshot.oldScrollHeight;
        if (delta !== 0) {
          viewport.scrollTop += delta;
        }
      }
      lastScrollHeightRef.current = viewport.scrollHeight;
      syncScrollMetrics();
      liveAnchorRef.current = captureLiveAnchor(viewport, messagesRef.current);
    },
    [isFollowing, messagesRef, syncScrollMetrics],
  );

  useLayoutEffect(() => {
    const pending = pendingRef.current;
    if (!pending) return;
    pendingRef.current = null;
    applyAnchor(getViewport(), pending);
  }, [turns, applyAnchor, getViewport]);

  const clearLiveAnchor = useCallback(() => {
    liveAnchorRef.current = null;
  }, []);

  useEffect(() => {
    const viewport = getViewport();
    const messages = messagesRef.current;
    if (!viewport || !messages) return;

    lastScrollHeightRef.current = viewport.scrollHeight;
    let rafId: number | null = null;
    const scheduleCapture = () => {
      if (rafId !== null) return;
      rafId = requestAnimationFrame(() => {
        rafId = null;
        if (isFollowing()) {
          liveAnchorRef.current = null;
          return;
        }
        liveAnchorRef.current = captureLiveAnchor(viewport, messages, liveAnchorRef.current?.el);
      });
    };

    const compensateAnchor = () => {
      if (isFollowing() || pendingRef.current !== null) {
        if (isFollowing()) liveAnchorRef.current = null;
        lastScrollHeightRef.current = viewport.scrollHeight;
        return false;
      }
      const anchor = liveAnchorRef.current;
      if (!anchor || !anchor.el.isConnected) {
        liveAnchorRef.current = captureLiveAnchor(viewport, messages);
        lastScrollHeightRef.current = viewport.scrollHeight;
        return false;
      }
      const viewportRect = viewport.getBoundingClientRect();
      const rect = anchor.el.getBoundingClientRect();
      if (viewportRect.height <= 0 || rect.height <= 0) return false;
      const newDocTop = rect.top - viewportRect.top + viewport.scrollTop;
      const delta = newDocTop - anchor.docTop;
      if (Math.abs(delta) > 0.5) {
        if (messages.querySelector('.agent-user-message-clip[data-animating="true"]')) {
          liveAnchorRef.current = null;
          lastScrollHeightRef.current = viewport.scrollHeight;
          return false;
        }
        viewport.scrollTop += delta;
        anchor.docTop = newDocTop;
        lastScrollHeightRef.current = viewport.scrollHeight;
        syncScrollMetrics();
        return true;
      }
      lastScrollHeightRef.current = viewport.scrollHeight;
      return false;
    };

    const onScroll = () => {
      if (isFollowing()) {
        liveAnchorRef.current = null;
        lastScrollHeightRef.current = viewport.scrollHeight;
        return;
      }
      // If scrollHeight changed since the last frame before ResizeObserver fired, compensate
      // first so we never bake an uncompensated jump into the next live anchor.
      if (
        pendingRef.current === null &&
        Math.abs(viewport.scrollHeight - lastScrollHeightRef.current) > 0.5
      ) {
        if (compensateAnchor()) return;
      }
      lastScrollHeightRef.current = viewport.scrollHeight;
      if (!liveAnchorRef.current) {
        liveAnchorRef.current = captureLiveAnchor(viewport, messages);
      }
      scheduleCapture();
    };

    const handleFoldSettled = () => {
      liveAnchorRef.current = null;
      lastScrollHeightRef.current = viewport.scrollHeight;
      syncScrollMetrics();
    };

    liveAnchorRef.current = isFollowing() ? null : captureLiveAnchor(viewport, messages);
    viewport.addEventListener('scroll', onScroll, { passive: true });
    messages.addEventListener('aura-user-fold-settled', handleFoldSettled);

    const observer =
      typeof ResizeObserver === 'undefined'
        ? undefined
        : new ResizeObserver(() => {
            compensateAnchor();
          });
    observer?.observe(messages);

    return () => {
      if (rafId !== null) cancelAnimationFrame(rafId);
      viewport.removeEventListener('scroll', onScroll);
      messages.removeEventListener('aura-user-fold-settled', handleFoldSettled);
      observer?.disconnect();
    };
  }, [getViewport, messagesRef, isFollowing, syncScrollMetrics]);

  const anchored = useCallback(
    (
      load: (beforeCommit?: () => void) => Promise<boolean | undefined>,
      scope?: HistoryAnchorScope,
    ) =>
      async (): Promise<boolean | undefined> => {
        const viewport = getViewport();
        const messages = messagesRef.current;
        const fallbackSnapshot = captureSnapshot(viewport, messages, scope);
        let committed = false;
        if (
          viewport &&
          viewport.scrollHeight - viewport.clientHeight - viewport.scrollTop > FOLLOW_SLACK
        ) {
          stopFollowing();
        }
        const beforeCommit = () => {
          committed = true;
          if (pendingRef.current === null) {
            pendingRef.current = captureSnapshot(getViewport(), messagesRef.current, scope);
          }
        };
        const moved = await load(beforeCommit);
        if (!committed && moved) {
          await new Promise<void>((resolve) => {
            requestAnimationFrame(() => resolve());
          });
          applyAnchor(getViewport(), fallbackSnapshot);
        }
        return moved;
      },
    [getViewport, messagesRef, stopFollowing, applyAnchor],
  );

  return { anchored, clearLiveAnchor };
}
