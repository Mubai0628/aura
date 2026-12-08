import { ballLook, ballRadius, ballSize, ballStamp } from './ball';
import { BLOCK, SPACING, onBlocks, type Camera } from './camera';
import { arrivals, ballIn, nameIn } from './entrance';
import { Flow, streams, type Stream } from './flow';
import { LABEL_HEIGHT, Names, fitted, type Fit, type Label } from './labels';
import { palette, type Palette } from './palette';
import { PixelBuffer } from './raster';
import { drawScene, fixedMark, position, type Frame, type ViewState } from './render';
import type { Scene } from './scene';
import { ballPicture, forgetPictures, kept } from './sprites';

/** What is drawn: the view is on whole blocks, `camera` is where the picture exactly stands. */
export interface Shot {
  readonly scene: Scene;
  readonly view: ViewState;
  readonly camera: Camera;
  /** The view it is moving to, whose names are written. */
  readonly rest: Camera;
  /** How far the balls are from whole sizes, 0 to 1: they follow a zoom under way evenly. */
  readonly stir: number;
  /** Milliseconds since the last picture, for names that come and go; nothing fades without it. */
  readonly passed: number | undefined;
}

interface Ground {
  readonly buffer: PixelBuffer;
  readonly image: ImageData;
}

/** Gleams over more lines than this are worked out only once the view rests. */
const MANY_LINES = 900;
/** Balls have a layer of their own up to this many in the window. */
const MANY_BALLS = 1500;
const FADE_MS = 150;
const PALETTE_MS = 250;

/**
 * Draws the memories in three layers: dots and lines on whole blocks, the light on the lines, then
 * balls and names. The first two are slid by single screen pixels and the balls stand on them, so
 * nothing jumps from block to block, and the light moves without the rest being drawn again.
 */
export class Painter {
  private ground: Ground | undefined;
  private light: { readonly image: ImageData; readonly data: Uint32Array } | undefined;
  private flowing: Stream[] = [];
  private readonly flow = new Flow();
  private last: { shot: Shot; drawn: ViewState; frame: Frame; palette: Palette } | undefined;
  private readonly names = new Names();
  private readonly shown = new Map<string, { label: Label; alpha: number; wanted: boolean }>();
  private readonly fits = new Map<string, ReturnType<Fit>>();
  private colors: { readonly at: number; readonly palette: Palette } | undefined;
  /** Whether a name is still coming or going. */
  fading = false;

  constructor(
    private readonly lines: HTMLCanvasElement,
    private readonly lights: HTMLCanvasElement,
    /** Balls and names; it also takes the pointer and the keyboard. */
    private readonly balls: HTMLCanvasElement,
  ) {}

  resize(width: number, height: number): void {
    const dpr = window.devicePixelRatio || 1;
    this.balls.width = Math.round(width * dpr);
    this.balls.height = Math.round(height * dpr);
    this.balls.style.width = `${width}px`;
    this.balls.style.height = `${height}px`;
    // A block more on every side, for the part of a block the layers are slid by.
    const columns = Math.ceil(width / BLOCK) + 2;
    const rows = Math.ceil(height / BLOCK) + 2;
    for (const layer of [this.lines, this.lights]) {
      layer.width = columns;
      layer.height = rows;
      layer.style.width = `${columns * BLOCK}px`;
      layer.style.height = `${rows * BLOCK}px`;
    }
    this.ground = undefined;
    this.light = undefined;
  }

  /** Forgets how wide words are, once their typeface has arrived. */
  forgetWidths(): void {
    this.fits.clear();
    this.names.forget();
    forgetPictures();
  }

  /** Draws the memories; undefined when there is nothing to draw on. */
  paint(shot: Shot): Frame | undefined {
    const context = this.balls.getContext('2d');
    const under = this.lines.getContext('2d');
    if (!context || !under || !this.balls.width || !this.balls.height) return undefined;
    const { scene, view, camera } = shot;
    if (!this.ground) {
      const image = new ImageData(this.lines.width, this.lines.height);
      const { width, height } = image;
      this.ground = { buffer: new PixelBuffer(width, height, image.data.buffer), image };
    }
    const colors = this.palette();
    const { width, height } = this.lines;
    const crowd = Math.min(
      scene.nodes.length,
      (width * height * BLOCK * BLOCK) / (SPACING * camera.zoom) ** 2,
    );
    const { preview } = view;
    const drawn: ViewState = {
      ...view,
      camera: { ...view.camera, x: view.camera.x + BLOCK, y: view.camera.y + BLOCK },
      preview: preview && { ...preview, x: preview.x + BLOCK, y: preview.y + BLOCK },
      apart: crowd <= MANY_BALLS,
    };
    const frame = drawScene(this.ground.buffer, scene, drawn, colors);
    under.putImageData(this.ground.image, 0, 0);
    const dpr = window.devicePixelRatio || 1;
    const fine = (value: number) => Math.round(value * dpr) / dpr;
    const slid = `translate(${fine(camera.x - view.camera.x) - BLOCK}px, ${fine(camera.y - view.camera.y) - BLOCK}px)`;
    this.lines.style.transform = slid;
    this.lights.style.transform = slid;
    context.setTransform(dpr, 0, 0, dpr, 0, 0);
    context.clearRect(0, 0, width * BLOCK, height * BLOCK);
    if (drawn.apart) this.place(context, shot, frame, colors);
    this.write(context, shot, colors);
    this.last = { shot, drawn, frame, palette: colors };
    this.flowing = [];
    return frame;
  }

