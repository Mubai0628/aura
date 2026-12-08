import { useCallback, useLayoutEffect, useRef } from 'react';
import { still } from '../motion/still';

/** How long the first message travels from the composer to its place. */
const WAY_MS = 680;

/**
 * The first message of a conversation leaves the box it was typed in and settles where the
 * conversation shows it. Its place is laid out at once as the conversation lays it out; the words
 * then travel there, sideways and upwards on their own curves, so they go in an arc.
 */
export function useFirstMessage(sent: boolean) {
  const composer = useRef<HTMLDivElement>(null);
  const place = useRef<HTMLDivElement>(null);
  const typed = useRef<{ x: number; y: number } | undefined>(undefined);
  const arrives = useRef(0);
  /** Remembers where the words stand, right before they are sent. */
  const remember = useCallback(() => {
    const field = composer.current?.querySelector('textarea');
    if (!field) return;
    const box = field.getBoundingClientRect();
    const style = getComputedStyle(field);
    typed.current = {
      x: box.left + parseFloat(style.paddingLeft),
      y: box.top + parseFloat(style.paddingTop) - field.scrollTop,
    };
  }, []);
  useLayoutEffect(() => {
    const column = place.current;
    if (!sent || !column || !composer.current) return;
    // The room the conversation leaves for its dock, and a long message shown at its end.
    const dock = Math.ceil(composer.current.getBoundingClientRect().height) + 14;
    column.style.setProperty('--conversation-dock-clearance', `${dock}px`);
    column.scrollTop = column.scrollHeight;
    const bubble = column.querySelector<HTMLElement>('.agent-sending');
    const from = typed.current;
    if (still() || !bubble || !from) return;
    const words = (bubble.querySelector('.agent-message-text') ?? bubble).getBoundingClientRect();
    const travel = (part: HTMLElement | null, by: string, easing: string) =>
      part?.animate([{ transform: by }, { transform: 'none' }], {
        duration: WAY_MS,
        easing,
        fill: 'backwards',
      });
    travel(
      bubble.parentElement,
      `translateY(${from.y - words.top}px)`,
      'cubic-bezier(0.5, 0.05, 0.15, 1)',
    );
    travel(bubble, `translateX(${from.x - words.left}px)`, 'cubic-bezier(0.25, 0.6, 0.2, 1)');
    arrives.current = performance.now() + WAY_MS;
  }, [sent]);
  /** Resolves once the message is in its place. */
  const arrived = useCallback(async () => {
    const left = arrives.current - performance.now();
    if (left > 0) await new Promise((resolve) => setTimeout(resolve, left));
  }, []);
  return { composer, place, remember, arrived };
}
