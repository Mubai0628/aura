import { act, cleanup, fireEvent, render } from '@testing-library/react';
import { useRef, useState } from 'react';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { CollapsibleUserMessage } from './CollapsibleUserMessage';
import { MessageText } from './MessageText';
import { createMessageFlight, resetMessageFlightsForTests } from './message-flight';
import { SendingMessage } from './SendingMessage';
import { resetSendingForTests, startSending, useSending } from './sending';
import { useMessageFlight } from './useMessageFlight';

const origGetBCR = HTMLElement.prototype.getBoundingClientRect;
const origAnimate = Element.prototype.animate;

beforeEach(() => {
  resetMessageFlightsForTests();
  resetSendingForTests();
  vi.stubGlobal('matchMedia', () => ({ matches: false }));
});

afterEach(() => {
  cleanup();
  resetMessageFlightsForTests();
  resetSendingForTests();
  HTMLElement.prototype.getBoundingClientRect = origGetBCR;
  Element.prototype.animate = origAnimate;
  vi.unstubAllGlobals();
});

test('SendingMessage renders Markdown headings and bold identically to landed UserMessage', () => {
  const { container } = render(
    <SendingMessage
      sending={{ text: '# 标题\n\n这是 **加粗** 文本。', files: [], accepted: false }}
    />,
  );
  const body = container.querySelector('.agent-message-text');
  expect(body?.classList.contains('markdown-body')).toBe(true);
  expect(body?.querySelector('h1')?.textContent).toBe('标题');
  expect(body?.querySelector('p')?.textContent).toContain('加粗');
  expect(body?.innerHTML).toContain('加粗');
  expect(body?.textContent).not.toContain('**');
});

test('flight uses bottom-anchored scroll cap, fill both, pending startTime, and truncated long ghost Markdown', async () => {
  const calls: Array<{
    target: Element;
    keyframes: Keyframe[];
    options: KeyframeAnimationOptions;
    anim: {
      startTime: number | null;
      onfinish: (() => void) | null;
      cancel: ReturnType<typeof vi.fn>;
    };
  }> = [];

  Element.prototype.animate = vi.fn(function (
    this: Element,
    keyframes: Keyframe[] | PropertyIndexedKeyframes | null,
    options?: number | KeyframeAnimationOptions,
  ) {
    const anim = {
      startTime: null as number | null,
      onfinish: null as (() => void) | null,
      cancel: vi.fn(),
    };
    calls.push({
      target: this,
      keyframes: (keyframes as Keyframe[]) ?? [],
      options: (options as KeyframeAnimationOptions) ?? {},
      anim,
    });
    return anim as unknown as Animation;
  });

  HTMLElement.prototype.getBoundingClientRect = function (this: HTMLElement) {
    if (this.classList.contains('conversation-scroll')) {
      return DOMRect.fromRect({ x: 0, y: 0, width: 800, height: 600 });
    }
    if (this.classList.contains('conversation-canvas')) {
      return DOMRect.fromRect({ x: 0, y: 0, width: 800, height: 600 });
    }
    if (
      this.classList.contains('agent-sending') &&
      !this.classList.contains('agent-sending-flight')
    ) {
      return DOMRect.fromRect({ x: 100, y: 360, width: 600, height: 120 });
    }
    if (this.classList.contains('agent-message-text')) {
      return DOMRect.fromRect({ x: 112, y: 372, width: 576, height: 96 });
    }
    return DOMRect.fromRect({ x: 0, y: 0, width: 0, height: 0 });
  };

  function Harness() {
    const messagesRef = useRef<HTMLDivElement>(null);
    const [host, setHost] = useState<HTMLDivElement | null>(null);
    const sending = useSending('ses_r6');
    const flight = useMessageFlight({
      sessionId: 'ses_r6',
      sending,
      projection: undefined,
      messagesRef,
      flightHost: host,
      onFollow: () => undefined,
      isFollowing: () => true,
    });
    return (
      <div className="conversation-canvas" ref={setHost}>
        <div className="conversation-scroll">
          <div className="conversation-column">
            <div ref={messagesRef}>
              {sending ? <SendingMessage sending={sending} hidden={flight.sendingHidden} /> : null}
            </div>
          </div>
        </div>
        {flight.flightLayer}
      </div>
    );
  }

  const longLines = Array.from({ length: 300 }, (_, i) => `Line ${i}: **content** payload`).join(
    '\n',
  );
  const { container } = render(<Harness />);
  const viewport = container.querySelector<HTMLElement>('.conversation-scroll')!;
  Object.defineProperty(viewport, 'scrollHeight', { configurable: true, value: 1200 });
  Object.defineProperty(viewport, 'clientHeight', { configurable: true, value: 600 });
  Object.defineProperty(viewport, 'scrollTop', { configurable: true, value: 100, writable: true });

  act(() => {
    startSending('ses_r6', {
      text: longLines,
      files: [],
      flight: createMessageFlight({ x: 120, y: 540 }),
    });
  });

  const ghostText =
    container.querySelector('.agent-sending-flight .agent-message-text')?.textContent ?? '';
  expect(ghostText.length).toBeGreaterThan(2000);
  expect(ghostText.length).toBeLessThan(longLines.length);

  expect(calls.length).toBeGreaterThanOrEqual(2);
  for (const call of calls) {
    expect(call.options.fill).toBe('both');
    expect(call.anim.startTime).toBeNull();
  }

  const ghostYCall = calls.find((c) => c.target.classList.contains('agent-sending-flight-y'));
  expect(ghostYCall).toBeDefined();
  act(() => {
    ghostYCall?.anim.onfinish?.();
  });
  expect(container.querySelector('.agent-sending-flight')).toBeNull();
});

