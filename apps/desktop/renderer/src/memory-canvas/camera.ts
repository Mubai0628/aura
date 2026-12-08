/** World units map to screen pixels as `screen = world * zoom + offset`. */
export interface Camera {
  readonly x: number;
  readonly y: number;
  readonly zoom: number;
}

export interface Size {
  readonly width: number;
  readonly height: number;
}

export const MIN_ZOOM = 0.02;
export const MAX_ZOOM = 5;

/** About how far apart Core's layout puts neighbouring circles, in world units. */
export const SPACING = 110;

/** On-screen size of one pixel block in CSS pixels. Fixed at every zoom. */
export const BLOCK = 2;

/** The view on whole blocks: dragging it then moves the picture without redrawing its shapes. */
export const onBlocks = ({ x, y, zoom }: Camera): Camera => ({
  x: Math.round(x / BLOCK) * BLOCK,
  y: Math.round(y / BLOCK) * BLOCK,
  zoom,
});

/**
 * Automatic lines appear tier by tier as the view zooms in. Tier 1 keeps each node's
 * two strongest lines, tier 2 four, tier 3 eight; tier 4 is the rest. Explicit lines always show.
 */
export const TIER_ZOOM: readonly [number, number, number] = [0.18, 0.45, 1.1];

export function visibleTier(zoom: number): 1 | 2 | 3 | 4 {
  if (zoom < TIER_ZOOM[0]) return 1;
  if (zoom < TIER_ZOOM[1]) return 2;
  if (zoom < TIER_ZOOM[2]) return 3;
  return 4;
}

/** A memory brought into view is shown at least this close. */
export const FOCUS_ZOOM = 0.9;

export function clampZoom(zoom: number): number {
  return Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, zoom));
}

export function toScreen(camera: Camera, x: number, y: number): { x: number; y: number } {
  return { x: x * camera.zoom + camera.x, y: y * camera.zoom + camera.y };
}

export function toWorld(camera: Camera, x: number, y: number): { x: number; y: number } {
  return { x: (x - camera.x) / camera.zoom, y: (y - camera.y) / camera.zoom };
}

export function zoomAbout(
  camera: Camera,
  factor: number,
  anchor: { x: number; y: number },
): Camera {
  const zoom = clampZoom(camera.zoom * factor);
  const world = toWorld(camera, anchor.x, anchor.y);
  return { zoom, x: anchor.x - world.x * zoom, y: anchor.y - world.y * zoom };
}

export function centerOn(camera: Camera, size: Size, x: number, y: number): Camera {
  return { ...camera, x: size.width / 2 - x * camera.zoom, y: size.height / 2 - y * camera.zoom };
}

export interface Insets {
  readonly left: number;
  readonly right: number;
  readonly top: number;
  readonly bottom: number;
}

/**
 * Fits every circle's middle inside the window less `insets`, which leave room for the circles
 * themselves, their names and the cards over the canvas. When even the smallest zoom cannot hold
 * them, `clipped` says so instead of claiming everything is in view.
 */
export function fitPoints(
  points: Iterable<{ readonly x: number; readonly y: number }>,
  size: Size,
  insets: Insets,
): { camera: Camera; clipped: boolean } | undefined {
  let left = Infinity;
  let top = Infinity;
  let right = -Infinity;
  let bottom = -Infinity;
  for (const point of points) {
    left = Math.min(left, point.x);
    top = Math.min(top, point.y);
    right = Math.max(right, point.x);
    bottom = Math.max(bottom, point.y);
  }
  if (!Number.isFinite(left) || size.width <= 0 || size.height <= 0) return undefined;
  const room = {
    width: Math.max(80, size.width - insets.left - insets.right),
    height: Math.max(80, size.height - insets.top - insets.bottom),
  };
  const wanted = Math.min(
    room.width / Math.max(1, right - left),
    room.height / Math.max(1, bottom - top),
    1.5,
  );
  const zoom = clampZoom(wanted);
  return {
    camera: {
      zoom,
      x: insets.left + room.width / 2 - ((left + right) / 2) * zoom,
      y: insets.top + room.height / 2 - ((top + bottom) / 2) * zoom,
    },
    clipped: wanted < MIN_ZOOM,
  };
}
