import { useLayoutEffect, useRef, type RefObject } from 'react';
import { still } from './motion/still';

/** Parts that keep to the conversation's left edge, its middle and its right edge. */
const PARTS = {
  start: '.conversation-header > :first-child',
  middle:
    '.conversation-column, .runtime-notice, .conversation-dock-inner, .new-session-body > *, .agent-follow-dock',
  end: '.conversation-header-actions',
} as const;

const MOTION = { duration: 380, easing: 'cubic-bezier(.2, .9, .25, 1)' } as const;
/** Across the whole conversation the same start would look like a jump. */
const FAR = { duration: 460, easing: 'cubic-bezier(.35, .6, .2, 1)' } as const;

/** The line between a pane and what stands beside it. */
export const DIVIDER_WIDTH = 8;

/** How far `element` still stands from its place while a pane slides. */
export const slidBy = (element: Element): number => {
  const { transform } = getComputedStyle(element);
  return transform && transform !== 'none' ? new DOMMatrix(transform).m41 : 0;
};

export interface Pane {
  /** Out of sight, in a column of its own, or over everything beside it. */
  readonly place: 'closed' | 'beside' | 'over';
  /** Its width in its column. */
  readonly width: number;
  /** The conversation leaves it its column, even while it lies over everything. */
  readonly column: boolean;
  /** The line keeps its column, as it does while a drag has closed the pane. */
  readonly divider: boolean;
}

/** How far the pane's inner edge stands from its side of the window; closed, its line is out too. */
const edgeOf = ({ place, width }: Pane, room: number) =>
  place === 'closed' ? -DIVIDER_WIDTH : place === 'over' ? room : width;
const lineOf = (pane: Pane, room: number) =>
  pane.place === 'closed' && pane.divider ? 0 : edgeOf(pane, room);

/** Sends the pane, its line and the conversation from where they were to where they now are. */
function travelTo(
  area: HTMLElement,
  side: 'left' | 'right',
  before: Pane,
  pane: Pane,
  moving: RefObject<Animation[]>,
): void {
  const slot = area.querySelector<HTMLElement>(`:scope > .${side}-pane-slot`);
  const line = area.querySelector<HTMLElement>(`:scope > .${side}-panel-resizer`);
  if (!slot || !line || typeof slot.animate !== 'function' || still()) return;
  const outwards = side === 'left' ? 1 : -1;
  const room = area.clientWidth;
  const taken = ({ column, width }: Pane) => (column ? width + DIVIDER_WIDTH : 0);
  const edge = taken(pane) - taken(before);
  // How far each part stands from where it was: an opening left pane pushes the left edge right,
  // the middle by half of that and the right edge not at all.
  const shift =
    side === 'left'
      ? { start: -edge, middle: -edge / 2, end: 0 }
      : { start: 0, middle: edge / 2, end: edge };
  // A part still on its way goes on from where it is.
  const parts = (['start', 'middle', 'end'] as const).flatMap((part) =>
    [...area.querySelectorAll(PARTS[part])].map(
      (element) => [element, shift[part] + slidBy(element)] as const,
    ),
  );
  for (const animation of moving.current) animation.cancel();
  const rest = () => {
    delete slot.dataset.leaving;
    delete slot.dataset.sliding;
    delete line.dataset.leaving;
    delete area.dataset.paneMoving;
    slot.style.boxShadow = '';
  };
  rest();
  const travel = (element: Element, from: number, to = 0) =>
    element.animate(
      [{ transform: `translateX(${from}px)` }, { transform: `translateX(${to}px)` }],
      before.place === 'over' || pane.place === 'over' ? FAR : MOTION,
    );
  const [from, to] = [edgeOf(before, room), edgeOf(pane, room)];
  area.dataset.paneMoving = '';
  let slide: Animation;
  if (pane.place === 'closed') {
    // Its column is gone already; until it is out of sight it lies over the conversation.
    area.style.setProperty('--leaving-width', `${from}px`);
    slot.dataset.leaving = '';
    slide = travel(slot, 0, outwards * (to - from));
  } else {
    slot.dataset.sliding = '';
    slide = travel(slot, outwards * (from - to));
    // Coming back from over everything, it is followed by its own colour.
    if (before.place === 'over')
      slot.style.boxShadow = Array.from(
        { length: Math.ceil(room / pane.width) },
        (_, k) => `${-outwards * (k + 1) * pane.width}px 0 var(--pane)`,
      ).join();
  }
  moving.current = [slide];
  // Where the line is laid out now; one whose column is gone leaves from where it was.
  const gone = pane.place === 'closed' && !pane.divider;
  const laid = gone ? lineOf(before, room) : pane.place === 'closed' ? 0 : pane.width;
  if (gone ? before.place === 'beside' : pane.place === 'closed' || pane.column) {
    if (gone) line.dataset.leaving = '';
    moving.current.push(
      travel(
        line,
        outwards * (lineOf(before, room) - laid),
        outwards * (lineOf(pane, room) - laid),
      ),
    );
  }
  for (const [element, by] of parts) if (by) moving.current.push(travel(element, by));
  slide.onfinish = () => {
    if (moving.current[0] === slide) rest();
  };
}

/**
 * Slides a side pane in and out, over the conversation and back. The window is laid out once, at
 * the moment the pane changes its place; the pane, its line and the conversation then travel as
 * finished pictures from where they were, so no frame waits for text to wrap again. The line
 * always travels with the pane's inner edge.
 */
export function usePaneSlide(
  container: RefObject<HTMLElement | null>,
  side: 'left' | 'right',
  pane: Pane,
  animate = true,
): void {
  const was = useRef(pane);
  const moving = useRef<Animation[]>([]);
  useLayoutEffect(() => {
    const before = was.current;
    was.current = pane.place === 'closed' ? { ...pane, width: before.width } : pane;
    if (!animate || document.documentElement.dataset.vt !== undefined) return;
    const area = container.current;
    if (area && before.place !== pane.place) travelTo(area, side, before, pane, moving);
  });
}
