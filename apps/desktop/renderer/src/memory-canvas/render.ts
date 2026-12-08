import { ballLook, ballRadius, ballStamp } from './ball';
import { BLOCK, SPACING, toWorld, type Camera } from './camera';
import { arrivals, ballIn, dotIn, lineIn } from './entrance';
import type { Palette } from './palette';
import { insideDisc, mix, segmentDistance2, walk, type PixelBuffer } from './raster';
import { linkShown, type Scene, type SceneLink } from './scene';

export interface ViewState {
  readonly camera: Camera;
  readonly tier: number;
  readonly selected?: number | undefined;
  readonly selectedLink?: number | undefined;
  readonly hovered?: number | undefined;
  readonly hoveredLink?: number | undefined;
  readonly matches?: ReadonlySet<number> | undefined;
  /** Alt-drag or L-mode preview from a node to a screen point in CSS pixels. */
  readonly preview?: { readonly from: number; readonly x: number; readonly y: number } | undefined;
  /** Nodes shown away from their saved place: one being dragged, or all while they settle. */
  readonly moved?: ReadonlyMap<number, { x: number; y: number }> | undefined;
  /** Milliseconds since the picture began to light up; left out once it is whole. */
  readonly entered?: number | undefined;
  /** The balls in full strength are drawn apart, on a layer above the lines. */
  readonly apart?: boolean | undefined;
}

export interface Frame {
  /** Indices of links drawn this frame; hover tests only look at these. */
  readonly links: readonly number[];
  /** From the lowest to the topmost. */
  readonly nodes: readonly number[];
  /** How many of them, from the lowest, are faded behind a selection. */
  readonly faded: number;
}

/** Balls and their names reach this far past the window's edge, in CSS pixels. */
const MARGIN = 60;

/** Block coordinate of a world point under the camera. Drawing and hit tests share it. */
export function block(camera: Camera, x: number, y: number): [number, number] {
  return [
    Math.floor((x * camera.zoom + camera.x) / BLOCK),
    Math.floor((y * camera.zoom + camera.y) / BLOCK),
  ];
}

export function position(scene: Scene, view: ViewState, i: number): { x: number; y: number } {
  return view.moved?.get(i) ?? scene.nodes[i]!;
}

export interface LineLook {
  readonly color: number;
  /** Manual and other explicit lines are dashed so they differ by more than colour. */
  readonly dash: number;
  readonly highlighted: boolean;
  readonly dimmed: boolean;
}

export function lineLook(link: SceneLink, i: number, view: ViewState, palette: Palette): LineLook {
  const ends = (node: number | undefined) =>
    node !== undefined && (link.a === node || link.b === node);
  const highlighted =
    i === view.selectedLink ||
    i === view.hoveredLink ||
    ends(view.selected) ||
    (view.selected === undefined && ends(view.hovered));
  const dimmed = !highlighted && (view.selected ?? view.selectedLink) !== undefined;
  let color: number = palette.automatic[link.strength >= 0.75 ? 2 : link.strength >= 0.5 ? 1 : 0];
  if (link.explicit) color = palette.explicit;
  if (link.facets.includes('changed_statement')) color = palette.changed;
  if (highlighted && !link.explicit) color = palette.highlight;
  if (dimmed) color = palette.dim;
  return { color, dash: link.explicit && !link.automatic ? 2 : 0, highlighted, dimmed };
}

/** A grid of single blocks that moves with the memories, so panning and zooming can be felt. */
function drawDots(buffer: PixelBuffer, scene: Scene, view: ViewState, palette: Palette): void {
  const { camera, entered } = view;
  let step = SPACING * camera.zoom;
  while (step < 26) step *= 2;
  while (step > 52) step /= 2;
  const first = (offset: number) => ((offset % step) + step) % step;
  const middle = {
    x: scene.extent.x * camera.zoom + camera.x,
    y: scene.extent.y * camera.zoom + camera.y,
  };
  const corner = (Math.hypot(buffer.width, buffer.height) * BLOCK) / 2;
  for (let y = first(camera.y); y < buffer.height * BLOCK; y += step)
    for (let x = first(camera.x); x < buffer.width * BLOCK; x += step) {
      let color = palette.dots;
      if (entered !== undefined) {
        const t = dotIn(entered, Math.hypot(x - middle.x, y - middle.y) / corner);
        if (t === 0) continue;
        if (t < 1) color = mix(palette.background, color, t);
      }
      buffer.set(Math.floor(x / BLOCK), Math.floor(y / BLOCK), color);
    }
}