test('SendingMessage initializes collapsed on first render for > 8000-char text', () => {
  const longText = Array.from({ length: 300 }, (_, i) => `Paragraph ${i}: payload line.`).join(
    '\n\n',
  );
  expect(longText.length).toBeGreaterThan(8000);
  const { container } = render(
    <SendingMessage sending={{ text: longText, files: [], accepted: false }} />,
  );
  const article = container.querySelector('.agent-sending');
  const clip = container.querySelector<HTMLElement>('.agent-user-message-clip');
  const foldBar = container.querySelector('.agent-user-fold-bar');
  expect(article?.getAttribute('data-collapsed')).toBe('true');
  expect(clip?.getAttribute('data-collapsed')).toBe('true');
  expect(clip?.style.height).toMatch(/^\d+px$/);
  expect(foldBar).not.toBeNull();
  const renderedText = container.querySelector('.agent-message-text')?.textContent ?? '';
  expect(renderedText.length).toBeGreaterThan(2500);
  expect(renderedText.length).toBeLessThan(longText.length);
  expect(renderedText).not.toContain('Paragraph 299:');
});

test('CollapsibleUserMessage + MessageText with initialCollapsible renders prefix collapsed and synchronously reveals tail on expand', () => {
  vi.stubGlobal('matchMedia', () => ({ matches: true }));
  const longText = Array.from(
    { length: 420 },
    (_, i) => `Entry ${i}: **details** for verification.`,
  ).join('\n\n');
  expect(longText.length).toBeGreaterThan(12_000);
  const totalBytes = new TextEncoder().encode(longText).length;

  const { container, getByRole } = render(
    <CollapsibleUserMessage choiceKey="evt_r7_collapse" initialCollapsible>
      <MessageText
        sessionId="ses_r7"
        source={{ kind: 'user', event_id: 'evt_r7_collapse' }}
        preview={longText}
        totalBytes={totalBytes}
        role="user"
      />
    </CollapsibleUserMessage>,
  );

  expect(container.querySelector('.agent-user-fold-bar')).not.toBeNull();
  const clip = container.querySelector<HTMLElement>('.agent-user-message-clip');
  expect(clip?.getAttribute('data-collapsed')).toBe('true');
  const collapsedText = container.querySelector('.markdown-body')?.textContent ?? '';
  expect(collapsedText.length).toBeGreaterThan(2500);
  expect(collapsedText).not.toContain('Entry 419:');

  fireEvent.click(getByRole('button', { name: '展开全部' }));
  const expandedText = container.querySelector('.markdown-body')?.textContent ?? '';
  expect(expandedText).toContain('Entry 419:');
});

