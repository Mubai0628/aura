import { render } from '@testing-library/react';
import { useEffect } from 'react';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { useFirstMessage } from './first-message';
import type { MessageFlight } from './message-flight';

function rect(left: number, top: number, width: number, height: number): DOMRect {
  return {
    left,
    top,
    right: left + width,
    bottom: top + height,
    width,
    height,
    x: left,
    y: top,
    toJSON: () => ({}),
  };
}

function Harness({
  sent,
  flight,
  collapsed = false,
  onArrived,
}: {
  sent: boolean;
  flight?: MessageFlight | undefined;
  collapsed?: boolean | undefined;
  onArrived?: ((arrived: () => Promise<void>) => void) | undefined;
}) {
  const { composer, place, arrived } = useFirstMessage(sent, flight);
  useEffect(() => {
    onArrived?.(arrived);
  }, [arrived, onArrived]);
  return (
    <div>
      <div ref={composer}>
        <textarea defaultValue="long message" />
      </div>
      {sent ? (
        <div ref={place}>
          <div className="agent-conversation">
            <article className="agent-sending" data-collapsed={collapsed ? 'true' : undefined}>
              <div className="agent-message-text">long message</div>
            </article>
          </div>
        </div>
      ) : null}
    </div>
  );
}

beforeEach(() => {
  vi.stubGlobal('matchMedia', () => ({ matches: false }));
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

test('clamps scrolled non-collapsed startY to composer top + 3 and awaits WAAPI finished promises', async () => {
  const captured: {
    el: Element;
    keyframes: Keyframe[];
    options?: KeyframeAnimationOptions | undefined;
  }[] = [];
  const resolvers: (() => void)[] = [];
  const origAnimate = HTMLElement.prototype.animate;
  HTMLElement.prototype.animate = function (
    this: HTMLElement,
    keyframes: Keyframe[] | PropertyIndexedKeyframes | null,
    options?: number | KeyframeAnimationOptions,
  ) {
    captured.push({
      el: this,
      keyframes: (keyframes as Keyframe[]) ?? [],
      options: typeof options === 'object' ? options : undefined,
    });
    const finished = new Promise<Animation>((resolve) => {
      resolvers.push(() => resolve({} as Animation));
    });
    return { finished, cancel: vi.fn() } as unknown as Animation;
  };
  const origRect = Element.prototype.getBoundingClientRect;
  Element.prototype.getBoundingClientRect = function (this: Element) {
    if (this.classList.contains('agent-sending')) return rect(200, 100, 400, 260);
    if (this.classList.contains('agent-message-text')) return rect(216, 106, 368, 248);
    return rect(120, 620, 600, 140);
  };

  try {
    let waitArrived!: () => Promise<void>;
    const flight: MessageFlight = {
      id: 401,
      from: { x: 140, y: 200 },
      composerBox: { left: 130, top: 560, width: 580, height: 120 },
    };
    render(
      <Harness
        sent
        flight={flight}
        onArrived={(fn) => {
          waitArrived = fn;
        }}
      />,
    );

    expect(captured).toHaveLength(2);
    // Clamped startY = 560 + 3 = 563; words.top = 106 => dy = 457
    expect(captured[0]!.keyframes[0]?.transform).toBe('translate3d(0, 457px, 0)');
    expect(captured[0]!.options?.fill).toBe('both');
    // startX = 140; words.left = 216 => dx = -76
    expect(captured[1]!.keyframes[0]?.transform).toBe('translate3d(-76px, 0, 0)');
    expect(captured[1]!.options?.fill).toBe('both');

    let settled = false;
    const wait = waitArrived().then(() => {
      settled = true;
    });
    await Promise.resolve();
    expect(settled).toBe(false);

    resolvers.forEach((resolve) => resolve());
    await wait;
    expect(settled).toBe(true);
  } finally {
    HTMLElement.prototype.animate = origAnimate;
    Element.prototype.getBoundingClientRect = origRect;
  }
});

test('collapsed first message launches from composerBox top + 8 and left + padLeft', () => {
  const captured: { keyframes: Keyframe[] }[] = [];
  const origAnimate = HTMLElement.prototype.animate;
  HTMLElement.prototype.animate = function (
    this: HTMLElement,
    keyframes: Keyframe[] | PropertyIndexedKeyframes | null,
  ) {
    captured.push({ keyframes: (keyframes as Keyframe[]) ?? [] });
    return { finished: Promise.resolve({} as Animation), cancel: vi.fn() } as unknown as Animation;
  };
  const origRect = Element.prototype.getBoundingClientRect;
  Element.prototype.getBoundingClientRect = function (this: Element) {
    if (this.classList.contains('agent-sending')) return rect(200, 120, 400, 260);
    if (this.classList.contains('agent-message-text')) return rect(216, 126, 368, 248);
    return rect(120, 620, 600, 140);
  };

  try {
    const flight: MessageFlight = {
      id: 402,
      from: { x: 140, y: 180 },
      composerBox: { left: 130, top: 560, width: 580, height: 120 },
    };
    render(<Harness sent collapsed flight={flight} />);

    expect(captured).toHaveLength(2);
    // startY = 560 + 8 = 568; words.top = 126 => dy = 442
    expect(captured[0]!.keyframes[0]?.transform).toBe('translate3d(0, 442px, 0)');
    // padLeft = 216 - 200 = 16; startX = 130 + 16 = 146; words.left = 216 => dx = -70
    expect(captured[1]!.keyframes[0]?.transform).toBe('translate3d(-70px, 0, 0)');
  } finally {
    HTMLElement.prototype.animate = origAnimate;
    Element.prototype.getBoundingClientRect = origRect;
  }
});
