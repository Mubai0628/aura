/**
 * A framebuffer of pixel blocks. Circles and lines are rasterized on whole blocks with no
 * anti-aliasing, and hit testing uses the same block coordinates as drawing.
 */
export class PixelBuffer {
  readonly data: Uint32Array;

  constructor(
    readonly width: number,
    readonly height: number,
    buffer?: ArrayBuffer,
  ) {
    this.data = buffer
      ? new Uint32Array(buffer, 0, width * height)
      : new Uint32Array(width * height);
  }

  clear(color: number): void {
    this.data.fill(color);
  }

  set(x: number, y: number, color: number): void {
    if (x < 0 || y < 0 || x >= this.width || y >= this.height) return;
    this.data[y * this.width + x] = color;
  }

  get(x: number, y: number): number | undefined {
    if (x < 0 || y < 0 || x >= this.width || y >= this.height) return undefined;
    return this.data[y * this.width + x];
  }

  private span(y: number, x0: number, x1: number, color: number): void {
    if (y < 0 || y >= this.height) return;
    const from = Math.max(0, x0);
    const to = Math.min(this.width - 1, x1);
    if (from > to) return;
    const row = y * this.width;
    this.data.fill(color, row + from, row + to + 1);
  }

  /** A filled disc whose outer ring uses `ring`; the ring is one block thick. */
  disc(cx: number, cy: number, radius: number, fill: number, ring: number): void {
    const r = Math.max(0, Math.round(radius));
    if (cx + r < 0 || cy + r < 0 || cx - r >= this.width || cy - r >= this.height) return;
    for (let dy = -r; dy <= r; dy++) {
      const outer = halfWidth(r, dy);
      const inner = r > 1 ? halfWidth(r - 1, dy) : -1;
      const y = cy + dy;
      if (inner < 0 || Math.abs(dy) >= r) {
        this.span(y, cx - outer, cx + outer, ring);
        continue;
      }
      this.span(y, cx - outer, cx - inner - 1, ring);
      this.span(y, cx - inner, cx + inner, fill);
      this.span(y, cx + inner + 1, cx + outer, ring);
    }
  }

  /** Copies a picture centred on a block; its zero squares let the canvas through. */
  stamp(cx: number, cy: number, picture: Stamp): void {
    const r = (picture.size - 1) / 2;
    if (cx + r < 0 || cy + r < 0 || cx - r >= this.width || cy - r >= this.height) return;
    for (let y = Math.max(0, cy - r); y <= Math.min(this.height - 1, cy + r); y++) {
      const row = (y - cy + r) * picture.size - cx + r;
      for (let x = Math.max(0, cx - r); x <= Math.min(this.width - 1, cx + r); x++) {
        const color = picture.data[row + x]!;
        if (color !== 0) this.data[y * this.width + x] = color;
      }
    }
  }

  /** Bresenham line; `dash` > 0 skips every other run of that many blocks. */
  line(x0: number, y0: number, x1: number, y1: number, color: number, dash = 0): void {
    // Clip work to lines that can touch the buffer.
    if (Math.max(x0, x1) < 0 || Math.max(y0, y1) < 0) return;
    if (Math.min(x0, x1) >= this.width || Math.min(y0, y1) >= this.height) return;
    walk(x0, y0, x1, y1, (x, y, step) => {
      if (dash === 0 || Math.floor(step / dash) % 2 === 0) this.set(x, y, color);
    });
  }
}

export interface Stamp {
  /** Odd, so the picture has a middle block. */
  readonly size: number;
  readonly data: Uint32Array;
}

/** The blocks of the line from one block to another, in order. */
export function walk(
  x0: number,
  y0: number,
  x1: number,
  y1: number,
  visit: (x: number, y: number, step: number) => void,
): void {
  let x = x0;
  let y = y0;
  const dx = Math.abs(x1 - x);
  const dy = -Math.abs(y1 - y);
  const sx = x < x1 ? 1 : -1;
  const sy = y < y1 ? 1 : -1;
  let error = dx + dy;
  for (let step = 0; step <= dx - dy; step++) {
    visit(x, y, step);
    if (x === x1 && y === y1) break;
    const e2 = 2 * error;
    if (e2 >= dy) {
      error += dy;
      x += sx;
    }
    if (e2 <= dx) {
      error += dx;
      y += sy;
    }
  }
}

/** Half width of a rasterized circle row, from the midpoint rule. */
export function halfWidth(radius: number, dy: number): number {
  const r = radius + 0.5;
  const inside = r * r - dy * dy;
  return inside < 0 ? -1 : Math.floor(Math.sqrt(inside));
}

/** Whether block (x, y) lies on the disc drawn by `disc` at (cx, cy). */
export function insideDisc(cx: number, cy: number, radius: number, x: number, y: number): boolean {
  const r = Math.max(0, Math.round(radius));
  const dy = y - cy;
  if (Math.abs(dy) > r) return false;
  return Math.abs(x - cx) <= halfWidth(r, dy);
}

/** Squared block distance from a point to a segment, for link hit tests. */
export function segmentDistance2(
  px: number,
  py: number,
  ax: number,
  ay: number,
  bx: number,
  by: number,
): number {
  const vx = bx - ax;
  const vy = by - ay;
  const length = vx * vx + vy * vy;
  const t = length === 0 ? 0 : Math.max(0, Math.min(1, ((px - ax) * vx + (py - ay) * vy) / length));
  const x = ax + t * vx - px;
  const y = ay + t * vy - py;
  return x * x + y * y;
}

/** Packs an opaque RGB colour for a little-endian RGBA ImageData buffer. */
export function rgba(r: number, g: number, b: number, a = 255): number {
  return ((a << 24) | (b << 16) | (g << 8) | r) >>> 0;
}

/** The colour part of the way from one to another. */
export function mix(from: number, to: number, t: number): number {
  const channel = (shift: number) => {
    const a = (from >>> shift) & 255;
    return Math.round(a + (((to >>> shift) & 255) - a) * t);
  };
  return rgba(channel(0), channel(8), channel(16));
}

export function parseColor(value: string, fallback: number): number {
  const hex = /^#([0-9a-f]{6})$/i.exec(value.trim());
  if (hex) {
    const n = Number.parseInt(hex[1]!, 16);
    return rgba((n >> 16) & 255, (n >> 8) & 255, n & 255);
  }
  const rgb = /^rgba?\(\s*(\d+)[ ,]+(\d+)[ ,]+(\d+)/i.exec(value.trim());
  if (rgb) return rgba(Number(rgb[1]), Number(rgb[2]), Number(rgb[3]));
  return fallback;
}
