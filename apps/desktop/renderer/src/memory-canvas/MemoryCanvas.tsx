import {
  useCallback,
  useEffect,
  useImperativeHandle,
  useLayoutEffect,
  useRef,
  useState,
} from 'react';
import type {
  KeyboardEvent as ReactKeyboardEvent,
  PointerEvent as ReactPointerEvent,
  Ref,
} from 'react';
import type { GraphPosition } from '@aura/contracts/generated';
import { still } from '../motion/still';
import { ballRadius } from './ball';
import {
  BLOCK,
  FOCUS_ZOOM,
  centerOn,
  fitPoints,
  toScreen,
  toWorld,
  zoomAbout,
  type Camera,
  type Size,
} from './camera';
import { Moves, type Drop } from './moves';
import type { Looking } from './page-state';
import type { CanvasInput } from './graph-display';
import { hitLink, hitNode, position, type ViewState } from './render';
import { neighbourInDirection, type Scene } from './scene';
import { Stage, type Look, type Point } from './stage';

export interface CanvasTarget {
  readonly node?: number | undefined;
  readonly link?: number | undefined;
}

export type CanvasCommand =
  | { readonly kind: 'fit' }
  | { readonly kind: 'focus'; readonly key: string }
  | { readonly kind: 'zoom'; readonly factor: number };

/** What a canvas shows as it is left, for the way into a project and back. */
export interface CanvasHandle {
  picture(): HTMLCanvasElement | undefined;
  /** Where a ball is in the window, and its radius, in CSS pixels. */
  ball(key: string): (Point & { readonly r: number }) | undefined;
}

export interface MemoryCanvasProps {
  readonly onInput?: (kind: CanvasInput) => void;
  readonly handle?: Ref<CanvasHandle> | undefined;
  /** Whether the memories light up one after another as the canvas opens. */
  readonly entrance: boolean;
  /** Whether the first memories may still come. */
  readonly loading: boolean;
  /** When that may begin at the earliest, by `performance.now()`. */
  readonly enterAfter?: number | undefined;
  readonly scene: Scene;
  readonly label: string;
  readonly selected: number | undefined;
  /** The chosen memory's key, which it keeps from picture to picture. */
  readonly chosen: string | undefined;
  readonly selectedLink: number | undefined;
  readonly matches: ReadonlySet<number> | undefined;
  readonly command: CanvasCommand | undefined;
  readonly onCommandHandled: (command: CanvasCommand) => void;
  readonly linkSource: string | undefined;
  readonly onLinkSource: (key: string | undefined) => void;
  readonly onSelect: (node: number | undefined) => void;
  readonly onSelectLink: (link: number | undefined) => void;
  readonly onActivate: (node: number) => void;
  /** Saves where a drag left memories; undefined when they were not saved. */
  readonly onPlace: (drop: Drop) => Promise<ReadonlyMap<string, GraphPosition> | undefined>;
  readonly onLink: (from: number, to: number) => void;
  readonly onRemoveLink: (link: number) => void;
  readonly onHideLink: (link: number) => void;
  readonly onUndo: () => void;
  readonly onHoverLink: (link: number | undefined, x: number, y: number) => void;
  readonly onContextMenu: (target: CanvasTarget, x: number, y: number) => void;
  /** Whether some memories stay out of view even at the smallest zoom. */
  readonly onClipped: (clipped: boolean) => void;
  /** The width at the right edge that a card lies over, in CSS pixels. */
  readonly covered: number;
  /** Where this canvas was looking when it was left; read once, as it opens. */
  readonly looking: Looking | undefined;
  readonly onLooking: (looking: Looking) => void;
}

type Gesture = { pointerId: number } & (
  | { kind: 'pan'; x: number; y: number; moved: boolean; at: number; speed: Point }
  | { kind: 'drag'; key: string; x: number; y: number; hand: Point | undefined }
  | { kind: 'link'; key: string }
);

const CLICK_SLOP = 4;

/** Room kept around the fitted picture for the balls, their names and the page's floating parts. */
const ROOM = { left: 72, right: 72, top: 112, bottom: 72 };

