export const PIXEL_STEP = 4;

export const clamp = (v: number, lo = 0, hi = 1): number => Math.min(hi, Math.max(lo, v));
export const lerp = (a: number, b: number, t: number): number => a + (b - a) * t;
export const snapPixel = (v: number): number => Math.round(v / PIXEL_STEP) * PIXEL_STEP;

export const easeOutCubic = (t: number): number => 1 - Math.pow(1 - clamp(t), 3);

export const easeInOutCubic = (t: number): number => {
  const x = clamp(t);
  return x < 0.5 ? 4 * x * x * x : 1 - Math.pow(-2 * x + 2, 3) / 2;
};

export const easeOutBackSoft = (t: number): number => {
  const x = clamp(t);
  const c1 = 0.92;
  const c3 = c1 + 1;
  return 1 + c3 * Math.pow(x - 1, 3) + c1 * Math.pow(x - 1, 2);
};

/** Smooth three-harmonic polar radius modulation for organic topographic rings. */
export function organicRadius(baseR: number, angle: number, time: number, seed: number): number {
  const m1 = Math.sin(angle * 2 + time * 0.72 + seed * 1.9);
  const m2 = Math.cos(angle * 3 - time * 0.56 + seed * 3.1);
  const m3 = Math.sin(angle * 5 + time * 0.41 + seed * 5.7);
  return baseR + baseR * 0.062 * (0.52 * m1 + 0.34 * m2 + 0.14 * m3);
}

/**
 * Draws a crisp pixel-stepped organic contour ring using integer `fillRect` blocks quantized onto
 * the 4px lattice, avoiding anti-aliased strokes and duplicate fills on the same cell.
 */
export function drawPixelContourRing(
  ctx: CanvasRenderingContext2D,
  cx: number,
  cy: number,
  baseR: number,
  yScale: number,
  time: number,
  seed: number,
  blockSize: number,
  sampleStep: number,
): void {
  const circumference = Math.PI * 2 * baseR;
  const count = Math.max(24, Math.min(180, Math.round(circumference / sampleStep)));
  const seen = new Set<number>();
  const half = Math.floor(blockSize * 0.5);
  for (let s = 0; s < count; s++) {
    const ang = (s / count) * Math.PI * 2;
    const rad = organicRadius(baseR, ang, time, seed);
    const qx = snapPixel(cx + Math.cos(ang) * rad);
    const qy = snapPixel(cy + Math.sin(ang) * rad * yScale);
    const key = qx * 16384 + qy;
    if (seen.has(key)) continue;
    seen.add(key);
    ctx.fillRect(qx - half, qy - half, blockSize, blockSize);
  }
}
