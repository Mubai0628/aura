import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { CollapsibleUserMessage } from './CollapsibleUserMessage';
import {
  collapsedUserMessageHeight,
  computeCollapseTargetScrollTop,
  shouldAutoCollapseUserMessage,
} from './user-message-collapse';
import { forgetTurnChoices } from './turn-choices';

let observers: (() => void)[] = [];

beforeEach(() => {
  forgetTurnChoices();
  observers = [];
  class FakeResizeObserver {
    constructor(private readonly callback: () => void) {
      observers.push(callback);
    }
    observe(): void {
      /* controlled manually */
    }
    disconnect(): void {
      /* nothing to release */
    }
  }
  vi.stubGlobal('ResizeObserver', FakeResizeObserver);
  vi.stubGlobal('matchMedia', () => ({ matches: false }));
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  forgetTurnChoices();
});

function setHeights({
  viewport,
  inner,
  contentHeight,
  viewportHeight,
}: {
  viewport: HTMLElement;
  inner: HTMLElement;
  contentHeight: number;
  viewportHeight: number;
}) {
  Object.defineProperty(viewport, 'clientHeight', {
    configurable: true,
    get: () => viewportHeight,
  });
  Object.defineProperty(inner, 'scrollHeight', {
    configurable: true,
    get: () => contentHeight,
  });
}

test('pure helpers enforce the two-viewport-height threshold and clamped preview height', () => {
  expect(shouldAutoCollapseUserMessage(1400, 700)).toBe(false);
  expect(shouldAutoCollapseUserMessage(1401, 700)).toBe(true);
  expect(shouldAutoCollapseUserMessage(2000, 0)).toBe(false);
  expect(collapsedUserMessageHeight(400)).toBe(220);
  expect(collapsedUserMessageHeight(800)).toBe(336);
  expect(collapsedUserMessageHeight(1400)).toBe(420);
});

test('short user message stays uncollapsed without a toggle button', () => {
  const { container } = render(
    <div className="conversation-scroll" data-testid="viewport">
      <article className="agent-user-message">
        <CollapsibleUserMessage choiceKey="short-1">
          <p>短消息内容</p>
        </CollapsibleUserMessage>
      </article>
    </div>,
  );
  const viewport = screen.getByTestId('viewport');
  const inner = container.querySelector('.agent-user-message-inner') as HTMLElement;
  setHeights({ viewport, inner, contentHeight: 900, viewportHeight: 500 });
  act(() => {
    for (const notify of observers) notify();
  });
  expect(screen.queryByRole('button', { name: '展开全部' })).toBeNull();
  expect(
    container.querySelector('.agent-user-message-clip')?.getAttribute('data-collapsed'),
  ).toBeNull();
});

