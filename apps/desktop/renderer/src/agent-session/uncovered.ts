import { useLayoutEffect, useRef, type RefObject } from 'react';
import { still } from '../motion/still';

const HOW = { duration: 320, easing: 'cubic-bezier(0.2, 0.9, 0.25, 1)' };

/**
 * A card whose middle opens, closes or changes with `open`. It has its new height at once; its
 * first and last parts then travel there, and what opened is uncovered between them. Call the
 * returned function right before the change.
 */
export function useUncovered(card: RefObject<HTMLElement | null>, open: unknown) {
  const before = useRef<{ top: number; bottom: number } | undefined>(undefined);
  useLayoutEffect(() => {
    const was = before.current;
    before.current = undefined;
    const element = card.current;
    if (!was || !element || still()) return;
    const now = element.getBoundingClientRect();
    const up = was.top - now.top;
    const down = now.bottom - was.bottom;
    if (up === 0 && down === 0) return;
    const move = (part: Element | null, by: number) =>
      by && part?.animate([{ transform: `translateY(${by}px)` }, { transform: 'none' }], HOW);
    move(element.firstElementChild, up);
    move(element.lastElementChild, -down);
    if (up > 0 || down > 0)
      element.animate(
        [
          { clipPath: `inset(${Math.max(0, up)}px -8px ${Math.max(0, down) - 8}px -8px)` },
          { clipPath: 'inset(0 -8px -8px -8px)' },
        ],
        HOW,
      );
  }, [card, open]);
  return () => {
    const box = card.current?.getBoundingClientRect();
    before.current = box && { top: box.top, bottom: box.bottom };
  };
}
