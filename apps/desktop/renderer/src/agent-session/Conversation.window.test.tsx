import type { AgentSessionProjection } from '@aura/contracts/generated';
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { Conversation } from './Conversation';
import { resetSendingForTests } from './sending';

const observers: { callback: (entries: unknown[]) => void; element: Element }[] = [];

beforeEach(() => {
  observers.length = 0;
  class FakeObserver {
    constructor(private readonly callback: (entries: unknown[]) => void) {
      this.callback = callback;
    }
    observe(element: Element): void {
      observers.push({ callback: this.callback, element });
    }
    disconnect(): void {
      /* nothing to release in the fake */
    }
  }
  Object.defineProperty(globalThis, 'IntersectionObserver', {
    configurable: true,
    value: FakeObserver,
  });
  Object.defineProperty(window, 'aura', {
    configurable: true,
    value: { v1: { startRelatedAgentTurn: vi.fn().mockResolvedValue({ ok: true, value: {} }) } },
  });
});

afterEach(() => {
  cleanup();
  resetSendingForTests();
});

test('expanding a long user message overlapping viewport top does not jump scrollTop to process below', () => {
  const resizeCallbacks: { target: Element; callback: () => void }[] = [];
  class FakeResizeObserver {
    constructor(private readonly callback: () => void) {}
    observe(target: Element) {
      resizeCallbacks.push({ target, callback: this.callback });
    }
    disconnect() {
      /* noop */
    }
  }
  const rafQueue: FrameRequestCallback[] = [];
  vi.stubGlobal('ResizeObserver', FakeResizeObserver);
  vi.stubGlobal('matchMedia', () => ({ matches: false }));
  vi.stubGlobal('requestAnimationFrame', (cb: FrameRequestCallback) => {
    rafQueue.push(cb);
    return rafQueue.length;
  });
  vi.stubGlobal('cancelAnimationFrame', vi.fn());
  const viewport = document.createElement('div');
  try {
    viewport.className = 'conversation-scroll';
    document.body.appendChild(viewport);
    viewport.scrollTop = 200;
    Object.defineProperty(viewport, 'scrollHeight', { configurable: true, get: () => 2400 });
    Object.defineProperty(viewport, 'clientHeight', { configurable: true, get: () => 600 });
    vi.spyOn(viewport, 'getBoundingClientRect').mockReturnValue({
      top: 0,
      bottom: 600,
      left: 0,
      right: 800,
      width: 800,
      height: 600,
      x: 0,
      y: 0,
      toJSON: () => ({}),
    });

    const projection = {
      session_id: 'session-expand-anchor',
      runtime_instance_id: 'runtime',
      active: null,
      next_before_turn_task_id: null,
      turns: [
        {
          turn: {
            session_id: 'session-expand-anchor',
            turn_task_id: 'turn-expand',
            root_user_event_id: 'evt-expand',
            revision: '1',
            state: { state: 'completed', final_report: '完成' },
          },
          user_messages: [
            {
              event_id: 'evt-expand',
              text: '超长内容'.repeat(200),
              total_bytes: 2400,
              at: '2026-10-20T00:00:00Z',
              origin: { origin: 'user_input' },
            },
          ],
          assistant_messages: [],
          plan: null,
        },
      ],
    } as unknown as AgentSessionProjection;

    const { container } = render(
      <Conversation
        projection={projection}
        viewportRef={{ current: viewport }}
        onChanged={vi.fn()}
        loading={false}
        error={undefined}
        loadOlder={vi.fn()}
        loadTurnOlder={vi.fn()}
      />,
      { container: viewport },
    );

    const userBubble = container.querySelector('.agent-user-message') as HTMLElement;
    const inner = container.querySelector('.agent-user-message-inner') as HTMLElement;
    const process = container.querySelector('.agent-process') as HTMLElement;
    Object.defineProperty(inner, 'scrollHeight', { configurable: true, get: () => 2200 });
    let userExpanded = false;
    vi.spyOn(userBubble, 'getBoundingClientRect').mockImplementation(() => ({
      top: 160 - viewport.scrollTop,
      bottom: 160 - viewport.scrollTop + (userExpanded ? 2200 : 300),
      left: 0,
      right: 700,
      width: 700,
      height: userExpanded ? 2200 : 300,
      x: 0,
      y: 160 - viewport.scrollTop,
      toJSON: () => ({}),
    }));
    vi.spyOn(process, 'getBoundingClientRect').mockImplementation(() => ({
      top: 160 - viewport.scrollTop + (userExpanded ? 2200 : 300),
      bottom: 240 - viewport.scrollTop + (userExpanded ? 2200 : 300),
      left: 0,
      right: 700,
      width: 700,
      height: 80,
      x: 0,
      y: 160 - viewport.scrollTop + (userExpanded ? 2200 : 300),
      toJSON: () => ({}),
    }));

    act(() => {
      for (const item of resizeCallbacks) item.callback();
    });
    act(() => {
      viewport.dispatchEvent(new WheelEvent('wheel', { deltaY: -100 }));
      viewport.scrollTop = 200;
      viewport.dispatchEvent(new Event('scroll'));
    });

    const expandButton = screen.getByRole('button', { name: '展开全部' });
    fireEvent.click(expandButton);
    userExpanded = true;
    act(() => {
      const cb = rafQueue.shift();
      cb?.(performance.now() + 1000);
    });
    const convResize = resizeCallbacks.find(({ target }) =>
      target.classList.contains('agent-conversation'),
    );
    act(() => convResize?.callback());
    expect(viewport.scrollTop).toBe(200);
  } finally {
    viewport.remove();
    vi.unstubAllGlobals();
  }
});

