import { ballRadius } from './ball';
import type { Palette } from './palette';
import { mix, walk, type PixelBuffer } from './raster';
import { block, lineLook, position, type Frame, type ViewState } from './render';
import type { Scene } from './scene';

/** A gleam running along one line, from its better linked end outwards. */
export interface Stream {
  readonly key: string;
  /** The line's blocks in order, as places in the buffer; -1 where something covers it. */
  readonly path: Int32Array;
  readonly tones: readonly number[];
  /** Blocks a second. */
  readonly speed: number;
  /** Blocks of darkness after each pass. */
  readonly rest: number;
}

/** More lines than this do not gleam at once; the strongest do. */
const MOST = 260;
const TAIL = 18;

/** A steady number from 0 to 1 for a line, so that gleams do not set off together. */
function spread(key: string): number {
  let hash = 2166136261;
  for (let i = 0; i < key.length; i++) hash = Math.imul(hash ^ key.charCodeAt(i), 16777619);
  return (hash >>> 0) / 4294967296;
}

/**
 * The gleams for a drawn frame. A line's blocks are read back from the picture, so a gleam passes
 * behind the balls drawn in it; names and balls on the layer above cover it anyway.
 */
export function streams(
  buffer: PixelBuffer,
  scene: Scene,
  view: ViewState,
  frame: Frame,
  palette: Palette,
): Stream[] {
  const lines = frame.links
    .map((i) => ({ i, look: lineLook(scene.links[i]!, i, view, palette) }))
    .filter(({ look }) => !look.dimmed);
  if (lines.length > MOST) {
    const weight = ({ i, look }: (typeof lines)[number]) =>
      (look.highlighted ? 2 : 0) + scene.links[i]!.strength;
    lines.sort((a, b) => weight(b) - weight(a)).length = MOST;
  }
  return lines.map(({ i, look }) => {
    const link = scene.links[i]!;
    const outward =
      link.b === view.selected ||
      (link.a !== view.selected && scene.nodes[link.b]!.rank > scene.nodes[link.a]!.rank);
    const [from, to] = outward ? [link.b, link.a] : [link.a, link.b];
    const a = position(scene, view, from);
    const b = position(scene, view, to);
    const [ax, ay] = block(view.camera, a.x, a.y);
    const [bx, by] = block(view.camera, b.x, b.y);
    const path: number[] = [];
    const first = ballRadius(scene.nodes[from]!, view.camera.zoom);
    walk(ax, ay, bx, by, (x, y, step) => {
      if (step <= first) return;
      const at = y * buffer.width + x;
      const drawn = buffer.get(x, y);
      const open =
        drawn === look.color ||
        (look.dash > 0 && (drawn === palette.background || drawn === palette.dots));
      path.push(open ? at : -1);
    });
    const last = path.length - ballRadius(scene.nodes[to]!, view.camera.zoom);
    path.length = Math.max(0, last);
    const own = spread(link.key);
    const glow = look.color === palette.explicit ? palette.highlight : palette.gleam;
    return {
      key: link.key,
      path: Int32Array.from(path),
      tones: Array.from({ length: TAIL }, (_, k) => mix(glow, look.color, (k / TAIL) ** 1.4)),
      speed: look.highlighted ? 78 : 46 + 20 * own,
      rest: look.highlighted ? 26 : 70 + 130 * own,
    };
  });
}

/**
 * How far along its line each gleam has come. Kept as a share of the line, so a gleam stays where
 * it is when the view zooms and its line gets longer.
 */
export class Flow {
  private readonly along = new Map<string, number>();
  private at: number | undefined;

  /** Draws every gleam at a moment onto a cleared layer. */
  draw(layer: Uint32Array, streams: readonly Stream[], seconds: number): void {
    // After a pause the gleams go on from where they were.
    const passed = Math.min(0.1, seconds - (this.at ?? seconds));
    this.at = seconds;
    if (this.along.size > 4 * MOST) this.along.clear();
    for (const { key, path, tones, speed, rest } of streams) {
      const cycle = path.length + TAIL + rest;
      const along = ((this.along.get(key) ?? spread(`${key}|`)) + (passed * speed) / cycle) % 1;
      this.along.set(key, along);
      const head = Math.floor(along * cycle);
      for (let k = 0; k < TAIL; k++) {
        const at = path[head - k];
        if (at !== undefined && at >= 0) layer[at] = tones[k]!;
      }
    }
  }
}
