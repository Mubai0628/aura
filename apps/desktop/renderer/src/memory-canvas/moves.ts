import type { GraphPosition } from '@aura/contracts/generated';
import { Pull, type Underway } from './pull';
import type { Scene } from './scene';
import type { Point } from './stage';
import { webOf } from './web';

interface Place extends Point {
  /** Core's revision of this place, once it has taken it. */
  readonly saved?: string | undefined;
}

/** Where a drag leaves the memories it moved, by key. */
export type Drop = ReadonlyMap<string, Point>;

/**
 * The memories shown away from the place the picture gives them: the one the pointer holds, those
 * it pulls along, and those left somewhere the picture does not know of yet.
 */
export class Moves {
  private readonly places = new Map<string, Place>();
  private pressed: { readonly key: string; readonly at: Point } | undefined;
  private motion: { readonly pull: Pull; readonly keys: readonly string[] } | undefined;

  shown(scene: Scene): ReadonlyMap<string, Point> {
    const shown = new Map<string, Point>(this.places);
    this.motion?.pull.places.forEach(({ x, y }, i) => {
      const key = this.motion!.keys[i]!;
      const node = scene.nodes[scene.index.get(key) ?? -1];
      if (shown.has(key) || !node || node.x !== x || node.y !== y) shown.set(key, { x, y });
    });
    if (this.pressed) shown.set(this.pressed.key, this.pressed.at);
    return shown;
  }

  /** Keeps a memory at `at`, where it is seen, while the pointer presses on it. */
  press(key: string, at: Point): void {
    this.pressed = { key, at: { x: at.x, y: at.y } };
  }

  /** Lets go of a memory that was only pressed. */
  release(): void {
    this.pressed = undefined;
  }

  /**
   * Begins to drag the pressed memory. `seen` has the memories that are on their way somewhere.
   * Returns where the hand has to be for the memory to be where it is.
   */
  start(scene: Scene, seen: ReadonlyMap<string, Point>): Point | undefined {
    const { pressed } = this;
    const held = pressed && scene.index.get(pressed.key);
    if (!pressed || held === undefined) return undefined;
    const underway = new Map<number, Underway>();
    const put = (key: string, at: Underway) => {
      const i = scene.index.get(key);
      if (i !== undefined) underway.set(i, at);
    };
    for (const [key, { x, y }] of seen) put(key, { x, y, vx: 0, vy: 0 });
    this.motion?.pull.places.forEach(({ x, y, vx, vy }, i) =>
      put(this.motion!.keys[i]!, { x, y, vx, vy }),
    );
    put(pressed.key, { ...pressed.at, vx: 0, vy: 0 });
    const web = webOf(scene, (i) => this.places.get(scene.nodes[i]!.key) ?? scene.nodes[i]!);
    const pull = new Pull(web, held, underway);
    this.motion = { pull, keys: scene.nodes.map(({ key }) => key) };
    this.pressed = undefined;
    return pull.grip;
  }

  drag(hand: Point): void {
    this.motion?.pull.move(hand);
  }

  drop(): Drop {
    const dropped = new Map<string, Point>();
    this.motion?.pull.drop().forEach((at, i) => dropped.set(this.motion!.keys[i]!, at));
    for (const [key, at] of dropped) this.places.set(key, at);
    return dropped;
  }

  /** Breaks a drag off: what it moved goes back. */
  cancel(): void {
    this.motion?.pull.cancel();
  }

  /** Moves what is on the move on by so many seconds. False when nothing moved. */
  advance(seconds: number): boolean {
    // A pressed memory holds everything up, so that it can be caught.
    if (!this.motion || this.pressed) return false;
    const going = this.motion.pull.advance(seconds);
    if (this.motion.pull.holding) return going;
    if (!going) this.motion = undefined;
    return true;
  }

  /** Shows at once where the movement leads. */
  skip(): void {
    this.motion?.pull.skip();
    if (!this.motion?.pull.holding) this.motion = undefined;
  }

  /** The memories a drag has set going. */
  get moving(): ReadonlySet<string> {
    const { pull, keys } = this.motion ?? {};
    return new Set([...(pull?.places.keys() ?? [])].map((i) => keys![i]!));
  }

  /**
   * Core's answer to a drop. Returns the memories that go back because Core did not take it, where
   * they are seen now.
   */
  answer(
    drop: Drop,
    saved: ReadonlyMap<string, GraphPosition> | undefined,
    scene: Scene,
  ): Map<string, Point> {
    const back = new Map<string, Point>();
    const shown = saved ? undefined : this.shown(scene);
    for (const [key, at] of drop) {
      // Dropped somewhere else since.
      if (this.places.get(key) !== at) continue;
      const taken = saved?.get(key);
      if (taken) this.places.set(key, { x: taken.x, y: taken.y, saved: taken.pin_revision });
      else {
        this.places.delete(key);
        back.set(key, shown?.get(key) ?? at);
      }
    }
    if (back.size && !this.motion?.pull.holding) this.motion = undefined;
    this.catchUp(scene);
    return back;
  }

  /** Forgets the places another picture has caught up with. */
  catchUp(scene: Scene): void {
    for (const [key, { saved }] of this.places) {
      const node = scene.nodes[scene.index.get(key) ?? -1];
      if (!node || (saved !== undefined && BigInt(saved) <= BigInt(node.pinRevision)))
        this.places.delete(key);
    }
  }
}