  /** Works out the gleams for the last picture; puts it off for a large one still on the move. */
  prepareLight(resting: boolean): boolean {
    if (!this.last || !this.ground) return false;
    const { shot, drawn, frame, palette } = this.last;
    if (!resting && frame.links.length > MANY_LINES) return false;
    this.flowing = streams(this.ground.buffer, shot.scene, drawn, frame, palette);
    return true;
  }

  /** Shows the gleams as they are at a moment, or takes them away; false when there are none. */
  shine(seconds: number | undefined): boolean {
    const context = this.lights.getContext('2d');
    if (!context || !this.lights.width || !this.lights.height) return false;
    if (!this.light) {
      const image = new ImageData(this.lights.width, this.lights.height);
      this.light = { image, data: new Uint32Array(image.data.buffer) };
    }
    this.light.data.fill(0);
    if (seconds !== undefined) this.flow.draw(this.light.data, this.flowing, seconds);
    context.putImageData(this.light.image, 0, 0);
    return this.flowing.length > 0;
  }

  /** What is on screen now, as one picture. */
  picture(): HTMLCanvasElement | undefined {
    const picture = document.createElement('canvas');
    picture.width = this.balls.width;
    picture.height = this.balls.height;
    const context = picture.getContext('2d');
    if (!this.last || !context || !picture.width || !picture.height) return undefined;
    const dpr = window.devicePixelRatio || 1;
    const { shot } = this.last;
    const { width, height } = this.lines;
    context.imageSmoothingEnabled = false;
    context.drawImage(
      this.lines,
      Math.round((shot.camera.x - shot.view.camera.x - BLOCK) * dpr),
      Math.round((shot.camera.y - shot.view.camera.y - BLOCK) * dpr),
      width * BLOCK * dpr,
      height * BLOCK * dpr,
    );
    context.drawImage(this.balls, 0, 0);
    return picture;
  }

  /** A theme can change the window's colours at any time; reading them takes a while. */
  private palette(): Palette {
    const now = performance.now();
    if (!this.colors || now - this.colors.at > PALETTE_MS)
      this.colors = { at: now, palette: palette(this.balls) };
    return this.colors.palette;
  }

  /** The balls in full strength, each on the screen pixel where it is. */
  private place(
    context: CanvasRenderingContext2D,
    { scene, view, camera, stir }: Shot,
    frame: Frame,
    colors: Palette,
  ): void {
    const dpr = window.devicePixelRatio || 1;
    const fine = (value: number) => Math.round(value * dpr) / dpr;
    const reached = arrivals(scene);
    for (let k = frame.faded; k < frame.nodes.length; k++) {
      const i = frame.nodes[k]!;
      const node = scene.nodes[i]!;
      const at = position(scene, view, i);
      // The middle of the ball's middle block.
      const x = at.x * camera.zoom + camera.x + BLOCK / 2;
      const y = at.y * camera.zoom + camera.y + BLOCK / 2;
      const r = ballRadius(node, camera.zoom);
      let scale = 1;
      if (stir > 0.01 && node.node.id.kind !== 'workspace' && r >= 2) {
        const exact = Math.max(2, ballSize(node.rank, camera.zoom) / BLOCK);
        scale += ((exact + 0.5) / (r + 0.5) - 1) * stir;
      }
      if (view.entered !== undefined) {
        const come = ballIn(view.entered, reached[i]!);
        if (come.scale <= 0) continue;
        scale *= come.scale;
        context.globalAlpha = come.alpha;
      }
      context.imageSmoothingEnabled = scale !== 1;
      const put = (picture: HTMLCanvasElement, away = 0) => {
        const wide = (picture.width / dpr) * scale;
        const left = x - wide / 2;
        const top = y - wide / 2;
        if (scale === 1)
          context.drawImage(picture, fine(left) + away, fine(top) + away, wide, wide);
        else context.drawImage(picture, left + away * scale, top + away * scale, wide, wide);
      };
      const focus = i === view.selected || i === view.hovered;
      if (focus || view.matches?.has(i)) {
        const ring = focus ? colors.highlight : colors.gleam;
        put(ballPicture(ballStamp(r + 3, { ring }, colors.background), dpr));
      } else if (r >= 4) {
        const { shadow } = colors;
        const tones = { face: shadow, light: shadow, shade: shadow };
        const stamp = ballStamp(r, { ring: shadow, tones }, shadow);
        put(ballPicture(stamp, dpr), (r >= 8 ? 2 : 1) * BLOCK);
      }
      put(ballPicture(ballStamp(r, ballLook(node, colors, false), colors.background), dpr));
      if (node.fixed && r >= 4) {
        const { size, left, bottom } = fixedMark(0, 0, r);
        const square = (around: number, color: string) => {
          context.fillStyle = color;
          const side = (size + 2 * around) * BLOCK;
          context.fillRect(
            fine(x - BLOCK / 2 + (left - around) * BLOCK),
            fine(y - BLOCK / 2 + (bottom - size + 1 - around) * BLOCK),
            side,
            side,
          );
        };
        square(1, colors.paper);
        square(0, colors.ink);
      }
      context.globalAlpha = 1;
    }
  }