/** What a view that shows everything depends on. */
function outline(scene: Scene, { width, height }: Size): string {
  let [left, top, right, bottom] = [Infinity, Infinity, -Infinity, -Infinity];
  for (const { x, y } of scene.nodes) {
    left = Math.min(left, x);
    top = Math.min(top, y);
    right = Math.max(right, x);
    bottom = Math.max(bottom, y);
  }
  return [width, height, left, top, right, bottom].map(Math.round).join();
}

/** Where each memory is seen, for those that another picture puts somewhere else. */
function movedFrom(before: Scene, after: Scene, view: ViewState, { moving }: Moves) {
  const from = new Map<string, Point>();
  for (const node of after.nodes) {
    const i = before.index.get(node.key);
    if (i === undefined || moving.has(node.key)) continue;
    const { x, y } = position(before, view, i);
    if (Math.hypot(x - node.x, y - node.y) > 1) from.set(node.key, { x, y });
  }
  return from;
}

export function MemoryCanvas(props: MemoryCanvasProps) {
  const { scene, command, onCommandHandled, selected, covered, loading } = props;
  const [entrance] = useState(props.entrance);
  const host = useRef<HTMLDivElement>(null);
  const canvas = useRef<HTMLCanvasElement>(null);
  const lines = useRef<HTMLCanvasElement>(null);
  const lights = useRef<HTMLCanvasElement>(null);
  const [stage] = useState(() => {
    const stage = new Stage();
    if (props.entrance) stage.hold();
    return stage;
  });
  const { invalidate } = stage;
  const [left] = useState(props.looking);
  const opened = useRef(false);
  const lit = useRef(false);
  // Until the user moves the view it keeps showing everything.
  const untouched = useRef(!left || left.fitted !== undefined);
  const fitted = useRef(left?.fitted);
  // The chosen memory the view has been moved for, so that it is not moved again and again.
  const brought = useRef(left?.chosen);
  const gesture = useRef<Gesture | undefined>(undefined);
  const fitDue = useRef(false);
  const [moves] = useState(() => new Moves());
  const pointer = useRef<Point | undefined>(undefined);
  const hover = useRef<CanvasTarget>({});
  const [size, setSize] = useState({ width: 0, height: 0 });
  const latest = useRef(props);

  useEffect(
    () => () => {
      if (gesture.current) latest.current.onInput?.('release');
    },
    [],
  );

  /** A memory that was only pressed, or whose drag was broken off, goes on to its place. */
  const letGo = ({ key, hand }: Extract<Gesture, { kind: 'drag' }>) => {
    const { scene } = latest.current;
    const from = moves.shown(scene).get(key);
    if (hand) moves.cancel();
    else moves.release();
    if (still()) moves.skip();
    const to = moves.shown(scene).get(key) ?? scene.nodes[scene.index.get(key) ?? -1];
    if (from && to && !moves.moving.has(key) && Math.hypot(from.x - to.x, from.y - to.y) > 1)
      stage.settle(new Map([[key, from]]), 1);
  };

  useLayoutEffect(() => {
    const before = latest.current.scene;
    if (before !== props.scene) {
      if (hover.current.link !== undefined) props.onHoverLink(undefined, 0, 0);
      hover.current = {};
      const view = stage.state();
      stage.forgetFrame();
      if (view) stage.settle(movedFrom(before, props.scene, view, moves), props.scene.nodes.length);
      moves.catchUp(props.scene);
      const current = gesture.current;
      if (current && 'key' in current && !props.scene.index.has(current.key)) {
        gesture.current = undefined;
        props.onInput?.('release');
        if (current.kind === 'drag') letGo(current);
      }
    }
    latest.current = props;
  });

  const look = useCallback((): Look => {
    const current = latest.current;
    const source = gesture.current?.kind === 'link' ? gesture.current.key : current.linkSource;
    const from = source === undefined ? undefined : current.scene.index.get(source);
    return {
      scene: current.scene,
      dragged: moves.shown(current.scene),
      advance: (seconds) => moves.advance(seconds),
      view: {
        selected: current.selected,
        selectedLink: current.selectedLink,
        hovered: hover.current.node,
        hoveredLink: hover.current.link,
        matches: current.matches,
        preview: from !== undefined && pointer.current ? { from, ...pointer.current } : undefined,
      },
    };
  }, [moves]);

  useLayoutEffect(
    () => stage.attach(host.current!, [lines.current!, lights.current!, canvas.current!], look),
    [stage, look],
  );
  useImperativeHandle(
    props.handle,
    () => ({
      picture: () => stage.picture(),
      ball: (key) => {
        const { scene } = latest.current;
        const view = stage.state();
        const i = scene.index.get(key);
        if (!view || i === undefined) return undefined;
        const { x, y } = position(scene, view, i);
        const { camera } = stage;
        return {
          ...toScreen(camera, x, y),
          r: ballRadius(scene.nodes[i]!, camera.zoom) * BLOCK,
        };
      },
    }),
    [stage],
  );

  useLayoutEffect(() => {
    const element = host.current;
    if (!element) return;
    const measure = () => setSize({ width: element.clientWidth, height: element.clientHeight });
    measure();
    if (typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    return () => observer.disconnect();
  }, []);

  useLayoutEffect(() => stage.resize(size), [stage, size]);

  /** Tells the page where this canvas is looking, for when it is opened again. */
  const note = useCallback(() => {
    const { heading } = stage;
    const { x, y } = toWorld(heading, size.width / 2, size.height / 2);
    latest.current.onLooking({
      middle: { x, y, zoom: heading.zoom },
      fitted: untouched.current ? fitted.current : undefined,
      chosen: brought.current,
    });
  }, [stage, size]);

  const fit = useCallback(
    (how: 'glide' | 'jump') => {
      const current = latest.current;
      const right = ROOM.right + current.covered;
      const result = fitPoints(current.scene.nodes, size, { ...ROOM, right });
      if (!result) return;
      untouched.current = true;
      fitted.current = outline(current.scene, size);
      current.onClipped(result.clipped);
      if (how === 'jump') stage.jump(result.camera);
      else stage.glideTo(result.camera);
      note();
    },
    [stage, size, note],
  );

  useEffect(() => {
    if (scene.nodes.length && size.width) {
      const due = untouched.current && fitted.current !== outline(scene, size);
      // Nothing moves from under a hand that holds the canvas or a memory.
      if (due && gesture.current) fitDue.current = true;
      else if (due) fit(opened.current ? 'glide' : 'jump');
      else if (!opened.current && left) {
        const { x, y, zoom } = left.middle;
        stage.jump(centerOn({ x: 0, y: 0, zoom }, size, x, y));
      }
      opened.current = true;
    }
    if (size.width && !lit.current && (scene.nodes.length || !loading)) {
      lit.current = true;
      if (entrance) stage.enter(latest.current.enterAfter);
    }
    invalidate();
  }, [scene, size, fit, stage, left, invalidate, loading, entrance]);

  /** A view the user asked for; it stays until they ask for another. */
  const go = useCallback(
    (camera: Camera, how: 'glide' | 'jump' = 'glide') => {
      untouched.current = false;
      if (how === 'jump') stage.jump(camera);
      else stage.glideTo(camera);
      note();
    },
    [stage, note],
  );
  const zoomBy = useCallback(
    (factor: number) =>
      go(zoomAbout(stage.heading, factor, { x: size.width / 2, y: size.height / 2 })),
    [go, stage, size],
  );

  const handled = useRef<CanvasCommand | undefined>(undefined);
  useEffect(() => {
    if (!command || handled.current === command || size.width === 0) return;
    handled.current = command;
    if (command.kind === 'fit') {
      fit('glide');
    } else if (command.kind === 'zoom') {
      zoomBy(command.factor);
    } else {
      const i = scene.index.get(command.key);
      const node = i === undefined ? undefined : scene.nodes[i];
      if (node) {
        const zoom = Math.max(stage.heading.zoom, FOCUS_ZOOM);
        // The middle of the canvas, or of what a card leaves free when it reaches the middle.
        const free = size.width - covered;
        const width = free < size.width / 2 + 90 ? free : size.width;
        go(centerOn({ x: 0, y: 0, zoom }, { ...size, width }, node.x, node.y));
      }
    }
    onCommandHandled(command);
  }, [command, onCommandHandled, scene, size, covered, stage, fit, go, zoomBy]);

  useEffect(invalidate, [
    selected,
    props.selectedLink,
    props.matches,
    props.linkSource,
    invalidate,
  ]);

  // A newly chosen memory near the edge, or under the card that just opened, comes into the open.
  // It waits for the second press of a double click, which is aimed at where the memory was.
  const { chosen } = props;
  const present = selected !== undefined && size.width > 0;
  useEffect(() => {
    if (chosen === undefined) brought.current = undefined;
    if (!present || chosen === undefined || brought.current === chosen) return;
    const timer = window.setTimeout(() => {
      const { scene, covered } = latest.current;
      const node = scene.nodes[scene.index.get(chosen) ?? -1];
      if (!node) return;
      brought.current = chosen;
      note();
      if (gesture.current) return;
      const at = toScreen(stage.heading, node.x, node.y);
      const into = (value: number, low: number, high: number) =>
        value < low ? low + 100 - value : value > high ? high - 100 - value : 0;
      const x = into(at.x, 24, Math.max(120, size.width - covered - 24));
      const y = into(at.y, 24, size.height - 44);
      const { heading } = stage;
      if (x || y) go({ ...heading, x: heading.x + x, y: heading.y + y });
    }, 260);
    return () => window.clearTimeout(timer);
  }, [chosen, present, size, stage, go, note]);

  useEffect(() => {
    const element = host.current;
    if (!element) return;
    const wheel = (event: WheelEvent) => {
      event.preventDefault();
      latest.current.onInput?.('wheel');
      const box = element.getBoundingClientRect();
      const anchor = { x: event.clientX - box.left, y: event.clientY - box.top };
      const { heading } = stage;
      const factor = Math.exp(-Math.max(-60, Math.min(60, event.deltaY)) * 0.004);
      go(
        event.shiftKey
          ? { ...heading, x: heading.x - event.deltaY }
          : zoomAbout(heading, factor, anchor),
      );
    };
    element.addEventListener('wheel', wheel, { passive: false });
    return () => element.removeEventListener('wheel', wheel);
  }, [stage, go]);

  const local = (event: { clientX: number; clientY: number }) => {
    const box = canvas.current!.getBoundingClientRect();
    return { x: event.clientX - box.left, y: event.clientY - box.top };
  };

  const nodeAt = (at: Point) => {
    const view = stage.state();
    return view && hitNode(latest.current.scene, view, stage.frame, at.x, at.y);
  };
  const linkAt = (at: Point) => {
    const view = stage.state();
    return view && hitLink(latest.current.scene, view, stage.frame, at.x, at.y);
  };
  const targetAt = (at: Point): CanvasTarget => {
    const node = nodeAt(at);
    return { node, link: node === undefined ? linkAt(at) : undefined };
  };

  const onPointerDown = (event: ReactPointerEvent<HTMLCanvasElement>) => {
    if (event.button !== 0 || gesture.current) return;
    const at = local(event);
    const current = latest.current;
    const node = nodeAt(at);
    const target = node === undefined ? undefined : current.scene.nodes[node];
    stage.jump(stage.camera);
    event.currentTarget.setPointerCapture(event.pointerId);
    if (current.linkSource !== undefined) {
      const from = current.scene.index.get(current.linkSource);
      if (from !== undefined && node !== undefined && node !== from) current.onLink(from, node);
      current.onLinkSource(undefined);
      return;
    }
    current.onInput?.('press');
    if (target && event.altKey) {
      gesture.current = { kind: 'link', key: target.key, pointerId: event.pointerId };
    } else if (target && node !== undefined) {
      // Where it is seen, which on its way to another place is not where the picture has it.
      const view = stage.state();
      moves.press(target.key, view ? position(current.scene, view, node) : target);
      gesture.current = {
        kind: 'drag',
        key: target.key,
        pointerId: event.pointerId,
        x: at.x,
        y: at.y,
        hand: undefined,
      };
    } else {
      gesture.current = {
        kind: 'pan',
        pointerId: event.pointerId,
        x: at.x,
        y: at.y,
        moved: false,
        at: event.timeStamp,
        speed: { x: 0, y: 0 },
      };
    }
  };

  const onPointerMove = (event: ReactPointerEvent<HTMLCanvasElement>) => {
    const current = gesture.current;
    if (current && current.pointerId !== event.pointerId) return;
    const at = local(event);
    pointer.current = at;
    if (current?.kind === 'pan') {
      current.moved ||= Math.hypot(at.x - current.x, at.y - current.y) > CLICK_SLOP;
      if (current.moved) {
        const { camera } = stage;
        const by = { x: at.x - current.x, y: at.y - current.y };
        go({ ...camera, x: camera.x + by.x, y: camera.y + by.y }, 'jump');
        // The hand's speed over its last few moves.
        const ms = Math.max(1, event.timeStamp - current.at);
        const { speed } = current;
        current.speed = {
          x: speed.x * 0.7 + (by.x / ms) * 300,
          y: speed.y * 0.7 + (by.y / ms) * 300,
        };
        current.x = at.x;
        current.y = at.y;
        current.at = event.timeStamp;
      }
    } else if (current?.kind === 'drag') {
      if (!current.hand && Math.hypot(at.x - current.x, at.y - current.y) > CLICK_SLOP) {
        untouched.current = false;
        const { scene } = latest.current;
        const grip = moves.start(scene, stage.underway(scene));
        const from = toWorld(stage.camera, current.x, current.y);
        if (grip) current.hand = { x: grip.x - from.x, y: grip.y - from.y };
      }
      if (current.hand) {
        const world = toWorld(stage.camera, at.x, at.y);
        moves.drag({ x: world.x + current.hand.x, y: world.y + current.hand.y });
        if (still()) moves.skip();
      }
    } else if (!current) {
      const { node, link } = targetAt(at);
      if (node !== hover.current.node || link !== hover.current.link) {
        hover.current = { node, link };
        event.currentTarget.dataset.over = node !== undefined || link !== undefined ? 'some' : '';
        latest.current.onHoverLink(link, event.clientX, event.clientY);
      }
    }
    invalidate();
  };

  const onPointerUp = (event: ReactPointerEvent<HTMLCanvasElement>) => {
    const current = gesture.current;
    if (!current || current.pointerId !== event.pointerId) return;
    gesture.current = undefined;
    latest.current.onInput?.('release');
    const at = local(event);
    const live = latest.current;
    if (current.kind === 'link') {
      const from = live.scene.index.get(current.key);
      const node = nodeAt(at);
      if (from !== undefined && node !== undefined && node !== from) live.onLink(from, node);
    } else if (current.kind === 'drag') {
      if (current.hand) {
        // Where the hand got to since the last frame.
        moves.advance(1 / 60);
        const drop = moves.drop();
        if (still()) moves.skip();
        if (drop.size)
          void live.onPlace(drop).then((saved) => {
            const back = moves.answer(drop, saved, latest.current.scene);
            stage.settle(back, back.size);
            invalidate();
          });
      } else {
        letGo(current);
        live.onSelect(live.scene.index.get(current.key));
      }
    } else if (current.moved) {
      // A hand that stopped before it let go leaves the view where it is.
      if (event.timeStamp - current.at < 60) stage.throw(current.speed);
    } else {
      const link = linkAt(at);
      if (link !== undefined) live.onSelectLink(link);
      else live.onSelect(undefined);
    }
    fitIfDue();
    note();
    invalidate();
  };

  const fitIfDue = () => {
    if (fitDue.current && untouched.current) fit('glide');
    fitDue.current = false;
  };

  const cancelGesture = (event: ReactPointerEvent<HTMLCanvasElement>) => {
    const current = gesture.current;
    if (current && current.pointerId !== event.pointerId) return;
    gesture.current = undefined;
    if (current) latest.current.onInput?.('release');
    if (current?.kind === 'drag') letGo(current);
    fitIfDue();
    pointer.current = undefined;
    latest.current.onLinkSource(undefined);
    invalidate();
  };

  const onKeyDown = (event: ReactKeyboardEvent<HTMLCanvasElement>) => {
    const current = latest.current;
    const arrows: Record<string, [number, number]> = {
      ArrowLeft: [-1, 0],
      ArrowRight: [1, 0],
      ArrowUp: [0, -1],
      ArrowDown: [0, 1],
    };
    const direction = arrows[event.key];
    const key = event.key.toLowerCase();
    if (direction) {
      event.preventDefault();
      const next =
        current.selected === undefined
          ? nearestToCentre()
          : neighbourInDirection(current.scene, current.selected, direction[0], direction[1]);
      if (next !== undefined) current.onSelect(next);
    } else if (event.key === 'Enter' && current.selected !== undefined) {
      current.onActivate(current.selected);
    } else if (event.key === 'Escape') {
      const drawingLink = gesture.current?.kind === 'link';
      if (drawingLink) {
        gesture.current = undefined;
        pointer.current = undefined;
      }
      if (drawingLink || current.linkSource !== undefined) current.onLinkSource(undefined);
      else current.onSelect(undefined);
    } else if (key === 'z' && (event.ctrlKey || event.metaKey)) {
      event.preventDefault();
      current.onUndo();
    } else if (event.ctrlKey || event.metaKey || event.altKey) {
      return;
    } else if (key === 'l' && current.selected !== undefined) {
      const node = current.scene.nodes[current.selected];
      if (node && node.node.id.kind !== 'workspace') current.onLinkSource(node.key);
    } else if (
      (event.key === 'Delete' || event.key === 'Backspace') &&
      current.selectedLink !== undefined
    ) {
      if (current.scene.links[current.selectedLink]?.wikilink)
        current.onRemoveLink(current.selectedLink);
    } else if (key === 'h' && current.selectedLink !== undefined) {
      if (current.scene.links[current.selectedLink]?.automatic)
        current.onHideLink(current.selectedLink);
    } else if (event.key === '+' || event.key === '=') {
      zoomBy(1.25);
    } else if (event.key === '-') {
      zoomBy(0.8);
    } else if (event.key === '0') {
      fit('glide');
    } else {
      return;
    }
    invalidate();
  };

  const nearestToCentre = () => {
    const centre = toWorld(stage.camera, size.width / 2, size.height / 2);
    let best: number | undefined;
    let distance = Infinity;
    latest.current.scene.nodes.forEach((node, i) => {
      const d = Math.hypot(node.x - centre.x, node.y - centre.y);
      if (d < distance) {
        distance = d;
        best = i;
      }
    });
    return best;
  };

  return (
    <div ref={host} className="memory-canvas-host">
      <canvas ref={lines} className="memory-canvas-layer" aria-hidden="true" />
      <canvas ref={lights} className="memory-canvas-layer" aria-hidden="true" />
      <canvas
        ref={canvas}
        className="memory-canvas"
        tabIndex={0}
        role="application"
        aria-label={props.label}
        aria-describedby="memory-canvas-keys"
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
        onPointerCancel={cancelGesture}
        onLostPointerCapture={cancelGesture}
        onPointerLeave={() => {
          pointer.current = undefined;
          if (hover.current.node !== undefined || hover.current.link !== undefined) {
            hover.current = {};
            latest.current.onHoverLink(undefined, 0, 0);
            invalidate();
          }
        }}
        onDoubleClick={(event) => {
          const node = nodeAt(local(event));
          if (node !== undefined) latest.current.onActivate(node);
        }}
        onContextMenu={(event) => {
          event.preventDefault();
          const { node, link } = targetAt(local(event));
          if (node !== undefined) latest.current.onSelect(node);
          else if (link !== undefined) latest.current.onSelectLink(link);
          latest.current.onContextMenu({ node, link }, event.clientX, event.clientY);
        }}
        onKeyDown={onKeyDown}
      />
      {props.linkSource !== undefined ? (
        <p className="memory-canvas-mode" role="status">
          点击另一条记忆连线，按 Esc 取消
        </p>
      ) : null}
    </div>
  );
}
