import type { RefObject } from 'react';
import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { endGlide } from './end-glide';

/** How close to the bottom still counts as following the conversation. */
const FOLLOW_SLACK = 90;
/** Content further below the window than this offers the way back to the latest message. */
const AWAY_SLACK = 24;

/** Whether the conversation is taller than its window, so some of it can be below. */
function overflows(viewport: HTMLElement) {
  return viewport.scrollHeight - viewport.clientHeight > AWAY_SLACK;
}

/**
 * Keeps the conversation at its last message while the reader follows it.
 *
 * Every switch to a conversation opens it at its last message. Positions
 * used to be restored per Core runtime, which every conversation shares, so a switch kept the old
 * position; at the top, the "earlier messages" sentinel then loaded page after page up to the
 * first message.
 */
export function useConversationScroll(
  viewportRef: RefObject<HTMLDivElement | null>,
  session: string,
  runtime: string | undefined,
  contentVersion: string,
) {
  const following = useRef(true);
  const lastTop = useRef(0);
  const [end] = useState(endGlide);
  const shown = useRef<string | undefined>(undefined);
  const previousContent = useRef(contentVersion);
  const [hasNew, setHasNew] = useState(false);
  const [away, setAway] = useState(false);
  useLayoutEffect(() => {
    const viewport = viewportRef.current;
    if (!viewport || !runtime) return;
    const key = `${session}:${runtime}`;
    // A conversation that fits its window is read at its end, whatever the reader did before.
    if (shown.current !== key) end.forget();
    if (shown.current !== key || !overflows(viewport)) {
      shown.current = key;
      following.current = true;
      setHasNew(false);
    }
    if (following.current) setAway(false);
    end.resized(viewport, () => following.current);
  }, [viewportRef, session, runtime, contentVersion, end]);
  useEffect(() => {
    if (previousContent.current !== contentVersion && !following.current) setHasNew(true);
    previousContent.current = contentVersion;
  }, [contentVersion]);
  useEffect(() => {
    const viewport = viewportRef.current;
    if (!viewport || !runtime) return;
    lastTop.current = viewport.scrollTop;
    let lastBelow = viewport.scrollHeight - viewport.clientHeight - lastTop.current;
    const save = () => {
      const below = viewport.scrollHeight - viewport.scrollTop - viewport.clientHeight;
      // A native anchor adjustment above the reader moves scrollTop by the
      // same amount as the content height. It isn't a return to the end.
      const down = viewport.scrollTop > lastTop.current && (below <= 1 || below < lastBelow - 1);
      const up = viewport.scrollTop < lastTop.current - 1 && below > lastBelow + 1;
      lastBelow = below;
      lastTop.current = viewport.scrollTop;
      if (following.current && end.put(viewport)) return;
      // A scroll bar drag or keyboard navigation has no preceding wheel event.
      // Yield the pending frame when the reader moves against the glide.
      if (end.gliding()) {
        if (following.current && !up) return;
        following.current = false;
        setAway(below > AWAY_SLACK);
        return;
      }
      // Near the end, a reader who turned the wheel up follows again only by moving back toward
      // it: the first frames of a smooth scroll up are still within the slack.
      following.current = below < FOLLOW_SLACK && (following.current || down);
      if (following.current) setHasNew(false);
      setAway(below > AWAY_SLACK);
    };
    // Turning the wheel up leaves the end at once; output arriving in the same frames would
    // otherwise pull the reader back to it.
    const leave = (event: WheelEvent) => {
      if (event.deltaY < 0 && overflows(viewport)) following.current = false;
    };
    viewport.addEventListener('scroll', save, { passive: true });
    viewport.addEventListener('wheel', leave, { passive: true });
    // Content that grows after it is shown (tool rows, code, images) keeps a follower at the end;
    // a window grown to hold the whole conversation leaves nothing below.
    const resized =
      typeof ResizeObserver === 'undefined'
        ? undefined
        : new ResizeObserver(() => {
            if (!overflows(viewport)) {
              following.current = true;
              setHasNew(false);
            }
            if (following.current) setAway(false);
            end.resized(viewport, () => following.current);
          });
    resized?.observe(viewport);
    for (const child of viewport.children) resized?.observe(child);
    return () => {
      viewport.removeEventListener('scroll', save);
      viewport.removeEventListener('wheel', leave);
      resized?.disconnect();
    };
  }, [viewportRef, session, runtime, contentVersion, end]);
  return {
    stopFollowing: () => {
      const viewport = viewportRef.current;
      if (viewport && overflows(viewport)) following.current = false;
    },
    hasNew,
    /** Some of the conversation is below the window. */
    away,
    follow: () => {
      following.current = true;
      setHasNew(false);
      setAway(false);
      if (viewportRef.current) viewportRef.current.scrollTop = viewportRef.current.scrollHeight;
    },
  };
}
