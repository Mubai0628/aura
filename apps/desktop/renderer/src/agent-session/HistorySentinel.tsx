import type { RefObject } from 'react';
import { useEffect, useRef, useState } from 'react';

/** How far above the sentinel still counts as "the reader is arriving". */
const HISTORY_MARGIN = '1600px';

/** The result of one page request.
 *
 *  - `true` — the history really moved, so there may be a next page.
 *  - `false` — the request ran and brought nothing: it failed, or the source
 *    answered with what was already on screen. Automatic attempts stop here.
 *  - `undefined` — nothing was requested (a read is already in flight, or the
 *    cursor disappeared). The sentinel stays armed instead of reporting an
 *    error the reader did not cause. */
export type HistoryPageLoad = () => Promise<boolean | undefined>;

/** Automatic paging for earlier history.
 *
 *  The sentinel sits where the older content will appear. When the viewport
 *  comes near it, that page is read without the reader pressing anything, and
 *  the caller keeps the scroll position stable while the page lands. Normal
 *  reading never needs a button: only a request that brought nothing stops the
 *  automatic attempts and offers a retry, so a failing source cannot loop. */
export function HistorySentinel({
  cursor,
  label,
  onLoad,
  root,
  direction = 'older',
}: {
  /** Identity of the page that would be read now. A different value means the
   *  last page really arrived. */
  cursor: string;
  /** What the content is, for the retry affordance and for tests. */
  label: string;
  onLoad: HistoryPageLoad;
  /** The scrolling element the sentinel is measured against. */
  root: RefObject<HTMLDivElement | null>;
  /** Whether scrolling toward this sentinel moves up into older history or down into newer cache. */
  direction?: 'older' | 'newer';
}) {
  const element = useRef<HTMLDivElement | null>(null);
  const load = useRef(onLoad);
  const cursorNow = useRef(cursor);
  const attempt = useRef<() => void>(() => undefined);
  // The page that brought nothing, so the retry belongs to this cursor and a
  // real page clears the marker without an extra render pass.
  const [stalledAt, setStalledAt] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const busy = useRef(false);
  const aliveRef = useRef(true);
  const isIntersectingRef = useRef(false);
  const lastLoadedCursorRef = useRef<string | null>(null);
  const stalledAtRef = useRef<string | null>(null);
  // A load is only allowed once per approach: the sentinel consumes the
  // intersection signal and waits until the reader leaves and comes back (or
  // explicitly scrolls up again after the cursor moves), so a page that lands
  // without moving the sentinel cannot chain-load the whole session behind the
  // reader's back.
  const armed = useRef(true);
  const stalled = stalledAt === cursor;

  useEffect(() => {
    load.current = onLoad;
  }, [onLoad]);

  useEffect(() => {
    // The cursor a page request belongs to. A new cursor makes any older stall
    // marker stale by comparison (`stalled` is a match, not a flag), so a page
    // that really arrived clears the retry affordance on its own.
    cursorNow.current = cursor;
    if (stalledAtRef.current && stalledAtRef.current !== cursor) {
      stalledAtRef.current = null;
    }
  }, [cursor]);

  useEffect(() => {
    aliveRef.current = true;
    const target = element.current;
    if (!target) return;
    const run = async (): Promise<void> => {
      if (busy.current) return;
      busy.current = true;
      armed.current = false;
      setLoading(true);
      // The page this attempt belongs to, so a stall is reported against the
      // cursor that failed and not against a page that arrived meanwhile.
      const requested = cursorNow.current;
      let moved: boolean | undefined;
      try {
        moved = await load.current();
      } catch {
        moved = false;
      } finally {
        busy.current = false;
        if (aliveRef.current) setLoading(false);
      }
      if (moved === false) {
        stalledAtRef.current = requested;
        if (aliveRef.current) setStalledAt(requested);
      } else if (moved === true) {
        lastLoadedCursorRef.current = requested;
      } else if (moved === undefined) {
        armed.current = true;
      }
    };
    attempt.current = () => void run();
    if (typeof IntersectionObserver !== 'function') {
      // Without the observer there is no viewport information at all: ask once
      // for the next page so earlier history is still reachable.
      void run();
      return () => {
        aliveRef.current = false;
      };
    }
    const rootElement = root.current ?? null;
    let lastScrollTop = rootElement?.scrollTop ?? 0;
    const mayRetryOnScroll = () =>
      isIntersectingRef.current &&
      !busy.current &&
      cursorNow.current !== stalledAtRef.current &&
      cursorNow.current !== lastLoadedCursorRef.current;
    const onScroll = () => {
      if (!rootElement) return;
      const top = rootElement.scrollTop;
      const movedToward = direction === 'newer' ? top > lastScrollTop + 2 : top < lastScrollTop - 2;
      lastScrollTop = top;
      if (movedToward && mayRetryOnScroll()) {
        void run();
      }
    };
    const onWheel = (event: WheelEvent) => {
      if (!rootElement) return;
      const atEdge =
        direction === 'newer'
          ? event.deltaY > 0 &&
            rootElement.scrollHeight - rootElement.clientHeight - rootElement.scrollTop <= 2
          : event.deltaY < 0 && rootElement.scrollTop <= 2;
      if (atEdge && mayRetryOnScroll()) {
        void run();
      }
    };
    rootElement?.addEventListener('scroll', onScroll, { passive: true });
    rootElement?.addEventListener('wheel', onWheel, { passive: true });
    const observer = new IntersectionObserver(
      (entries) => {
        const entry = entries.at(-1);
        if (!entry) return;
        isIntersectingRef.current = entry.isIntersecting;
        if (!entry.isIntersecting) {
          // The reader moved away from the sentinel: the next approach may ask
          // for the following page.
          armed.current = true;
          return;
        }
        if (armed.current) void run();
      },
      { root: rootElement, rootMargin: HISTORY_MARGIN },
    );
    observer.observe(target);
    return () => {
      aliveRef.current = false;
      rootElement?.removeEventListener('scroll', onScroll);
      rootElement?.removeEventListener('wheel', onWheel);
      observer.disconnect();
    };
  }, [root, direction]);

  return (
    <div className="agent-history-sentinel" ref={element} data-history-cursor={cursor}>
      {loading && !stalled ? (
        <span className="agent-history-loading" role="status">
          正在加载{label}…
        </span>
      ) : null}
      {stalled ? (
        <p role="status">
          {direction === 'newer' ? '更新的消息暂时无法加载。' : '更早的消息暂时无法加载。'}
          <button
            type="button"
            onClick={() => {
              stalledAtRef.current = null;
              lastLoadedCursorRef.current = null;
              setStalledAt(null);
              armed.current = true;
              attempt.current();
            }}
          >
            重试加载{label}
          </button>
        </p>
      ) : null}
    </div>
  );
}