  private write(context: CanvasRenderingContext2D, shot: Shot, colors: Palette): void {
    const { scene, view, camera, passed } = shot;
    const { entered } = view;
    const dpr = window.devicePixelRatio || 1;
    const fine = (value: number) => Math.round(value * dpr) / dpr;
    context.font = FONT;
    const measure = (text: string) => context.measureText(text).width;
    const fit: Fit = (title, most) => {
      const key = `${most}|${title}`;
      let found = this.fits.get(key);
      if (!found) {
        if (this.fits.size > 20_000) this.fits.clear();
        const text = fitted(title, most, measure);
        this.fits.set(key, (found = { text, width: Math.ceil(measure(text)) }));
      }
      return found;
    };
    const size = {
      width: (this.lines.width - 2) * BLOCK,
      height: (this.lines.height - 2) * BLOCK,
    };
    const rest = onBlocks(shot.rest);
    for (const name of this.shown.values()) name.wanted = false;
    for (const label of this.names.place(scene, { ...view, camera: rest }, size, fit)) {
      const key = `${scene.nodes[label.i]!.key} ${label.kind}`;
      const before = this.shown.get(key);
      // A name that is there stays; a new one comes up, unless the picture is only just opening.
      const alpha = before?.alpha ?? (passed === undefined || entered !== undefined ? 1 : 0);
      this.shown.set(key, { label: from(label, scene, view, rest), alpha, wanted: true });
    }
    const step = passed === undefined ? 1 : passed / FADE_MS;
    const reached = arrivals(scene);
    this.fading = false;
    for (const [key, name] of this.shown) {
      name.alpha = Math.min(1, Math.max(0, name.alpha + (name.wanted ? step : -step)));
      const { label, alpha } = name;
      const i = scene.index.get(key.slice(0, key.lastIndexOf(' ')));
      if ((!name.wanted && alpha === 0) || i === undefined) {
        this.shown.delete(key);
        continue;
      }
      if (name.wanted ? alpha < 1 : true) this.fading = true;
      const unrolled = entered === undefined ? 1 : nameIn(entered, reached[i]!);
      if (unrolled === 0 || alpha === 0) continue;
      const at = position(scene, view, i);
      const picture = namePicture(label, colors, dpr);
      const wide = picture.width / dpr;
      const high = picture.height / dpr;
      context.globalAlpha = alpha * Math.min(1, unrolled * 1.6);
      context.imageSmoothingEnabled = false;
      context.drawImage(
        picture,
        0,
        0,
        Math.max(1, picture.width * unrolled),
        picture.height,
        fine(at.x * camera.zoom + camera.x + label.x - RIM),
        fine(at.y * camera.zoom + camera.y + label.y - RIM),
        Math.max(1 / dpr, wide * unrolled),
        high,
      );
    }
    context.globalAlpha = 1;
  }
}

const FONT = '12px "Fusion Pixel 12", sans-serif';
/** Room around the words for their rim or plate. */
const RIM = 6;

/** The name with its place counted from its ball, which it keeps while the view moves. */
function from(label: Label, scene: Scene, view: ViewState, rest: Camera): Label {
  const at = position(scene, view, label.i);
  const corner = (world: number, offset: number) =>
    Math.floor((world * rest.zoom + offset) / BLOCK) * BLOCK;
  return { ...label, x: label.x - corner(at.x, rest.x), y: label.y - corner(at.y, rest.y) };
}

function namePicture(label: Label, colors: Palette, dpr: number): HTMLCanvasElement {
  const { text, kind, width } = label;
  const plate = kind === 'project' || kind === 'focus';
  const ink = plate ? colors.paper : kind === 'faded' ? colors.faded : colors.ink;
  const ground = plate ? colors.ink : colors.paper;
  return kept(
    `name ${kind} ${ink} ${ground} ${dpr} ${text}`,
    (width + 2 * RIM) * dpr,
    (LABEL_HEIGHT + 2 * RIM) * dpr,
    (context) => {
      context.scale(dpr, dpr);
      context.font = FONT;
      context.textBaseline = 'top';
      if (plate) {
        context.fillStyle = ground;
        context.fillRect(RIM - 5, RIM - 1, width + 10, LABEL_HEIGHT + 2);
      } else if (kind === 'note') {
        // A rim of paper keeps the words readable where a line runs behind them; faded words go
        // without, so as not to cut the lines in focus.
        context.lineJoin = 'round';
        context.lineWidth = 5;
        context.strokeStyle = ground;
        context.strokeText(text, RIM, RIM + 1);
      }
      context.fillStyle = ink;
      context.fillText(text, RIM, RIM + 1);
    },
  );
}
