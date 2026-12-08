import { BLOCK } from './camera';
import type { Stamp } from './raster';

const pictures = new Map<string, HTMLCanvasElement>();

/** A picture drawn once at the screen's own resolution and kept under a name. */
export function kept(
  name: string,
  width: number,
  height: number,
  draw: (context: CanvasRenderingContext2D) => void,
): HTMLCanvasElement {
  let picture = pictures.get(name);
  if (picture) return picture;
  if (pictures.size > 1600) pictures.clear();
  picture = document.createElement('canvas');
  picture.width = Math.max(1, Math.round(width));
  picture.height = Math.max(1, Math.round(height));
  const context = picture.getContext('2d');
  if (context) draw(context);
  pictures.set(name, picture);
  return picture;
}

const numbers = new WeakMap<Stamp, number>();
let count = 0;

/** A ball's picture, which can stand between two blocks and between two sizes. */
export function ballPicture(stamp: Stamp, dpr: number): HTMLCanvasElement {
  let number = numbers.get(stamp);
  if (number === undefined) numbers.set(stamp, (number = ++count));
  const side = Math.round(stamp.size * BLOCK * dpr);
  return kept(`ball ${number} ${dpr}`, side, side, (context) => {
    const small = document.createElement('canvas');
    small.width = small.height = stamp.size;
    const image = new ImageData(stamp.size, stamp.size);
    new Uint32Array(image.data.buffer).set(stamp.data);
    small.getContext('2d')?.putImageData(image, 0, 0);
    context.imageSmoothingEnabled = false;
    context.drawImage(small, 0, 0, side, side);
  });
}

/** Forgets the words, once their typeface has arrived. */
export function forgetPictures(): void {
  pictures.clear();
}
