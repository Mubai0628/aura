import { act, cleanup, render } from '@testing-library/react';
import { useCallback, useRef, useState } from 'react';
import { afterEach, expect, test, vi } from 'vitest';
import {
  clearSessionViewportMemory,
  readSessionViewportMemory,
  writeSessionViewportMemory,
} from './session-viewport-memory';
import { useConversationScroll } from './useConversationScroll';

afterEach(() => {
  cleanup();
  clearSessionViewportMemory();
});

function Harness({
  session,
  version,
  runtime = 'run_1',
}: {
  session: string;
  version: string;
  runtime?: string;
}) {
  const ref = useRef<HTMLDivElement>(null);
  useConversationScroll(ref, session, runtime, version);
  return <div ref={ref} data-testid="viewport" />;
}

/** A viewport `client` px high (400 unless said) over `height` px of content, clamped like a real one. */
function measure(element: HTMLElement, height: number, client = 400) {
  let top = 0;
  Object.defineProperty(element, 'scrollHeight', { configurable: true, get: () => height });
  Object.defineProperty(element, 'clientHeight', { configurable: true, get: () => client });
  Object.defineProperty(element, 'scrollTop', {
    configurable: true,
    get: () => top,
    set: (value: number) => {
      top = Math.max(0, Math.min(value, height - client));
    },
  });
}

/** Stands in for ResizeObserver; `grown()` tells the latest observer that something changed size. */
function observeResizes() {
  const observers: (() => void)[] = [];
  class Observer {
    constructor(callback: () => void) {
      observers.push(callback);
    }
    observe(): void {
      /* the test says when something changed size */
    }
    disconnect(): void {
      /* nothing to release */
    }
  }
  vi.stubGlobal('ResizeObserver', Observer);
  return { grown: () => observers.at(-1)?.() };
}

function scrollTo(element: HTMLElement, top: number) {
  element.scrollTop = top;
  element.dispatchEvent(new Event('scroll'));
}

test('switching back within the same runtime restores position, while restart opens at bottom', () => {
  const { getByTestId, rerender } = render(
    <Harness session="ses_a" version="a1" runtime="run_1" />,
  );
  const viewport = getByTestId('viewport');
  measure(viewport, 5000);
  rerender(<Harness session="ses_a" version="a2" runtime="run_1" />);
  expect(viewport.scrollTop).toBe(4600);
  // The reader scrolls up in the first conversation, then switches to another conversation.
  scrollTo(viewport, 1200);
  rerender(<Harness session="ses_b" version="b1" runtime="run_1" />);
  expect(viewport.scrollTop).toBe(4600);
  // Back to ses_a within the same runtime: restores 1200 instead of jumping to bottom.
  rerender(<Harness session="ses_a" version="a2" runtime="run_1" />);
  expect(viewport.scrollTop).toBe(1200);
  // After restart (new Core runtime instance): reopens at the newest message at the bottom.
  rerender(<Harness session="ses_a" version="a2" runtime="run_2" />);
  expect(viewport.scrollTop).toBe(4600);
});

/** The wheel turned up, and the first frames of its smooth scroll: a few pixels from the end. */
function wheelUp(element: HTMLElement, top: number) {
  element.dispatchEvent(new WheelEvent('wheel', { deltaY: -100 }));
  scrollTo(element, top);
}

// Scrolling up from the end counted as following until the reader was 90 px up, so new output
// pulled them back to the end while the wheel was still turning: the view flashed and stuck.
test('a wheel turned up at the end stops following at once, and the end is followed again', () => {
  const { getByTestId, rerender } = render(<Harness session="ses_a" version="a1" />);
  const viewport = getByTestId('viewport');
  measure(viewport, 5000);
  rerender(<Harness session="ses_a" version="a2" />);
  expect(viewport.scrollTop).toBe(4600);
  act(() => wheelUp(viewport, 4570));
  rerender(<Harness session="ses_a" version="a3" />);
  expect(viewport.scrollTop).toBe(4570);
  // Back down at the end, new output is followed again.
  act(() => scrollTo(viewport, 4600));
  measure(viewport, 5100);
  rerender(<Harness session="ses_a" version="a4" />);
  expect(viewport.scrollTop).toBe(4700);
});