/** A line on its way from its inner end to its outer one, its tip shining. */
function drawGrowing(
  buffer: PixelBuffer,
  [ax, ay, bx, by]: readonly [number, number, number, number],
  look: LineLook,
  { along, shine }: { along: number; shine: number },
  palette: Palette,
): void {
  const reach = Math.ceil((Math.abs(bx - ax) + Math.abs(by - ay)) * along);
  walk(ax, ay, bx, by, (x, y, k) => {
    if (k > reach || (look.dash && Math.floor(k / look.dash) % 2)) return;
    const tip = 1 - (reach - k) / 16;
    buffer.set(
      x,
      y,
      tip > 0 && shine > 0 ? mix(look.color, palette.gleam, shine * tip) : look.color,
    );
  });
}

/** Where the mark of a fixed ball goes; drawn on its own it can follow a ball between blocks. */
export function fixedMark(cx: number, cy: number, r: number) {
  const away = Math.round(r * 0.7);
  return { size: r >= 8 ? 4 : 3, left: cx + away - 1, bottom: cy - away + 1 };
}

/** A solid square at the upper right of a ball that no drag of another one moves. */
function drawFixed(buffer: PixelBuffer, cx: number, cy: number, r: number, palette: Palette): void {
  const { size, left, bottom } = fixedMark(cx, cy, r);
  for (let y = -1; y <= size; y++)
    for (let x = -1; x <= size; x++) {
      const edge = x < 0 || y < 0 || x === size || y === size;
      buffer.set(left + x, bottom - y, edge ? palette.background : palette.ring);
    }
}

