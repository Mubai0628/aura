import { BLOCK, SPACING } from './camera';
import type { Palette, Tones } from './palette';
import { halfWidth, type Stamp } from './raster';
import type { SceneNode } from './scene';

/** The radius that goes with a rank, in CSS pixels, before it is put on blocks. */
export const ballSize = (rank: number, zoom: number) =>
  Math.min(17, SPACING * zoom * 0.155) * (0.68 + 0.82 * rank);

/**
 * A ball's radius in blocks. It follows how well linked the memory is next to the others and how
 * much room the zoom leaves between them, so balls can be seen at any zoom and never fill the
 * window. Drawing and hit tests share it.
 */
export function ballRadius(node: SceneNode, zoom: number): number {
  const apart = SPACING * zoom;
  const radius = Math.round(ballSize(node.rank, zoom) / BLOCK);
  // From afar a memory is a dot, so that the groups and lines still show between them.
  const least = apart < 9 ? 0 : apart < 18 ? 1 : 2;
  return Math.max(node.node.id.kind === 'workspace' ? least + 4 : least, radius);
}

export interface BallLook {
  /** Hollow when left out. */
  readonly tones?: Tones | undefined;
  readonly ring: number;
  /** A second ring inside the first: a project's is wide apart, a conflict's is close. */
  readonly orbit?: number | undefined;
  readonly inner?: number | undefined;
  /** The middle mark of a memory that is always brought along. */
  readonly core?: number | undefined;
}

export function ballLook(node: SceneNode, palette: Palette, dimmed: boolean): BallLook {
  if (dimmed) return { ring: palette.dim };
  const { id, offline, pending, status, standing } = node.node;
  if (id.kind === 'workspace')
    return offline
      ? { ring: palette.ring, orbit: palette.ring }
      : { ring: palette.ring, orbit: palette.ring, tones: palette.workspace };
  const ring = node.node.dimmed ? palette.automatic[2] : palette.ring;
  const core = standing ? ring : undefined;
  if (status === 'superseded' || status === 'archived') return { ring, core };
  const tones = pending ? palette.pending : id.kind === 'global' ? palette.global : palette.project;
  return { ring, core, tones, inner: status === 'conflicted' ? palette.conflict : undefined };
}

const stamps = new Map<string, Stamp>();

/** The ball's picture; the same one is drawn once and kept. */
export function ballStamp(radius: number, look: BallLook, background: number): Stamp {
  const { tones, ring, orbit, inner, core } = look;
  const key = [
    radius,
    background,
    ring,
    orbit,
    inner,
    core,
    tones?.face,
    tones?.light,
    tones?.shade,
  ].join();
  let stamp = stamps.get(key);
  if (!stamp) {
    if (stamps.size > 600) stamps.clear();
    stamps.set(key, (stamp = drawBall(radius, look, background)));
  }
  return stamp;
}

function drawBall(radius: number, look: BallLook, background: number): Stamp {
  const size = 2 * radius + 1;
  const data = new Uint32Array(size * size);
  const within = (r: number, dx: number, dy: number) =>
    r >= 0 && Math.abs(dy) <= r && Math.abs(dx) <= halfWidth(r, dy);
  // A project is a ball inside a ring, with a block of paper between them.
  const body = look.orbit === undefined ? radius : radius - 2;
  for (let dy = -radius; dy <= radius; dy++) {
    for (let dx = -radius; dx <= radius; dx++) {
      if (!within(radius, dx, dy)) continue;
      let color: number;
      if (!within(radius - 1, dx, dy)) color = look.orbit ?? look.ring;
      else if (!within(body, dx, dy)) color = background;
      else if (!within(body - 1, dx, dy)) color = look.ring;
      else if (look.inner !== undefined && body >= 4 && !within(body - 2, dx, dy))
        color = look.inner;
      else color = look.tones ? shaded(look.tones, body, dx, dy) : background;
      data[(dy + radius) * size + dx + radius] = color;
    }
  }
  if (look.core !== undefined && radius >= 3) {
    const half = radius >= 7 ? 1 : 0;
    for (let dy = -half; dy <= half; dy++)
      for (let dx = -half; dx <= half; dx++) data[(dy + radius) * size + dx + radius] = look.core;
  }
  return { size, data };
}

/** Light falls from the upper left; the shade's edge is a chequer, as pixel shading goes. */
function shaded(tones: Tones, radius: number, dx: number, dy: number): number {
  if (radius < 4) return tones.face;
  if (Math.hypot(dx + radius * 0.36, dy + radius * 0.36) < radius * 0.25) return tones.light;
  const away = Math.hypot(dx + radius * 0.3, dy + radius * 0.3) / radius;
  if (away > 1.02 || (away > 0.84 && (dx + dy) % 2 === 0)) return tones.shade;
  return tones.face;
}