test('content growing while the reader scrolls up does not pull them back', () => {
  const { grown } = observeResizes();
  try {
    const { getByTestId, rerender } = render(<Harness session="ses_a" version="a1" />);
    const viewport = getByTestId('viewport');
    measure(viewport, 5000);
    rerender(<Harness session="ses_a" version="a2" />);
    act(() => wheelUp(viewport, 4570));
    act(grown);
    expect(viewport.scrollTop).toBe(4570);
  } finally {
    vi.unstubAllGlobals();
  }
});

test('an image above the reader moving the native scroll anchor is not a scroll toward the end', () => {
  const { grown } = observeResizes();
  try {
    const { getByTestId, rerender } = render(<Harness session="ses_a" version="a1" />);
    const viewport = getByTestId('viewport');
    measure(viewport, 5000);
    rerender(<Harness session="ses_a" version="a2" />);
    act(() => wheelUp(viewport, 4550));
    // The browser preserves the bottom gap when a picture above gains 310 px.
    measure(viewport, 5310);
    act(() => scrollTo(viewport, 4860));
    act(grown);
    expect(viewport.scrollTop).toBe(4860);
    act(() => scrollTo(viewport, 4900));
    act(grown);
    expect(viewport.scrollTop).toBe(4910);
  } finally {
    vi.unstubAllGlobals();
  }
});

test('scrolling away without a wheel cancels a dock glide, including its pending frame', () => {
  const { grown } = observeResizes();
  let next: FrameRequestCallback | undefined;
  vi.stubGlobal('matchMedia', () => ({ matches: false }));
  vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) => {
    next = callback;
    return 1;
  });
  try {
    const { getByTestId, rerender } = render(<Reader version="a1" />);
    const viewport = getByTestId('viewport');
    measure(viewport, 5000);
    rerender(<Reader version="a2" />);
    expect(viewport.scrollTop).toBe(4600);
    // A card arrives. The first frame advances, then a scrollbar drag moves up.
    viewport.style.paddingBottom = '110px';
    measure(viewport, 5110);
    viewport.scrollTop = 4600;
    act(grown);
    act(() => next?.(performance.now() + 17));
    expect(viewport.scrollTop).toBeGreaterThan(4600);
    act(() => scrollTo(viewport, 4430));
    act(() => next?.(performance.now() + 34));
    act(grown);
    expect(viewport.scrollTop).toBe(4430);
    expect(viewport.dataset.away).toBe('true');
  } finally {
    vi.unstubAllGlobals();
  }
});

test('within a conversation, reading older messages is not interrupted by new output', () => {
  const { getByTestId, rerender } = render(<Harness session="ses_a" version="a1" />);
  const viewport = getByTestId('viewport');
  measure(viewport, 5000);
  rerender(<Harness session="ses_a" version="a2" />);
  scrollTo(viewport, 1000);
  rerender(<Harness session="ses_a" version="a3" />);
  expect(viewport.scrollTop).toBe(1000);
});

function Reader({ version }: { version: string }) {
  const ref = useRef<HTMLDivElement>(null);
  const { away, hasNew, follow, stopFollowing } = useConversationScroll(
    ref,
    'ses_a',
    'run_1',
    version,
  );
  return (
    <div ref={ref} data-testid="viewport" data-away={String(away)} data-new={String(hasNew)}>
      <button type="button" onClick={follow}>
        follow
      </button>
      {/* What reading in older messages does first. */}
      <button type="button" onClick={stopFollowing}>
        older
      </button>
    </div>
  );
}

// A conversation shorter than its window showed the way back to the latest message: a wheel turned
// up, or older messages read in, stopped following although nothing was below, and the next output
// marked the button.
test('a conversation that fits its window never offers the way back', () => {
  const { getByTestId, getByText, rerender } = render(<Reader version="a1" />);
  const viewport = getByTestId('viewport');
  measure(viewport, 300);
  rerender(<Reader version="a2" />);
  act(() => {
    viewport.dispatchEvent(new WheelEvent('wheel', { deltaY: -100 }));
  });
  rerender(<Reader version="a3" />);
  expect(viewport.dataset.new).toBe('false');
  expect(viewport.dataset.away).toBe('false');
  // Older messages read in while it all fits; output that then outgrows the window is followed.
  act(() => getByText('older').click());
  measure(viewport, 900);
  rerender(<Reader version="a4" />);
  expect(viewport.scrollTop).toBe(500);
  expect(viewport.dataset.new).toBe('false');
});

