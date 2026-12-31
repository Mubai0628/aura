import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { useRef, useState } from 'react';
import { afterEach, expect, test, vi } from 'vitest';
import { useComposerHeight } from './useComposerHeight';

afterEach(cleanup);

function Harness({ initial = '' }: { initial?: string }) {
  const [draft, setDraft] = useState(initial);
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const editor = useComposerHeight({ textareaRef, draft, sessionId: 'ses_test' });
  return (
    <div data-testid="composer" style={editor.style}>
      <div {...editor.handle} aria-label="调整输入框高度" role="separator" tabIndex={0} />
      <textarea
        aria-label="输入消息"
        ref={textareaRef}
        value={draft}
        onChange={(event) => {
          editor.onInput(event, draft);
          setDraft(event.target.value);
        }}
      />
      <button
        type="button"
        onClick={() => {
          setDraft('');
          editor.sent();
        }}
      >
        发送
      </button>
    </div>
  );
}

test('auto-resizes instantly while typing, caps at 260px, shrinks when deleted, respects manual drag, and resets on sent()', () => {
  render(<Harness />);
  const box = screen.getByTestId('composer');
  const textarea = screen.getByRole('textbox', { name: '输入消息' }) as HTMLTextAreaElement;
  let measured = 68;
  Object.defineProperty(textarea, 'scrollHeight', {
    configurable: true,
    get: () => measured,
  });

  expect(box.style.getPropertyValue('--composer-editor-height')).toBe('68px');

  measured = 140;
  fireEvent.change(textarea, { target: { value: 'hello\nworld\nline3\nline4' } });
  expect(box.style.getPropertyValue('--composer-editor-height')).toBe('140px');

  measured = 340;
  fireEvent.change(textarea, { target: { value: 'x'.repeat(500) } });
  expect(box.style.getPropertyValue('--composer-editor-height')).toBe('260px');

  measured = 48;
  fireEvent.change(textarea, { target: { value: 'short' } });
  expect(box.style.getPropertyValue('--composer-editor-height')).toBe('68px');

  const handle = screen.getByRole('separator', { name: '调整输入框高度' });
  fireEvent.keyDown(handle, { key: 'ArrowUp', shiftKey: true });
  expect(box.style.getPropertyValue('--composer-editor-height')).toBe('100px');

  measured = 180;
  fireEvent.change(textarea, { target: { value: 'more typing' } });
  expect(box.style.getPropertyValue('--composer-editor-height')).toBe('100px');

  act(() => {
    screen.getByRole('button', { name: '发送' }).click();
  });
  expect(box.style.getPropertyValue('--composer-editor-height')).toBe('68px');
});

test('growing skips height:0px probe, marks data-resizing for 1 rAF, clears on sent(), and ignores height-only ResizeObserver ticks', () => {
  const rafQueue: FrameRequestCallback[] = [];
  let observerCallback: ResizeObserverCallback | undefined;
  class MockResizeObserver {
    constructor(callback: ResizeObserverCallback) {
      observerCallback = callback;
    }
    observe() {
      /* noop */
    }
    disconnect() {
      /* noop */
    }
  }
  vi.stubGlobal('requestAnimationFrame', (cb: FrameRequestCallback) => {
    rafQueue.push(cb);
    return rafQueue.length;
  });
  vi.stubGlobal('cancelAnimationFrame', vi.fn());
  vi.stubGlobal('ResizeObserver', MockResizeObserver);
  try {
    render(<Harness />);
    const box = screen.getByTestId('composer');
    box.className = 'composer';
    const textarea = screen.getByRole('textbox', { name: '输入消息' }) as HTMLTextAreaElement;
    let clientHeight = 68;
    let scrollHeight = 68;
    let clientWidth = 600;
    const heightWrites: string[] = [];
    const originalSetHeight = Object.getOwnPropertyDescriptor(
      CSSStyleDeclaration.prototype,
      'height',
    );
    Object.defineProperty(textarea, 'clientHeight', {
      configurable: true,
      get: () => clientHeight,
    });
    Object.defineProperty(textarea, 'scrollHeight', {
      configurable: true,
      get: () => scrollHeight,
    });
    Object.defineProperty(textarea, 'clientWidth', { configurable: true, get: () => clientWidth });
    const styleHeightSpy = vi.spyOn(textarea.style, 'height', 'set').mockImplementation((value) => {
      heightWrites.push(value);
      originalSetHeight?.set?.call(textarea.style, value);
    });

    // Large paste expansion: snaps immediately without height=0px probe and sets data-resizing for 1 rAF.
    scrollHeight = 240;
    fireEvent.change(textarea, { target: { value: 'line\n'.repeat(20) } });
    expect(box.style.getPropertyValue('--composer-editor-height')).toBe('240px');
    expect(heightWrites).not.toContain('0px');
    expect(box.dataset.resizing).toBe('true');

    // Single rAF clears data-resizing.
    act(() => {
      rafQueue.shift()?.(performance.now() + 16);
    });
    expect(box.dataset.resizing).toBeUndefined();

    // Prime lastWidth with the initial 600px width, then height-only ResizeObserver ticks
    // at the same width must NOT re-measure.
    styleHeightSpy.mockClear();
    clientHeight = 240;
    scrollHeight = 240;
    act(() => {
      observerCallback?.(
        [
          {
            contentBoxSize: [{ inlineSize: 600, blockSize: 240 }],
          } as unknown as ResizeObserverEntry,
        ],
        {} as ResizeObserver,
      );
    });
    styleHeightSpy.mockClear();
    heightWrites.length = 0;
    clientHeight = 180;
    scrollHeight = 180;
    act(() => {
      observerCallback?.(
        [
          {
            contentBoxSize: [{ inlineSize: 600, blockSize: 180 }],
          } as unknown as ResizeObserverEntry,
        ],
        {} as ResizeObserver,
      );
    });
    expect(box.style.getPropertyValue('--composer-editor-height')).toBe('240px');
    expect(heightWrites).not.toContain('0px');

    // Width change (window/panel resize) DOES re-measure.
    clientWidth = 420;
    clientHeight = 240;
    scrollHeight = 260;
    act(() => {
      observerCallback?.(
        [
          {
            contentBoxSize: [{ inlineSize: 420, blockSize: 240 }],
          } as unknown as ResizeObserverEntry,
        ],
        {} as ResizeObserver,
      );
    });
    expect(box.style.getPropertyValue('--composer-editor-height')).toBe('260px');
    expect(box.dataset.resizing).toBe('true');

    // sent() clears data-resizing immediately and resets height to default.
    act(() => {
      screen.getByRole('button', { name: '发送' }).click();
    });
    expect(box.dataset.resizing).toBeUndefined();
    expect(box.style.getPropertyValue('--composer-editor-height')).toBe('68px');
  } finally {
    vi.unstubAllGlobals();
  }
});