test('finish always calls onFollow when remaining is zero and glides remaining growth with fill backwards', () => {
  const calls: Array<{
    target: Element;
    keyframes: Keyframe[];
    options: KeyframeAnimationOptions;
    anim: {
      startTime: number | null;
      onfinish: (() => void) | null;
      cancel: ReturnType<typeof vi.fn>;
    };
  }> = [];

  Element.prototype.animate = vi.fn(function (
    this: Element,
    keyframes: Keyframe[] | PropertyIndexedKeyframes | null,
    options?: number | KeyframeAnimationOptions,
  ) {
    const anim = {
      startTime: null as number | null,
      onfinish: null as (() => void) | null,
      cancel: vi.fn(),
    };
    calls.push({
      target: this,
      keyframes: (keyframes as Keyframe[]) ?? [],
      options: (options as KeyframeAnimationOptions) ?? {},
      anim,
    });
    return anim as unknown as Animation;
  });

  HTMLElement.prototype.getBoundingClientRect = function (this: HTMLElement) {
    if (this.classList.contains('conversation-scroll')) {
      return DOMRect.fromRect({ x: 0, y: 0, width: 800, height: 600 });
    }
    if (this.classList.contains('conversation-canvas')) {
      return DOMRect.fromRect({ x: 0, y: 0, width: 800, height: 600 });
    }
    if (
      this.classList.contains('agent-sending') &&
      !this.classList.contains('agent-sending-flight')
    ) {
      return DOMRect.fromRect({ x: 100, y: 360, width: 600, height: 120 });
    }
    if (this.classList.contains('agent-message-text')) {
      return DOMRect.fromRect({ x: 112, y: 372, width: 576, height: 96 });
    }
    return DOMRect.fromRect({ x: 0, y: 0, width: 0, height: 0 });
  };

  const onFollow = vi.fn();
  function Harness() {
    const messagesRef = useRef<HTMLDivElement>(null);
    const [host, setHost] = useState<HTMLDivElement | null>(null);
    const sending = useSending('ses_r8_finish');
    const flight = useMessageFlight({
      sessionId: 'ses_r8_finish',
      sending,
      projection: undefined,
      messagesRef,
      flightHost: host,
      onFollow,
      isFollowing: () => true,
    });
    return (
      <div className="conversation-canvas" ref={setHost}>
        <div className="conversation-scroll">
          <div className="conversation-column">
            <div ref={messagesRef}>
              {sending ? <SendingMessage sending={sending} hidden={flight.sendingHidden} /> : null}
            </div>
          </div>
        </div>
        {flight.flightLayer}
      </div>
    );
  }

  const { container } = render(<Harness />);
  const viewport = container.querySelector<HTMLElement>('.conversation-scroll')!;
  let scrollHeight = 600;
  Object.defineProperty(viewport, 'scrollHeight', { configurable: true, get: () => scrollHeight });
  Object.defineProperty(viewport, 'clientHeight', { configurable: true, value: 600 });
  Object.defineProperty(viewport, 'scrollTop', { configurable: true, value: 0, writable: true });

  // Case 1: remaining === 0 at finish still invokes onFollow so endGlide stays synced.
  act(() => {
    startSending('ses_r8_finish', {
      text: 'short zero remaining',
      files: [],
      flight: createMessageFlight({ x: 120, y: 540 }),
    });
  });
  const callsBeforeFinish1 = onFollow.mock.calls.length;
  const ghostY1 = calls.find((c) => c.target.classList.contains('agent-sending-flight-y'));
  expect(ghostY1).toBeDefined();
  act(() => {
    ghostY1?.anim.onfinish?.();
  });
  expect(onFollow.mock.calls.length).toBe(callsBeforeFinish1 + 1);

  // Case 2: remaining > 4 && remaining < 320 animates column with fill: 'backwards'.
  // Align sending bubble bottom at 552px so maxScrollForBubble keeps scrollTop at 400px.
  HTMLElement.prototype.getBoundingClientRect = function (this: HTMLElement) {
    if (this.classList.contains('conversation-scroll')) {
      return DOMRect.fromRect({ x: 0, y: 0, width: 800, height: 600 });
    }
    if (this.classList.contains('conversation-canvas')) {
      return DOMRect.fromRect({ x: 0, y: 0, width: 800, height: 600 });
    }
    if (
      this.classList.contains('agent-sending') &&
      !this.classList.contains('agent-sending-flight')
    ) {
      return DOMRect.fromRect({ x: 100, y: 432, width: 600, height: 120 });
    }
    if (this.classList.contains('agent-message-text')) {
      return DOMRect.fromRect({ x: 112, y: 444, width: 576, height: 96 });
    }
    return DOMRect.fromRect({ x: 0, y: 0, width: 0, height: 0 });
  };
  calls.length = 0;
  scrollHeight = 1000;
  viewport.scrollTop = 400;
  act(() => {
    startSending('ses_r8_finish', {
      text: 'growth mid flight',
      files: [],
      flight: createMessageFlight({ x: 120, y: 540 }),
    });
  });
  // Simulate 48px arriving below the bubble mid-flight.
  scrollHeight = 1048;
  const columnCallCountBefore = calls.filter((c) =>
    c.target.classList.contains('conversation-column'),
  ).length;
  const ghostY2 = calls.find((c) => c.target.classList.contains('agent-sending-flight-y'));
  expect(ghostY2).toBeDefined();
  act(() => {
    ghostY2?.anim.onfinish?.();
  });
  const columnCallsAfter = calls.filter((c) => c.target.classList.contains('conversation-column'));
  expect(columnCallsAfter.length).toBe(columnCallCountBefore + 1);
  const glideCall = columnCallsAfter.at(-1)!;
  expect(glideCall.options.fill).toBe('backwards');
  expect(glideCall.options.duration).toBe(240);
  expect(glideCall.keyframes[0]?.transform).toBe('translate3d(0, 48px, 0)');
});