test('a window grown to hold the whole conversation drops the way back', () => {
  const { grown } = observeResizes();
  try {
    const { getByTestId, rerender } = render(<Reader version="a1" />);
    const viewport = getByTestId('viewport');
    measure(viewport, 900);
    rerender(<Reader version="a2" />);
    act(() => scrollTo(viewport, 100));
    rerender(<Reader version="a3" />);
    expect(viewport.dataset.away).toBe('true');
    expect(viewport.dataset.new).toBe('true');
    measure(viewport, 900, 1000);
    act(grown);
    expect(viewport.dataset.away).toBe('false');
    expect(viewport.dataset.new).toBe('false');
  } finally {
    vi.unstubAllGlobals();
  }
});

// The way back to the latest message is offered whenever some of the conversation is below the
// window, new content or not; new content while away adds its dot.
test('reading above the end offers the way back, and new content marks it', () => {
  const { getByTestId, getByText, rerender } = render(<Reader version="a1" />);
  const viewport = getByTestId('viewport');
  measure(viewport, 5000);
  rerender(<Reader version="a2" />);
  expect(viewport.dataset.away).toBe('false');
  // A few pixels short of the end is still the end.
  act(() => scrollTo(viewport, 4590));
  expect(viewport.dataset.away).toBe('false');
  act(() => scrollTo(viewport, 3000));
  expect(viewport.dataset.away).toBe('true');
  expect(viewport.dataset.new).toBe('false');
  rerender(<Reader version="a3" />);
  expect(viewport.dataset.new).toBe('true');
  act(() => getByText('follow').click());
  expect(viewport.scrollTop).toBe(4600);
  expect(viewport.dataset.away).toBe('false');
  expect(viewport.dataset.new).toBe('false');
});

// Putting the conversation at its end reports a scroll a frame later. By then a card may have
// taken room below; that is no reader who left the end.
test('a card that comes before the last scroll is reported keeps a follower at the end', () => {
  const { grown } = observeResizes();
  try {
    const { getByTestId, rerender } = render(<Reader version="a1" />);
    const viewport = getByTestId('viewport');
    measure(viewport, 5000);
    rerender(<Reader version="a2" />);
    measure(viewport, 5200);
    act(() => scrollTo(viewport, 4600));
    expect(viewport.dataset.away).toBe('false');
    act(grown);
    expect(viewport.scrollTop).toBe(4800);
  } finally {
    vi.unstubAllGlobals();
  }
});

test('a follower a little above the end is taken to it, and the way back goes', () => {
  const { grown } = observeResizes();
  try {
    const { getByTestId, rerender } = render(<Reader version="a1" />);
    const viewport = getByTestId('viewport');
    measure(viewport, 5000);
    rerender(<Reader version="a2" />);
    act(() => scrollTo(viewport, 4550));
    expect(viewport.dataset.away).toBe('true');
    act(grown);
    expect(viewport.scrollTop).toBe(4600);
    expect(viewport.dataset.away).toBe('false');
  } finally {
    vi.unstubAllGlobals();
  }
});

test('contentVersion updates do not tear down and recreate ResizeObserver', () => {
  let created = 0;
  let disconnected = 0;
  class CountingObserver {
    constructor() {
      created += 1;
    }
    observe(): void {
      /* noop */
    }
    disconnect(): void {
      disconnected += 1;
    }
  }
  vi.stubGlobal('ResizeObserver', CountingObserver);
  try {
    const { rerender } = render(<Harness session="ses_stable" version="v1" />);
    expect(created).toBe(1);
    expect(disconnected).toBe(0);
    rerender(<Harness session="ses_stable" version="v2" />);
    rerender(<Harness session="ses_stable" version="v3" />);
    expect(created).toBe(1);
    expect(disconnected).toBe(0);
  } finally {
    vi.unstubAllGlobals();
  }
});