test('long message auto-collapses, toggles smoothly, persists choice, and re-collapses', () => {
  const onInteract = vi.fn();
  const rafQueue: FrameRequestCallback[] = [];
  vi.stubGlobal('requestAnimationFrame', (cb: FrameRequestCallback) => {
    rafQueue.push(cb);
    return rafQueue.length;
  });
  vi.stubGlobal('cancelAnimationFrame', vi.fn());

  const tree = (key: string) => (
    <div className="conversation-scroll" data-testid="viewport">
      <article className="agent-user-message">
        <CollapsibleUserMessage choiceKey={key} onInteract={onInteract}>
          <p>超长消息内容</p>
        </CollapsibleUserMessage>
      </article>
    </div>
  );

  const { container, unmount } = render(tree('long-1'));
  const viewport = screen.getByTestId('viewport');
  const inner = container.querySelector('.agent-user-message-inner') as HTMLElement;
  const clip = container.querySelector('.agent-user-message-clip') as HTMLElement;
  const expectedCollapsed = collapsedUserMessageHeight(600);
  setHeights({ viewport, inner, contentHeight: 1600, viewportHeight: 600 });
  act(() => {
    for (const notify of observers) notify();
  });

  const expand = screen.getByRole('button', { name: '展开全部' });
  expect(expand.getAttribute('aria-expanded')).toBe('false');
  expect(clip.getAttribute('data-collapsed')).toBe('true');
  expect(clip.style.height).toBe(`${expectedCollapsed}px`);

  fireEvent.click(expand);
  expect(onInteract).toHaveBeenCalledTimes(1);
  expect(screen.getByRole('button', { name: '收起内容' }).getAttribute('aria-expanded')).toBe(
    'true',
  );
  expect(clip.dataset.animating).toBe('true');

  // Complete expand animation.
  act(() => {
    const start = performance.now();
    const cb = rafQueue.shift();
    cb?.(start + 1000);
  });
  expect(clip.style.height).toBe('');
  expect(clip.dataset.animating).toBeUndefined();

  // Persists expanded choice across remount.
  unmount();
  const remounted = render(tree('long-1'));
  const viewport2 = screen.getByTestId('viewport');
  const inner2 = remounted.container.querySelector('.agent-user-message-inner') as HTMLElement;
  setHeights({ viewport: viewport2, inner: inner2, contentHeight: 1600, viewportHeight: 600 });
  act(() => {
    for (const notify of observers) notify();
  });
  const collapse = screen.getByRole('button', { name: '收起内容' });
  expect(collapse.getAttribute('aria-expanded')).toBe('true');

  // Re-collapse.
  fireEvent.click(collapse);
  act(() => {
    const start = performance.now();
    const cb = rafQueue.shift();
    cb?.(start + 1000);
  });
  remounted.rerender(tree('long-1'));
  expect(screen.getByRole('button', { name: '展开全部' }).getAttribute('aria-expanded')).toBe(
    'false',
  );
});

test('reduced-motion collapse jumps straight to collapsed height and anchors without overshooting', () => {
  vi.stubGlobal('matchMedia', () => ({ matches: true }));
  const { container } = render(
    <div className="conversation-scroll" data-testid="viewport">
      <article className="agent-user-message">
        <CollapsibleUserMessage choiceKey="long-reduced">
          <p>超长消息内容</p>
        </CollapsibleUserMessage>
      </article>
    </div>,
  );
  const viewport = screen.getByTestId('viewport');
  const article = container.querySelector('.agent-user-message') as HTMLElement;
  const inner = container.querySelector('.agent-user-message-inner') as HTMLElement;
  const clip = container.querySelector('.agent-user-message-clip') as HTMLElement;

  setHeights({ viewport, inner, contentHeight: 2000, viewportHeight: 600 });
  Object.defineProperty(viewport, 'scrollHeight', { configurable: true, value: 9600 });
  viewport.scrollTop = 4000;
  vi.spyOn(viewport, 'getBoundingClientRect').mockReturnValue({
    top: 100,
    bottom: 700,
    left: 0,
    right: 800,
    width: 800,
    height: 600,
    x: 0,
    y: 100,
    toJSON: () => ({}),
  });
  vi.spyOn(article, 'getBoundingClientRect').mockReturnValue({
    top: -1900,
    bottom: 100,
    left: 0,
    right: 600,
    width: 600,
    height: 2000,
    x: 0,
    y: -1900,
    toJSON: () => ({}),
  });
  vi.spyOn(clip, 'getBoundingClientRect').mockReturnValue({
    top: -1900,
    bottom: 100,
    left: 0,
    right: 600,
    width: 600,
    height: 2000,
    x: 0,
    y: -1900,
    toJSON: () => ({}),
  });

  act(() => {
    for (const notify of observers) notify();
  });
  fireEvent.click(screen.getByRole('button', { name: '展开全部' }));
  fireEvent.click(screen.getByRole('button', { name: '收起内容' }));

  const target = collapsedUserMessageHeight(600);
  expect(clip.style.height).toBe(`${target}px`);
  expect(clip.dataset.animating).toBeUndefined();
  expect(viewport.scrollTop).toBe(1984);
});

