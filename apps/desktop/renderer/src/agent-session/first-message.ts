import { useCallback, useLayoutEffect, useRef } from 'react';
import { still } from '../motion/still';
import {
  markFlightPlayed,
  measureComposerOrigin,
  WAY_MS,
  type MessageFlight,
  type SendOrigin,
} from './message-flight';

/**
 * The first message of a conversation leaves the box it was typed in and settles where the
 * conversation shows it. Its place is laid out at once as the conversation lays it out; the words
 * then travel there, sideways and upwards on their own curves, so they go in an arc.
 */
export function useFirstMessage(sent: boolean, flight?: MessageFlight) {
  const composer = useRef<HTMLDivElement>(null);
  const place = useRef<HTMLDivElement>(null);
  const typed = useRef<SendOrigin | undefined>(undefined);
  const flightDone = useRef<Promise<void>>(Promise.resolve());
  /** Remembers where the outgoing message content stands, right before it is sent. */
  const remember = useCallback(() => {
    const measured = measureComposerOrigin(
      composer.current,
      composer.current?.querySelector('textarea'),
    );
    if (measured) typed.current = measured;
  }, []);
  useLayoutEffect(() => {
    const column = place.current;
    if (!sent || !column || !composer.current) return;
    if (flight) markFlightPlayed(flight.id);
    // Reserve room for the dock and scroll long outgoing text to its end before measuring landing.
    const dock = Math.ceil(composer.current.getBoundingClientRect().height) + 14;
    column.style.setProperty('--conversation-dock-clearance', `${dock}px`);
    column.scrollTop = column.scrollHeight;
    const bubble = column.querySelector<HTMLElement>('.agent-sending');
    const from = flight?.from ?? typed.current;
    if (still() || !bubble || !from) {
      flightDone.current = Promise.resolve();
      return;
    }
    const originBox = flight?.composerBox ?? composer.current.getBoundingClientRect();
    const bubbleBox = bubble.getBoundingClientRect();
    const words = (
      bubble.querySelector('.message-attachments') ??
      bubble.querySelector('.agent-message-text') ??
      bubble.querySelector('.message-references-line') ??
      bubble.querySelector('.chosen-skills-line') ??
      bubble.querySelector('.agent-user-message-inner') ??
      bubble
    ).getBoundingClientRect();
    const fromBlock = Boolean(from.fromBlock || bubble.querySelector('.message-attachments'));
    const isCollapsed = bubble.dataset.collapsed === 'true';
    const startX =
      isCollapsed && !fromBlock && flight?.composerBox
        ? flight.composerBox.left + (words.left - bubbleBox.left)
        : from.x;
    // Clamp scrolled non-collapsed text to the top of the visible textarea so it never launches
    // from far offscreen above the composer.
    const startY = fromBlock
      ? from.y
      : isCollapsed
        ? originBox.top + 8
        : from.y < originBox.top
          ? originBox.top + 3
          : from.y;
    const animations: Animation[] = [];
    const travel = (part: HTMLElement | null, by: string, easing: string) => {
      if (!part || typeof part.animate !== 'function') return;
      const animation = part.animate([{ transform: by }, { transform: 'translate3d(0, 0, 0)' }], {
        duration: WAY_MS,
        easing,
        fill: 'both',
      });
      if (animation) animations.push(animation);
    };
    travel(
      bubble.parentElement,
      `translate3d(0, ${startY - words.top}px, 0)`,
      'cubic-bezier(0.44, 0.06, 0.18, 1)',
    );
    travel(
      bubble,
      `translate3d(${startX - words.left}px, 0, 0)`,
      'cubic-bezier(0.38, 0.12, 0.2, 1)',
    );
    // Await WAAPI completion instead of a wall-clock timeout measured before first paint, so
    // heavy Markdown layout never cuts off the final frames of the arc.
    const finishedPromises = animations
      .map((animation) => animation.finished)
      .filter((promise): promise is Promise<Animation> => Boolean(promise))
      .map((promise) =>
        promise.then(
          () => undefined,
          () => undefined,
        ),
      );
    let safetyTimer: ReturnType<typeof setTimeout> | undefined;
    if (finishedPromises.length > 0) {
      const done = Promise.all(finishedPromises).then(() => {
        if (safetyTimer !== undefined) clearTimeout(safetyTimer);
      });
      const safety = new Promise<void>((resolve) => {
        safetyTimer = setTimeout(resolve, WAY_MS + 160);
      });
      flightDone.current = Promise.race([done, safety]);
    } else {
      flightDone.current = new Promise<void>((resolve) => {
        safetyTimer = setTimeout(resolve, WAY_MS);
      });
    }
    return () => {
      if (safetyTimer !== undefined) clearTimeout(safetyTimer);
      for (const animation of animations) {
        animation.cancel();
      }
    };
  }, [sent, flight]);
  /** Resolves once the message is in its place. */
  const arrived = useCallback(async () => {
    await flightDone.current;
  }, []);
  return { composer, place, remember, arrived };
}