test('stopForEdit holds scroll position even when content briefly fits and follow snaps without WAAPI glide', () => {
  const { grown } = observeResizes();
  function InteractiveHarness({ version }: { version: string }) {
    const ref = useRef<HTMLDivElement>(null);
    const { stopForEdit, follow, isFollowing } = useConversationScroll(
      ref,
      'ses_hold',
      'run_1',
      version,
    );
    return (
      <>
        <div ref={ref} data-testid="viewport" data-following={String(isFollowing())} />
        <button type="button" onClick={stopForEdit}>
          hold
        </button>
        <button type="button" onClick={follow}>
          follow
        </button>
      </>
    );
  }

  const animateSpy = vi.fn(() => ({ cancel: vi.fn(), finished: Promise.resolve() }));
  const { getByTestId, getByRole, rerender } = render(<InteractiveHarness version="v1" />);
  const viewport = getByTestId('viewport');
  const child = document.createElement('div');
  child.animate = animateSpy as unknown as typeof child.animate;
  viewport.appendChild(child);

  try {
    measure(viewport, 400, 400);
    rerender(<InteractiveHarness version="v2" />);
    act(() => getByRole('button', { name: 'hold' }).click());

    // Even when content temporarily does not overflow, manualHold prevents snapping to the end.
    measure(viewport, 1200, 400);
    viewport.scrollTop = 100;
    act(grown);
    expect(viewport.scrollTop).toBe(100);

    // Calling follow() snaps to end and syncs endGlide room/place so a subsequent shrink does not spawn WAAPI glide.
    viewport.style.paddingBottom = '260px';
    act(() => getByRole('button', { name: 'follow' }).click());
    expect(viewport.scrollTop).toBe(800);
    viewport.style.paddingBottom = '160px';
    measure(viewport, 1100, 400);
    act(grown);
    expect(animateSpy).not.toHaveBeenCalled();
  } finally {
    vi.unstubAllGlobals();
  }
});

test('composer auto-resize snaps scrollTop immediately instead of starting a delayed dock-card glide', () => {
  const { grown } = observeResizes();
  const canvas = document.createElement('div');
  const composer = document.createElement('div');
  composer.className = 'composer';
  composer.dataset.resizing = 'true';
  canvas.appendChild(composer);
  document.body.appendChild(canvas);
  try {
    const { getByTestId, rerender } = render(<Harness session="ses_resize" version="v1" />, {
      container: canvas,
    });
    const viewport = getByTestId('viewport');
    viewport.style.paddingBottom = '100px';
    measure(viewport, 1000, 400);
    rerender(<Harness session="ses_resize" version="v2" />);
    expect(viewport.scrollTop).toBe(600);

    // Expanding composer increases paddingBottom by +40px (>= CARD=24px).
    // With data-resizing="true" it must snap synchronously rather than starting end-glide.
    viewport.style.paddingBottom = '140px';
    measure(viewport, 1040, 400);
    act(grown);
    expect(viewport.scrollTop).toBe(640);
  } finally {
    canvas.remove();
    vi.unstubAllGlobals();
  }
});

/** Mocks an ancestor viewport whose turns sit at fixed 200px slots so rect queries reflect scrollTop. */
function measureTurns(viewport: HTMLElement, turnCount: number, turnHeight = 200, client = 400) {
  const height = turnCount * turnHeight;
  measure(viewport, height, client);
  viewport.getBoundingClientRect = () =>
    ({ top: 0, bottom: client, left: 0, right: 800, width: 800, height: client }) as DOMRect;
  const turns = Array.from(viewport.querySelectorAll<HTMLElement>('.agent-turn'));
  turns.forEach((el, idx) => {
    el.getBoundingClientRect = () => {
      const top = idx * turnHeight - viewport.scrollTop;
      return {
        top,
        bottom: top + turnHeight,
        left: 0,
        right: 800,
        width: 800,
        height: turnHeight,
      } as DOMRect;
    };
  });
}

