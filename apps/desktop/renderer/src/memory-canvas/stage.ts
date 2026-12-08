import { frameDue } from '../motion/frame-rate';
import { still } from '../motion/still';
import { onBlocks, visibleTier, type Camera, type Size } from './camera';
import { ENTRANCE_MS } from './entrance';
import { Painter } from './painter';
import type { Frame, ViewState } from './render';
import type { Scene } from './scene';

export interface Point {
  readonly x: number;
  readonly y: number;
}

export interface Look {
  readonly scene: Scene;
  readonly view: Omit<ViewState, 'camera' | 'tier' | 'moved' | 'entered' | 'apart'>;
  /** Memories under the pointer or waiting for Core to take their new place, by node key. */
  readonly dragged: ReadonlyMap<string, Point>;
  /** Moves what a drag has set going on by so many seconds; false when nothing moved. */
  readonly advance: (seconds: number) => boolean;
}

interface Settling {
  readonly started: number;
  readonly from: ReadonlyMap<string, Point>;
}

const SETTLE_MS = 420;
/** A larger picture changes at once: moving that many balls would not keep up. */
const LIVELY = 1500;
const REST_MS = 140;
/** How quickly the view closes in on where it is going, and how soon a thrown one stops. */
const PULL = 16;
const DRAG = 5.5;
/** A throw slower than this is over, in CSS pixels a second. */
const SLOW = 1;

const eased = (t: number) => 1 - (1 - t) ** 3;

/** The canvas's camera, its movements and when it is drawn. What to draw comes from `look`. */
export class Stage {
  private view: Camera = { x: 0, y: 0, zoom: 1 };
  private drawn: Frame = { links: [], nodes: [], faded: 0 };
  private size: Size = { width: 0, height: 0 };
  /** Where the view is going; it follows, so that the wheel and the buttons never jump. */
  private goal: Camera | undefined;
  /** How fast a thrown view still slides, in CSS pixels a second. */
  private thrown: Point | undefined;
  private stir = 0;
  private entering: number | undefined;
  private settling: Settling | undefined;
  private surface:
    | { readonly host: HTMLElement; readonly painter: Painter; readonly look: () => Look }
    | undefined;
  private now = 0;
  private advancedAt = 0;
  private dirty = true;
  private paintedAt = 0;
  private lit = false;
  private request = 0;

  attach(
    host: HTMLElement,
    layers: readonly [
      lines: HTMLCanvasElement,
      lights: HTMLCanvasElement,
      balls: HTMLCanvasElement,
    ],
    look: () => Look,
  ): () => void {
    const painter = new Painter(...layers);
    this.surface = { host, painter, look };
    void document.fonts?.ready.then(() => {
      painter.forgetWidths();
      this.invalidate();
    });
    return () => {
      cancelAnimationFrame(this.request);
      this.request = 0;
      this.surface = undefined;
    };
  }

  resize(size: Size): void {
    this.size = size;
    this.surface?.painter.resize(size.width, size.height);
    this.invalidate();
  }

  get camera(): Camera {
    return this.view;
  }

  /** Where the camera is going, so that a second press of a zoom button adds to the first. */
  get heading(): Camera {
    if (!this.thrown) return this.goal ?? this.view;
    const { x, y, zoom } = this.view;
    return { x: x + this.thrown.x / DRAG, y: y + this.thrown.y / DRAG, zoom };
  }

  get frame(): Frame {
    return this.drawn;
  }

  /** What is on screen now, as one picture. */
  picture(): HTMLCanvasElement | undefined {
    return this.surface?.painter.picture();
  }

  state(): ViewState | undefined {
    if (!this.surface) return undefined;
    const { scene, view, dragged } = this.surface.look();
    const moved = new Map<number, Point>();
    for (const [key, at] of [...this.underway(scene), ...dragged]) {
      const i = scene.index.get(key);
      if (i !== undefined) moved.set(i, at);
    }
    return {
      ...view,
      camera: onBlocks(this.view),
      tier: visibleTier(this.heading.zoom),
      moved,
      entered: this.entering === undefined ? undefined : Math.max(0, this.now - this.entering),
    };
  }

  /** Shows a view at once, ending any movement under way. */
  jump(camera: Camera): void {
    this.arrive();
    this.view = camera;
    this.invalidate();
  }

  glideTo(camera: Camera): void {
    if (still()) return this.jump(camera);
    this.thrown = undefined;
    this.goal = camera;
    this.leave();
  }

  /** Lets go of a view that was being dragged this fast, in CSS pixels a second. */
  throw(speed: Point): void {
    if (still() || Math.hypot(speed.x, speed.y) < 60) return;
    this.goal = undefined;
    this.thrown = speed;
    this.leave();
  }

  /** Keeps the canvas blank until the memories have come, for `enter` to light them up. */
  hold(): void {
    if (!still()) this.entering = Infinity;
  }

  /** Lights the picture up from its middle, at once or at a later moment. */
  enter(at = 0): void {
    if (still()) return;
    this.now = performance.now();
    this.entering = Math.max(at, this.now);
    this.invalidate();
  }

