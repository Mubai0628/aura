import type { Box } from './model-submenu-placement';

export interface Point {
  x: number;
  y: number;
}

/** How long a pointer resting on a sibling row inside the aim cone waits before switching. */
export const SUBMENU_DWELL_MS = 260;

const VERTICAL_CORRIDOR_PADDING = 10;
const REVERSAL_TOLERANCE_PX = 4;

function cross(o: Point, a: Point, b: Point): number {
  return (a.x - o.x) * (b.y - o.y) - (a.y - o.y) * (b.x - o.x);
}

/** Inclusive 2D point-in-triangle check; returns `false` for degenerate triangles. */
export function pointInTriangle(p: Point, a: Point, b: Point, c: Point): boolean {
  const area = cross(a, b, c);
  if (Math.abs(area) < 1e-6) return false;
  const d1 = cross(p, a, b);
  const d2 = cross(p, b, c);
  const d3 = cross(p, c, a);
  const hasNeg = d1 < -1e-6 || d2 < -1e-6 || d3 < -1e-6;
  const hasPos = d1 > 1e-6 || d2 > 1e-6 || d3 > 1e-6;
  return !(hasNeg && hasPos);
}

/**
 * Triangle from `origin` to the near top and bottom corners of the opened submenu.
 * Because `origin` is unpadded horizontally, straight vertical pointer motion stays
 * outside the cone while diagonal travel toward any part of the submenu stays inside.
 */
export function submenuAimTriangle(
  origin: Point,
  submenu: Box,
  side: 'left' | 'right',
  verticalPadding = VERTICAL_CORRIDOR_PADDING,
): [Point, Point, Point] {
  const edgeX = side === 'left' ? submenu.right : submenu.left;
  return [
    origin,
    { x: edgeX, y: submenu.top - verticalPadding },
    { x: edgeX, y: submenu.bottom + verticalPadding },
  ];
}

/**
 * Returns `true` when moving from `anchor` toward `curr` stays inside the safe aim cone
 * for a cascading submenu rendered on `side`, without reversing away from the submenu.
 */
export function isAimingAtSubmenu(
  anchor: Point,
  prev: Point | undefined,
  curr: Point,
  submenu: Box,
  side: 'left' | 'right',
): boolean {
  if (submenu.right - submenu.left <= 0 || submenu.bottom - submenu.top <= 0) {
    return false;
  }
  const referenceX = prev?.x ?? anchor.x;
  if (side === 'left') {
    if (curr.x > referenceX + REVERSAL_TOLERANCE_PX) return false;
    if (curr.x >= anchor.x) return false;
  } else {
    if (curr.x < referenceX - REVERSAL_TOLERANCE_PX) return false;
    if (curr.x <= anchor.x) return false;
  }
  const [a, b, c] = submenuAimTriangle(anchor, submenu, side);
  return pointInTriangle(curr, a, b, c);
}