function AncestorChild({
  viewportRef,
  viewportElement,
  session,
  version,
  turnIds,
  hasNewerTurns = false,
}: {
  viewportRef: React.RefObject<HTMLDivElement | null>;
  viewportElement?: HTMLDivElement | null | undefined;
  session: string;
  version: string;
  turnIds: readonly string[];
  hasNewerTurns?: boolean;
}) {
  useConversationScroll(
    viewportRef,
    session,
    'run_1',
    version,
    false,
    hasNewerTurns,
    undefined,
    viewportElement,
  );
  return (
    <>
      {turnIds.map((id) => (
        <section key={id} className="agent-turn" data-turn-id={id} />
      ))}
    </>
  );
}

function AncestorHarness({
  session,
  version,
  turnIds,
  hasNewerTurns = false,
  passElement = true,
  onViewport,
}: {
  session: string;
  version: string;
  turnIds: readonly string[];
  hasNewerTurns?: boolean;
  passElement?: boolean;
  onViewport?: (el: HTMLDivElement | null) => void;
}) {
  const viewportRef = useRef<HTMLDivElement>(null);
  const [viewportElement, setViewportElement] = useState<HTMLDivElement | null>(null);
  const attach = useCallback(
    (node: HTMLDivElement | null) => {
      viewportRef.current = node;
      if (node) measureTurns(node, turnIds.length);
      onViewport?.(node);
      if (passElement) setViewportElement(node);
    },
    [onViewport, passElement, turnIds.length],
  );
  return (
    <div ref={attach} data-testid="viewport">
      <AncestorChild
        viewportRef={viewportRef}
        viewportElement={passElement ? viewportElement : undefined}
        session={session}
        version={version}
        turnIds={turnIds}
        hasNewerTurns={hasNewerTurns}
      />
    </div>
  );
}

test('ancestor-ref remount restores mid-history anchor before paint with zero drift across switches', () => {
  const { grown } = observeResizes();
  const turnsA = Array.from({ length: 10 }, (_, i) => `t-${i + 1}`);
  const turnsB = Array.from({ length: 8 }, (_, i) => `b-${i + 1}`);
  // t-5 starts at docY=800; offset=-120 means scrollTop=920.
  writeSessionViewportMemory('ses_a', {
    runtimeInstanceId: 'run_1',
    following: false,
    anchorTurnId: 't-5',
    anchorViewportOffset: -120,
    scrollTop: 920,
  });
  let observedTopBeforeRO: number | undefined;
  try {
    const view = render(
      <AncestorHarness
        key="ses_a"
        session="ses_a"
        version="a1"
        turnIds={turnsA}
        hasNewerTurns
        onViewport={(el) => {
          if (el) observedTopBeforeRO = el.scrollTop;
        }}
      />,
    );
    // Attach callback runs before child pre-paint re-render; verify settled top immediately after render.
    expect(observedTopBeforeRO).toBe(0);
    expect(view.getByTestId('viewport').scrollTop).toBe(920);
    act(grown);
    expect(view.getByTestId('viewport').scrollTop).toBe(920);

    for (let i = 0; i < 3; i += 1) {
      view.rerender(<AncestorHarness key="ses_b" session="ses_b" version="b1" turnIds={turnsB} />);
      expect(view.getByTestId('viewport').scrollTop).toBe(1200);
      view.rerender(
        <AncestorHarness key="ses_a" session="ses_a" version="a1" turnIds={turnsA} hasNewerTurns />,
      );
      expect(view.getByTestId('viewport').scrollTop).toBe(920);
      act(grown);
      expect(view.getByTestId('viewport').scrollTop).toBe(920);
    }
  } finally {
    vi.unstubAllGlobals();
  }
});