  /** Moves memories from where they were shown to where the picture now has them. */
  settle(from: ReadonlyMap<string, Point>, count: number): void {
    if (!from.size || still() || count > LIVELY) return;
    // Those already on their way go on from where they are.
    const all = new Map([...this.underway(this.surface?.look().scene), ...from]);
    this.settling = { from: all, started: performance.now() };
    this.invalidate();
  }

  /** The memories on their way to their places, where they are now. */
  underway(scene: Scene | undefined): Map<string, Point> {
    const at = new Map<string, Point>();
    if (!this.settling || !scene) return at;
    const t = eased(this.settled(this.settling));
    for (const [key, from] of this.settling.from) {
      const to = scene.nodes[scene.index.get(key) ?? -1];
      if (to) at.set(key, { x: from.x + (to.x - from.x) * t, y: from.y + (to.y - from.y) * t });
    }
    return at;
  }

  /** What was drawn no longer matches the scene; nothing is under the pointer until it does. */
  forgetFrame(): void {
    this.drawn = { links: [], nodes: [], faded: 0 };
  }

  readonly invalidate = (): void => {
    this.dirty = true;
    this.next();
  };

  private next(): void {
    if (!this.request && this.surface) this.request = requestAnimationFrame(this.tick);
  }

  private settled({ started }: Settling): number {
    return Math.min(1, Math.max(0, (this.now - started) / SETTLE_MS));
  }

  /** Says the picture is on the move, for whoever is about to aim at something in it. */
  private leave(): void {
    this.surface?.host.setAttribute('data-gliding', '');
    this.invalidate();
  }

  private arrive(): void {
    this.goal = undefined;
    this.thrown = undefined;
    this.surface?.host.removeAttribute('data-gliding');
  }

  /** Moves the view on; false once it rests. */
  private follow(seconds: number): boolean {
    let zooming = false;
    if (this.thrown) {
      const { x, y } = this.thrown;
      const left = Math.exp(-seconds * DRAG);
      // What a speed that wears off covers in this time.
      const far = (1 - left) / DRAG;
      this.view = { ...this.view, x: this.view.x + x * far, y: this.view.y + y * far };
      this.thrown = { x: x * left, y: y * left };
      // It comes to rest exactly where `heading` said it would.
      if (Math.hypot(x, y) * left < SLOW) this.jump(this.heading);
    } else if (this.goal) {
      const { goal, view } = this;
      const pull = 1 - Math.exp(-seconds * PULL);
      const ratio = goal.zoom / view.zoom;
      zooming = Math.abs(ratio - 1) > 0.0015;
      // The point under the pointer stays put: the view moves in step with its zoom.
      const zoom = zooming ? view.zoom * ratio ** pull : goal.zoom;
      const share = zooming ? (zoom - view.zoom) / (goal.zoom - view.zoom) : pull;
      const [x, y] = [goal.x - view.x, goal.y - view.y];
      if (zooming || Math.hypot(x, y) > 0.2)
        this.view = { zoom, x: view.x + x * share, y: view.y + y * share };
      else {
        this.view = goal;
        this.arrive();
      }
    }
    this.stir += (Number(zooming) - this.stir) * (1 - Math.exp(-seconds * (zooming ? 30 : 12)));
    if (!zooming && this.stir < 0.01) this.stir = 0;
    return this.goal !== undefined || this.thrown !== undefined || this.stir > 0;
  }

  private readonly tick = (): void => {
    this.request = 0;
    if (!this.surface || this.size.width === 0) return;
    const now = performance.now();
    if (!frameDue(now, this.now)) return this.next();
    const { painter, look } = this.surface;
    const passed = Math.min(50, now - this.now);
    this.now = now;
    // After a pause the first step is a short one.
    const seconds = passed < 50 ? passed / 1000 : 1 / 60;
    let moving = this.goal !== undefined || this.thrown !== undefined || this.stir > 0;
    if (moving) {
      this.follow(seconds);
      this.dirty = true;
    }
    if (this.entering !== undefined) {
      if (now - this.entering >= ENTRANCE_MS) this.entering = undefined;
      else moving ||= this.entering !== Infinity;
      this.dirty = true;
    }
    if (this.settling) {
      if (this.settled(this.settling) === 1) this.settling = undefined;
      else moving = true;
      this.dirty = true;
    }
    const pause = (now - this.advancedAt) / 1000;
    if (look().advance(pause > 0.1 ? 1 / 60 : pause)) {
      this.advancedAt = now;
      this.dirty = moving = true;
    }
    if (this.dirty || painter.fading) {
      const frame = painter.paint({
        scene: look().scene,
        view: this.state()!,
        camera: this.view,
        rest: this.heading,
        stir: this.stir,
        passed: still() ? undefined : passed,
      });
      if (!frame) return;
      this.drawn = frame;
      this.dirty = false;
      this.lit = false;
      this.paintedAt = now;
    }
    let shining = false;
    if (!still()) {
      this.lit ||=
        this.entering === undefined && painter.prepareLight(now - this.paintedAt > REST_MS);
      shining = painter.shine(now / 1000) || (!this.lit && this.entering !== Infinity);
    } else if (!moving) painter.shine(undefined);
    if (moving || painter.fading || shining) this.next();
  };
}
