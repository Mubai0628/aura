import { APP_ART } from '../pixel-icons/app-art';

export const GEAR_GRID = 16;

const lit = (() => {
  const [top, rows] = APP_ART.settings;
  const cells = new Uint8Array(GEAR_GRID * GEAR_GRID);
  rows.forEach((row, y) =>
    [...row].forEach((cell, x) => {
      if (cell === '#') cells[(top + y) * GEAR_GRID + x] = 1;
    }),
  );
  return cells;
})();

/** Points looked at along each side of a square. */
const FINE = 5;

/**
 * How much of each square the settings gear covers once turned clockwise by an angle, from 0 to 1:
 * the gear turns evenly and still lies on its sixteen squares.
 */
export function gearAt(angle: number): Float32Array {
  const covered = new Float32Array(GEAR_GRID * GEAR_GRID);
  const sin = Math.sin(-angle);
  const cos = Math.cos(-angle);
  for (let y = 0; y < GEAR_GRID; y++)
    for (let x = 0; x < GEAR_GRID; x++) {
      let hits = 0;
      for (let sy = 0; sy < FINE; sy++)
        for (let sx = 0; sx < FINE; sx++) {
          const dx = x + (sx + 0.5) / FINE - 7.5;
          const dy = y + (sy + 0.5) / FINE - 7.5;
          const fx = Math.floor(dx * cos - dy * sin + 7.5);
          const fy = Math.floor(dx * sin + dy * cos + 7.5);
          if (fx >= 0 && fy >= 0 && fx < GEAR_GRID && fy < GEAR_GRID)
            hits += lit[fy * GEAR_GRID + fx]!;
        }
      covered[y * GEAR_GRID + x] = hits / FINE ** 2;
    }
  return covered;
}