test('loadNewer trims older turns at the top while anchoring the visible turn', async () => {
  const viewport = document.createElement('div');
  let scrollHeight = 2000;
  viewport.scrollTop = 600;
  Object.defineProperty(viewport, 'scrollHeight', { configurable: true, get: () => scrollHeight });
  Object.defineProperty(viewport, 'clientHeight', { configurable: true, get: () => 600 });
  vi.spyOn(viewport, 'getBoundingClientRect').mockImplementation(() => ({
    top: 0,
    bottom: 600,
    left: 0,
    right: 800,
    width: 800,
    height: 600,
    x: 0,
    y: 0,
    toJSON: () => ({}),
  }));

  const makeTurn = (id: string) =>
    ({
      turn: {
        session_id: 'session-load-newer',
        turn_task_id: id,
        revision: '1',
        state: { state: 'cancelled' },
      },
      user_messages: [],
      assistant_messages: [],
      plan: null,
    }) as unknown as AgentSessionProjection['turns'][number];

  const turn0 = makeTurn('turn-0');
  const turn1 = makeTurn('turn-1');
  const turn2 = makeTurn('turn-2');
  const makeProjection = (turns: AgentSessionProjection['turns']) =>
    ({
      session_id: 'session-load-newer',
      runtime_instance_id: 'runtime',
      active: null,
      next_before_turn_task_id: null,
      turns,
    }) as unknown as AgentSessionProjection;

  let turn1DocTop = 650;
  const rerenderRef: { current?: (p: AgentSessionProjection, hasNewer: boolean) => void } = {};
  const loadNewer = vi.fn(async (beforeCommit?: () => void) => {
    beforeCommit?.();
    turn1DocTop = 250;
    scrollHeight = 2000;
    rerenderRef.current?.(makeProjection([turn1, turn2]), false);
    return true;
  });

  const { rerender } = render(
    <Conversation
      projection={makeProjection([turn0, turn1])}
      viewportRef={{ current: viewport }}
      onChanged={vi.fn()}
      loading={false}
      error={undefined}
      loadOlder={vi.fn()}
      loadNewer={loadNewer}
      hasNewerTurns
      newerCursor="cached-newer:turn-2"
      loadTurnOlder={vi.fn()}
    />,
  );
  rerenderRef.current = (next, hasNewer) =>
    rerender(
      <Conversation
        projection={next}
        viewportRef={{ current: viewport }}
        onChanged={vi.fn()}
        loading={false}
        error={undefined}
        loadOlder={vi.fn()}
        loadNewer={loadNewer}
        hasNewerTurns={hasNewer}
        newerCursor={hasNewer ? 'cached-newer:turn-2' : null}
        loadTurnOlder={vi.fn()}
      />,
    );

  const turn1El = document.querySelector('.agent-turn[data-turn-id="turn-1"]') as HTMLElement;
  vi.spyOn(turn1El, 'getBoundingClientRect').mockImplementation(() => {
    const top = turn1DocTop - viewport.scrollTop;
    return {
      top,
      bottom: top + 500,
      left: 0,
      right: 800,
      width: 800,
      height: 500,
      x: 0,
      y: top,
      toJSON: () => ({}),
    };
  });

  const observer = observers.find(({ element }) =>
    element.matches('.agent-history-sentinel[data-history-cursor="cached-newer:turn-2"]'),
  );
  expect(observer).toBeDefined();
  await act(async () => {
    observer!.callback([{ isIntersecting: true, target: observer!.element }]);
  });
  expect(loadNewer).toHaveBeenCalledTimes(1);
  expect(viewport.scrollTop).toBe(200);
});