test('near-bottom running session with hasNewerTurns=false never flashes to bottom on remount', () => {
  const { grown } = observeResizes();
  const turns = Array.from({ length: 10 }, (_, i) => `t-${i + 1}`);
  // scrollHeight=2000, clientHeight=400, maxScrollTop=1600; saved at 1420 (180px above bottom, t-8 @ -20).
  writeSessionViewportMemory('ses_run', {
    runtimeInstanceId: 'run_1',
    following: false,
    anchorTurnId: 't-8',
    anchorViewportOffset: -20,
    scrollTop: 1420,
  });
  try {
    const view = render(
      <AncestorHarness
        key="ses_run"
        session="ses_run"
        version="r1"
        turnIds={turns}
        hasNewerTurns={false}
      />,
    );
    const vp = view.getByTestId('viewport');
    expect(vp.scrollTop).toBe(1420);
    act(grown);
    expect(vp.scrollTop).toBe(1420);
    // Incoming streaming output updates contentVersion; position remains anchored.
    view.rerender(
      <AncestorHarness
        key="ses_run"
        session="ses_run"
        version="r2"
        turnIds={turns}
        hasNewerTurns={false}
      />,
    );
    expect(vp.scrollTop).toBe(1420);
  } finally {
    vi.unstubAllGlobals();
  }
});

test('unmounting within the 150ms debounce window preserves anchorTurnId and shifts offset', () => {
  vi.useFakeTimers();
  const turns = Array.from({ length: 10 }, (_, i) => `t-${i + 1}`);
  writeSessionViewportMemory('ses_fast', {
    runtimeInstanceId: 'run_1',
    following: false,
    anchorTurnId: 't-5',
    anchorViewportOffset: -120,
    scrollTop: 920,
  });
  try {
    const view = render(
      <AncestorHarness
        key="ses_fast"
        session="ses_fast"
        version="f1"
        turnIds={turns}
        hasNewerTurns
      />,
    );
    const vp = view.getByTestId('viewport');
    expect(vp.scrollTop).toBe(920);
    // Scroll down 40px and unmount immediately before the 150ms timer fires.
    act(() => scrollTo(vp, 960));
    view.unmount();
    const saved = readSessionViewportMemory('ses_fast', 'run_1');
    expect(saved?.following).toBe(false);
    expect(saved?.anchorTurnId).toBe('t-5');
    expect(saved?.anchorViewportOffset).toBe(-160);
    expect(saved?.scrollTop).toBe(960);
  } finally {
    vi.useRealTimers();
  }
});

test('ancestor-ref fallback without viewportElement restores position in useEffect before ResizeObserver', () => {
  const { grown } = observeResizes();
  const turns = Array.from({ length: 10 }, (_, i) => `t-${i + 1}`);
  writeSessionViewportMemory('ses_fallback', {
    runtimeInstanceId: 'run_1',
    following: false,
    anchorTurnId: 't-8',
    anchorViewportOffset: -20,
    scrollTop: 1420,
  });
  try {
    const view = render(
      <AncestorHarness
        key="ses_fallback"
        session="ses_fallback"
        version="s1"
        turnIds={turns}
        hasNewerTurns={false}
        passElement={false}
      />,
    );
    const vp = view.getByTestId('viewport');
    expect(vp.scrollTop).toBe(1420);
    act(grown);
    expect(vp.scrollTop).toBe(1420);
  } finally {
    vi.unstubAllGlobals();
  }
});

