import { describe, expect, it } from 'vitest';
import { PixelBuffer, insideDisc, parseColor, rgba, segmentDistance2 } from './raster';

const RING = rgba(10, 10, 10);
const FILL = rgba(200, 200, 200);
const LINE = rgba(1, 2, 3);

describe('PixelBuffer', () => {
  it('draws a disc that the hit test reads back block for block', () => {
    const buffer = new PixelBuffer(21, 21);
    buffer.disc(10, 10, 6, FILL, RING);
    for (let y = 0; y < 21; y++) {
      for (let x = 0; x < 21; x++) {
        expect(buffer.get(x, y) !== 0, `${x},${y}`).toBe(insideDisc(10, 10, 6, x, y));
      }
    }
    expect(buffer.get(10, 10)).toBe(FILL);
    expect(buffer.get(10, 4)).toBe(RING);
    expect(buffer.get(10, 3)).toBe(0);
  });

  it('draws one block per step without anti-aliasing and clips off-screen work', () => {
    const buffer = new PixelBuffer(8, 8);
    buffer.line(0, 0, 7, 3, LINE);
    const painted = [...buffer.data].filter((value) => value !== 0);
    expect(painted).toHaveLength(8);
    expect(new Set(painted)).toEqual(new Set([LINE]));
    buffer.clear(0);
    buffer.line(-100, -100, -10, -50, LINE);
    expect([...buffer.data].every((value) => value === 0)).toBe(true);
  });

  it('dashes alternate runs of blocks', () => {
    const buffer = new PixelBuffer(8, 1);
    buffer.line(0, 0, 7, 0, LINE, 2);
    expect([...buffer.data].map((value) => (value ? 1 : 0))).toEqual([1, 1, 0, 0, 1, 1, 0, 0]);
  });
});

describe('geometry helpers', () => {
  it('measures distance to a segment, clamped at its ends', () => {
    expect(segmentDistance2(5, 3, 0, 0, 10, 0)).toBe(9);
    expect(segmentDistance2(-3, 4, 0, 0, 10, 0)).toBe(25);
  });

  it('reads hex and rgb colours', () => {
    expect(parseColor('#102030', 0)).toBe(rgba(16, 32, 48));
    expect(parseColor('rgb(1, 2, 3)', 0)).toBe(rgba(1, 2, 3));
    expect(parseColor('var(--x)', 7)).toBe(7);
  });
});
