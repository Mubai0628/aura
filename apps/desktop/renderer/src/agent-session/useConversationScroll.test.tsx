import { act, cleanup, render } from '@testing-library/react';
import { useRef } from 'react';
import { afterEach, expect, test, vi } from 'vitest';
import { useConversationScroll } from './useConversationScroll';

// Every switch to another conversation opens it at its last message. The
// position used to be restored per Core runtime, which every conversation shares, so a switch kept
// the old position; at the top the "earlier messages" sentinel then loaded page after page.

afterEach(cleanup);

function Harness({ session, version }: { session: string; version: string }) {
  const ref = useRef<HTMLDivElement>(null);
  useConversationScroll(ref, session, 'run_1', version);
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

test('switching to another conversation opens it at its last message', () => {
  const { getByTestId, rerender } = render(<Harness session="ses_a" version="a1" />);
  const viewport = getByTestId('viewport');
  measure(viewport, 5000);
  rerender(<Harness session="ses_a" version="a2" />);
  expect(viewport.scrollTop).toBe(4600);
  // The reader scrolls up in the first conversation, then switches.
  scrollTo(viewport, 100);
  rerender(<Harness session="ses_b" version="b1" />);
  expect(viewport.scrollTop).toBe(4600);
  // Back again: at the last message, not where the reader left it.
  scrollTo(viewport, 0);
  rerender(<Harness session="ses_a" version="a2" />);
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