test('programmatic prepend echo after syncScrollMetrics does not overwrite saved anchor', () => {
  vi.useFakeTimers();
  function EchoChild({
    viewportRef,
    viewportElement,
    turnIds,
  }: {
    viewportRef: React.RefObject<HTMLDivElement | null>;
    viewportElement: HTMLDivElement | null;
    turnIds: readonly string[];
  }) {
    const scroll = useConversationScroll(
      viewportRef,
      'ses_echo',
      'run_1',
      'e1',
      false,
      true,
      undefined,
      viewportElement,
    );
    return (
      <>
        <button type="button" onClick={scroll.syncScrollMetrics}>
          sync
        </button>
        {turnIds.map((id) => (
          <section key={id} className="agent-turn" data-turn-id={id} />
        ))}
      </>
    );
  }
  function EchoHarness() {
    const ref = useRef<HTMLDivElement>(null);
    const [el, setEl] = useState<HTMLDivElement | null>(null);
    const turnIds = Array.from({ length: 10 }, (_, i) => `t-${i + 1}`);
    const attach = useCallback(
      (node: HTMLDivElement | null) => {
        ref.current = node;
        if (node) measureTurns(node, turnIds.length);
        setEl(node);
      },
      [turnIds.length],
    );
    return (
      <div ref={attach} data-testid="viewport">
        <EchoChild viewportRef={ref} viewportElement={el} turnIds={turnIds} />
      </div>
    );
  }
  writeSessionViewportMemory('ses_echo', {
    runtimeInstanceId: 'run_1',
    following: false,
    anchorTurnId: 't-5',
    anchorViewportOffset: -120.4,
    scrollTop: 920,
  });
  try {
    const view = render(<EchoHarness />);
    const vp = view.getByTestId('viewport');
    expect(vp.scrollTop).toBeCloseTo(920.4, 5);

    // Simulate useHistoryAnchor.applyAnchor prepending 200px above and syncing scroll metrics.
    measureTurns(vp, 11, 200, 400);
    vp.scrollTop = 1121;
    act(() => view.getByRole('button', { name: 'sync' }).click());
    act(() => {
      vp.dispatchEvent(new Event('scroll'));
      vi.advanceTimersByTime(200);
    });
    const afterEcho = readSessionViewportMemory('ses_echo', 'run_1');
    expect(afterEcho?.anchorTurnId).toBe('t-5');
    expect(afterEcho?.anchorViewportOffset).toBe(-120.4);
    expect(afterEcho?.scrollTop).toBe(920);

    // A genuine user scroll still updates memory normally.
    act(() => {
      scrollTo(vp, 1161);
      vi.advanceTimersByTime(200);
    });
    const afterUserScroll = readSessionViewportMemory('ses_echo', 'run_1');
    expect(afterUserScroll?.scrollTop).toBe(1161);
  } finally {
    vi.useRealTimers();
  }
});

test('contentVersion bump with uncompensated prepend while not following preserves saved anchor', () => {
  const initialTurns = Array.from({ length: 10 }, (_, i) => `t-${i + 1}`);
  const prependedTurns = ['t-0', ...initialTurns];
  // scrollHeight=2000, clientHeight=400, t-8 starts at docY=1400; offset=-20.4 -> scrollTop=1420.4.
  writeSessionViewportMemory('ses_run_prepend', {
    runtimeInstanceId: 'run_1',
    following: false,
    anchorTurnId: 't-8',
    anchorViewportOffset: -20.4,
    scrollTop: 1420,
  });
  const view = render(
    <AncestorHarness
      key="ses_run_prepend"
      session="ses_run_prepend"
      version="r1"
      turnIds={initialTurns}
      hasNewerTurns={false}
    />,
  );
  const vp = view.getByTestId('viewport');
  expect(vp.scrollTop).toBeCloseTo(1420.4, 5);

  // Re-render with both a new contentVersion (streaming chunk) and a prepended turn BEFORE
  // useHistoryAnchor shifts scrollTop; memory must keep t-8 @ -20.4 instead of capturing t-7.
  view.rerender(
    <AncestorHarness
      key="ses_run_prepend"
      session="ses_run_prepend"
      version="r2"
      turnIds={prependedTurns}
      hasNewerTurns={false}
    />,
  );
  const saved = readSessionViewportMemory('ses_run_prepend', 'run_1');
  expect(saved?.following).toBe(false);
  expect(saved?.anchorTurnId).toBe('t-8');
  expect(saved?.anchorViewportOffset).toBe(-20.4);
  expect(saved?.scrollTop).toBe(1420);
});

test('overflowing content snaps to bottom on mount before runtime arrives, preventing scrollTop=0 flash', () => {
  function PendingRuntimeHarness({ runtime }: { runtime: string | undefined }) {
    const ref = useRef<HTMLDivElement>(null);
    useConversationScroll(ref, 'ses_new', runtime, 'v1');
    return (
      <div
        ref={(node) => {
          ref.current = node;
          if (node) measure(node, 1200, 400);
        }}
        data-testid="viewport"
      />
    );
  }

  const view = render(<PendingRuntimeHarness runtime={undefined} />);
  const viewport = view.getByTestId('viewport');
  expect(viewport.scrollTop).toBe(800);

  view.rerender(<PendingRuntimeHarness runtime="run_1" />);
  expect(viewport.scrollTop).toBe(800);
});