test('computeCollapseTargetScrollTop anchors bottom, middle, and top-visible messages correctly', () => {
  // Bottom-most message: natural maxScroll clamp (870) wins over desired (984) so no overshoot!
  expect(
    computeCollapseTargetScrollTop({
      startScrollTop: 3150,
      startScrollHeight: 3850,
      clientHeight: 700,
      articleTopInViewport: -2150,
      shrinkBy: 2280,
    }),
  ).toBe(870);

  // Middle-of-conversation message: top edge aligns cleanly at topPadding (16px).
  expect(
    computeCollapseTargetScrollTop({
      startScrollTop: 4000,
      startScrollHeight: 9600,
      clientHeight: 700,
      articleTopInViewport: -2000,
      shrinkBy: 2280,
    }),
  ).toBe(1984);

  // Top edge already visible: keep current scrollTop unless container shrinks below it.
  expect(
    computeCollapseTargetScrollTop({
      startScrollTop: 500,
      startScrollHeight: 4000,
      clientHeight: 700,
      articleTopInViewport: 120,
      shrinkBy: 1000,
    }),
  ).toBe(500);
});

test('bottom-of-conversation animated collapse lands at endMaxScrollTop instead of overshooting upward', () => {
  const rafQueue: FrameRequestCallback[] = [];
  vi.stubGlobal('requestAnimationFrame', (cb: FrameRequestCallback) => {
    rafQueue.push(cb);
    return rafQueue.length;
  });
  vi.stubGlobal('cancelAnimationFrame', vi.fn());

  const { container } = render(
    <div className="conversation-scroll" data-testid="viewport">
      <article className="agent-user-message">
        <CollapsibleUserMessage choiceKey="long-bottom">
          <p>超长消息内容</p>
        </CollapsibleUserMessage>
      </article>
    </div>,
  );
  const viewport = screen.getByTestId('viewport');
  const article = container.querySelector('.agent-user-message') as HTMLElement;
  const inner = container.querySelector('.agent-user-message-inner') as HTMLElement;
  const clip = container.querySelector('.agent-user-message-clip') as HTMLElement;

  let currentScrollHeight = 3850;
  setHeights({ viewport, inner, contentHeight: 2600, viewportHeight: 700 });
  Object.defineProperty(viewport, 'scrollHeight', {
    configurable: true,
    get: () => currentScrollHeight,
  });
  viewport.scrollTop = 3150;
  vi.spyOn(viewport, 'getBoundingClientRect').mockReturnValue({
    top: 0,
    bottom: 700,
    left: 0,
    right: 800,
    width: 800,
    height: 700,
    x: 0,
    y: 0,
    toJSON: () => ({}),
  });
  vi.spyOn(article, 'getBoundingClientRect').mockReturnValue({
    top: -2150,
    bottom: 450,
    left: 0,
    right: 600,
    width: 600,
    height: 2600,
    x: 0,
    y: -2150,
    toJSON: () => ({}),
  });
  vi.spyOn(clip, 'getBoundingClientRect').mockReturnValue({
    top: -2150,
    bottom: 450,
    left: 0,
    right: 600,
    width: 600,
    height: 2600,
    x: 0,
    y: -2150,
    toJSON: () => ({}),
  });

  act(() => {
    for (const notify of observers) notify();
  });
  fireEvent.click(screen.getByRole('button', { name: '展开全部' }));
  fireEvent.click(screen.getByRole('button', { name: '收起内容' }));

  // Simulate container shrinking to final height as collapse finishes.
  const target = collapsedUserMessageHeight(700);
  currentScrollHeight = 3850 - (2600 - target);
  act(() => {
    const start = performance.now();
    const cb = rafQueue.shift();
    cb?.(start + 1000);
  });

  expect(clip.style.height).toBe(`${target}px`);
  expect(viewport.scrollTop).toBe(currentScrollHeight - 700);
});
