import { useEffect, useRef } from 'react';
import { still } from '../motion/still';
import { pixelDisc } from '../pixel-icons/pixel-art';
import { GEAR_GRID, gearAt } from './gear';
import { parseColor } from './raster';

// Two screen pixels to each square of the disc, like the canvas's balls.
const OUTSIDE = pixelDisc(16);
const INSIDE = pixelDisc(16, 1);
const TURN_MS = 420;

function draw(canvas: HTMLCanvasElement, angle: number): void {
  const context = canvas.getContext('2d');
  if (!context) return;
  const image = context.createImageData(GEAR_GRID, GEAR_GRID);
  const squares = new Uint32Array(image.data.buffer);
  const ink = parseColor(getComputedStyle(canvas).color, 0xff000000);
  gearAt(angle).forEach((covered, i) => {
    squares[i] = ((ink & 0xffffff) | (Math.round(covered * 255) << 24)) >>> 0;
  });
  context.putImageData(image, 0, 0);
}

/**
 * The round button at the canvas's corner that opens and closes the settings drawer. The gear
 * turns half a turn clockwise as the drawer opens and back as it closes.
 */
export function MemoryGear({ open, onToggle }: { open: boolean; onToggle: () => void }) {
  const icon = useRef<HTMLCanvasElement>(null);
  const angle = useRef(open ? Math.PI : 0);
  useEffect(() => {
    const canvas = icon.current!;
    const from = angle.current;
    const to = open ? Math.PI : 0;
    if (from === to || still()) {
      angle.current = to;
      draw(canvas, to);
      return;
    }
    const started = performance.now();
    let request = requestAnimationFrame(function turn() {
      const t = Math.min(1, (performance.now() - started) / TURN_MS);
      angle.current = t === 1 ? to : from + (to - from) * (1 - (1 - t) ** 4);
      draw(canvas, angle.current);
      if (t < 1) request = requestAnimationFrame(turn);
    });
    return () => cancelAnimationFrame(request);
  }, [open]);
  return (
    <button
      type="button"
      className="memory-gear"
      aria-label="记忆设置"
      aria-expanded={open}
      onClick={onToggle}
    >
      <svg
        className="memory-gear-disc"
        aria-hidden="true"
        width={32}
        height={32}
        viewBox="0 0 16 16"
        shapeRendering="crispEdges"
      >
        <path className="memory-gear-rim" fillRule="evenodd" d={OUTSIDE + INSIDE} />
        <path className="memory-gear-face" d={INSIDE} />
      </svg>
      <canvas
        ref={icon}
        className="memory-gear-icon"
        aria-hidden="true"
        width={GEAR_GRID}
        height={GEAR_GRID}
      />
    </button>
  );
}