export function drawScene(
  buffer: PixelBuffer,
  scene: Scene,
  view: ViewState,
  palette: Palette,
): Frame {
  buffer.clear(palette.background);
  const { camera } = view;
  drawDots(buffer, scene, view, palette);
  const topLeft = toWorld(camera, -MARGIN, -MARGIN);
  const bottomRight = toWorld(
    camera,
    buffer.width * BLOCK + MARGIN,
    buffer.height * BLOCK + MARGIN,
  );
  const focus = view.selected;
  // A selected line keeps only itself and its two ends at full strength.
  const chosen = view.selectedLink === undefined ? undefined : scene.links[view.selectedLink];
  const neighbours = new Set(
    focus !== undefined ? scene.adjacency[focus] : chosen ? [chosen.a, chosen.b] : [],
  );
  const dimming = focus !== undefined || chosen !== undefined;
  const dimmed = (i: number) => dimming && i !== focus && !neighbours.has(i);
  const drawnLinks: number[] = [];
  const reached = arrivals(scene);
  // Highlighted lines wait until faded balls are drawn, so those cannot cut holes in them.
  const raised: (() => void)[] = [];
  scene.links.forEach((link, i) => {
    if (!linkShown(link, view.tier, focus)) return;
    const a = position(scene, view, link.a);
    const b = position(scene, view, link.b);
    if (
      Math.max(a.x, b.x) < topLeft.x ||
      Math.min(a.x, b.x) > bottomRight.x ||
      Math.max(a.y, b.y) < topLeft.y ||
      Math.min(a.y, b.y) > bottomRight.y
    ) {
      return;
    }
    const look = lineLook(link, i, view, palette);
    const [ax, ay] = block(camera, a.x, a.y);
    const [bx, by] = block(camera, b.x, b.y);
    let draw = () => buffer.line(ax, ay, bx, by, look.color, look.dash);
    if (view.entered !== undefined) {
      const inner = reached[link.a]! <= reached[link.b]!;
      const grown = lineIn(view.entered, reached[inner ? link.a : link.b]!);
      if (grown.along === 0) return;
      const ends = inner ? ([ax, ay, bx, by] as const) : ([bx, by, ax, ay] as const);
      draw = () => drawGrowing(buffer, ends, look, grown, palette);
    }
    if (look.highlighted) raised.push(draw);
    else draw();
    drawnLinks.push(i);
  });
  if (view.preview) {
    const from = position(scene, view, view.preview.from);
    const [ax, ay] = block(camera, from.x, from.y);
    buffer.line(
      ax,
      ay,
      Math.floor(view.preview.x / BLOCK),
      Math.floor(view.preview.y / BLOCK),
      palette.preview,
      1,
    );
  }
  const visible = scene.grid.query(topLeft.x, topLeft.y, bottomRight.x, bottomRight.y);
  for (const i of view.moved?.keys() ?? []) visible.add(i);
  // Faded balls first, then the raised lines, then the balls in focus with the selection last.
  const bright: number[] = [];
  const order: number[] = [];
  for (const i of visible) if (i !== focus) (dimmed(i) ? order : bright).push(i);
  if (focus !== undefined && visible.has(focus)) bright.push(focus);
  const faded = order.length;
  for (const i of bright) order.push(i);
  for (const i of view.apart ? order.slice(0, faded) : order) {
    if (i === bright[0]) for (const draw of raised.splice(0)) draw();
    const node = scene.nodes[i]!;
    const at = position(scene, view, i);
    const [cx, cy] = block(camera, at.x, at.y);
    let r = ballRadius(node, camera.zoom);
    if (view.entered !== undefined) {
      const { scale } = ballIn(view.entered, reached[i]!);
      if (scale <= 0) continue;
      r = Math.round(r * scale);
    }
    const faded = dimmed(i);
    if (i === focus || i === view.hovered || view.matches?.has(i)) {
      const ring = i === focus || i === view.hovered ? palette.highlight : palette.gleam;
      buffer.disc(cx, cy, r + 3, palette.background, ring);
    } else if (!faded && r >= 4) {
      const drop = r >= 8 ? 2 : 1;
      buffer.disc(cx + drop, cy + drop, r, palette.shadow, palette.shadow);
    }
    buffer.stamp(cx, cy, ballStamp(r, ballLook(node, palette, faded), palette.background));
    if (node.fixed && !faded && r >= 4) drawFixed(buffer, cx, cy, r, palette);
  }
  for (const draw of raised) draw();
  return { links: drawnLinks, nodes: order, faded };
}

/** The topmost ball at a CSS pixel point, or else the nearest small one just beside it. */
export function hitNode(
  scene: Scene,
  view: ViewState,
  frame: Frame,
  x: number,
  y: number,
): number | undefined {
  const bx = Math.floor(x / BLOCK);
  const by = Math.floor(y / BLOCK);
  // A small ball is easier to catch than it is large, but leaves room to take hold of the canvas.
  const reach = Math.min(4, (SPACING * view.camera.zoom) / 8);
  let near: number | undefined;
  let nearest = reach * reach;
  for (let k = frame.nodes.length - 1; k >= 0; k--) {
    const i = frame.nodes[k]!;
    const at = position(scene, view, i);
    const [cx, cy] = block(view.camera, at.x, at.y);
    if (insideDisc(cx, cy, ballRadius(scene.nodes[i]!, view.camera.zoom), bx, by)) return i;
    const distance = (cx - bx) ** 2 + (cy - by) ** 2;
    if (distance < nearest) {
      nearest = distance;
      near = i;
    }
  }
  return near;
}

/** Nearest drawn line within two blocks of the point. */
export function hitLink(
  scene: Scene,
  view: ViewState,
  frame: Frame,
  x: number,
  y: number,
): number | undefined {
  const px = x / BLOCK;
  const py = y / BLOCK;
  let best: number | undefined;
  let bestDistance = 4;
  for (const i of frame.links) {
    const link = scene.links[i]!;
    const a = position(scene, view, link.a);
    const b = position(scene, view, link.b);
    const [ax, ay] = block(view.camera, a.x, a.y);
    const [bx, by] = block(view.camera, b.x, b.y);
    const d = segmentDistance2(px, py, ax + 0.5, ay + 0.5, bx + 0.5, by + 0.5);
    if (d <= bestDistance) {
      bestDistance = d;
      best = i;
    }
  }
  return best;
}
