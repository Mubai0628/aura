import type { AgentInboxProjection, AgentSessionProjection } from '@aura/contracts/generated';
import { act, cleanup, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { Conversation } from './Conversation';
import { InboxPanel } from './InboxPanel';
import {
  createMessageFlight,
  FLIGHT_EASE_X,
  FLIGHT_EASE_Y,
  hasActiveFlight,
  isFlightPlayed,
  markFlightPlayed,
  measureSendOrigin,
  recordQueueFlight,
  resetMessageFlightsForTests,
} from './message-flight';
import { endSending, resetSendingForTests, startSending } from './sending';

let nowMs = 0;
let rafCallbacks: Array<{ id: number; callback: FrameRequestCallback }> = [];
let nextRafId = 1;
let reducedMotion = false;

function makeTurn(
  turnId: string,
  eventId: string,
  text: string,
  state: 'running' | 'completed' = 'running',
) {
  return {
    turn: {
      mode: 'normal',
      state:
        state === 'completed' ? { state: 'completed', final_report: '好的' } : { state: 'running' },
      session_id: 'ses_1',
      turn_task_id: turnId,
      revision: '1',
      root_user_event_id: eventId,
    },
    user_messages: [
      {
        event_id: eventId,
        text,
        total_bytes: new TextEncoder().encode(text).length,
        at: '2026-12-22T12:00:00Z',
        origin: { origin: 'user_input' },
      },
    ],
    assistant_messages: [],
  };
}

function makeProjection(
  turns: ReturnType<typeof makeTurn>[],
  inboxMessages: AgentInboxProjection['messages'] = [],
  activeTurnId?: string,
): AgentSessionProjection {
  return {
    session_id: 'ses_1',
    runtime_instance_id: 'rt_1',
    active: activeTurnId
      ? {
          turn: { turn_task_id: activeTurnId, agent_run_id: 'run_1' },
          run: { agent_run_id: 'run_1', revision: '1', state: { state: 'running' } },
          pending_approval_ids: [],
          pending_query: null,
          pending_query_deadline_at: null,
        }
      : null,
    turns,
    inbox: {
      session_id: 'ses_1',
      revision: '1',
      paused: false,
      pause_reason: null,
      messages: inboxMessages,
    },
  } as unknown as AgentSessionProjection;
}

function rectOf(left: number, top: number, width: number, height: number): DOMRect {
  return {
    left,
    top,
    width,
    height,
    right: left + width,
    bottom: top + height,
    x: left,
    y: top,
    toJSON: () => ({}),
  } as DOMRect;
}

beforeEach(() => {
  nowMs = 1000;
  rafCallbacks = [];
  nextRafId = 1;
  reducedMotion = false;
  resetSendingForTests();
  resetMessageFlightsForTests();

  vi.spyOn(performance, 'now').mockImplementation(() => nowMs);
  vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) => {
    const id = nextRafId;
    nextRafId += 1;
    rafCallbacks.push({ id, callback });
    return id;
  });
  vi.stubGlobal('cancelAnimationFrame', (id: number) => {
    rafCallbacks = rafCallbacks.filter((item) => item.id !== id);
  });
  Object.defineProperty(window, 'matchMedia', {
    configurable: true,
    value: (query: string) => ({
      matches: query.includes('prefers-reduced-motion') ? reducedMotion : false,
      media: query,
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
      addListener: vi.fn(),
      removeListener: vi.fn(),
      dispatchEvent: vi.fn(),
    }),
  });
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  resetSendingForTests();
  resetMessageFlightsForTests();
});

test('measureSendOrigin accounts for padding and scrollTop', () => {
  const area = document.createElement('textarea');
  area.style.paddingLeft = '12px';
  area.style.paddingTop = '8px';
  area.scrollTop = 20;
  vi.spyOn(area, 'getBoundingClientRect').mockReturnValue(rectOf(100, 500, 400, 80));
  expect(measureSendOrigin(area)).toBeUndefined();
  document.body.appendChild(area);
  try {
    expect(measureSendOrigin(area)).toEqual({ x: 112, y: 488 });
  } finally {
    area.remove();
  }
});

test('flight bezier curves match endpoints and diverge along an arc', () => {
  expect(FLIGHT_EASE_X(0)).toBe(0);
  expect(FLIGHT_EASE_X(1)).toBe(1);
  expect(FLIGHT_EASE_Y(0)).toBe(0);
  expect(FLIGHT_EASE_Y(1)).toBe(1);
  expect(FLIGHT_EASE_X(0.3)).toBeGreaterThan(FLIGHT_EASE_Y(0.3));
});

interface RecordedAnimation {
  el: HTMLElement;
  keyframes: Keyframe[];
  options: KeyframeAnimationOptions | undefined;
  cancel: ReturnType<typeof vi.fn>;
  onfinish: (() => void) | null;
}

function installAnimateMock(): RecordedAnimation[] {
  const recorded: RecordedAnimation[] = [];
  Object.defineProperty(HTMLElement.prototype, 'animate', {
    configurable: true,
    value(this: HTMLElement, keyframes: Keyframe[], options?: KeyframeAnimationOptions) {
      const entry: RecordedAnimation = {
        el: this,
        keyframes,
        options,
        cancel: vi.fn(),
        onfinish: null,
      };
      recorded.push(entry);
      return entry;
    },
  });
  return recorded;
}

test('idle send plays GPU WAAPI ghost flight, tracks arrived turn mid-flight, and finishes cleanly', () => {
  const animations = installAnimateMock();
  const host = document.createElement('div');
  const viewport = document.createElement('div');
  document.body.appendChild(host);
  document.body.appendChild(viewport);
  try {
    vi.spyOn(host, 'getBoundingClientRect').mockReturnValue(rectOf(100, 60, 800, 700));
    const originalRect = HTMLElement.prototype.getBoundingClientRect;
    let bubbleTop = 320;
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (
      this: HTMLElement,
    ) {
      if (
        this.classList.contains('agent-sending') &&
        !this.classList.contains('agent-sending-flight')
      ) {
        return rectOf(560, bubbleTop, 200, 40);
      }
      if (
        this.classList.contains('agent-user-message') &&
        !this.classList.contains('agent-sending-flight')
      ) {
        return rectOf(560, bubbleTop, 200, 40);
      }
      if (this.classList.contains('agent-message-text')) {
        return rectOf(576, bubbleTop + 6, 168, 28);
      }
      return originalRect.call(this);
    });

    const flight = createMessageFlight({ x: 180, y: 660 });
    startSending('ses_1', {
      text: '你好世界',
      files: [],
      afterTurnId: 'turn_1',
      flight,
    });
    const baseProps = {
      sessionId: 'ses_1',
      viewportRef: { current: viewport },
      flightHost: host,
      onChanged: vi.fn(),
      loading: false,
      error: undefined,
      loadOlder: vi.fn(),
      loadTurnOlder: vi.fn(),
    };
    const initial = makeProjection([makeTurn('turn_1', 'evt_1', '上一轮', 'completed')]);
    const { rerender } = render(<Conversation {...baseProps} projection={initial} />);

    const ghostY = host.querySelector<HTMLElement>('.agent-sending-flight-y');
    const ghost = host.querySelector<HTMLElement>('.agent-sending-flight');
    expect(ghostY).not.toBeNull();
    expect(ghost).not.toBeNull();
    expect(ghost?.querySelector('.agent-message-text')?.textContent).toBe('你好世界');
    expect(ghost?.dataset.collapsed).toBeUndefined();
    expect(isFlightPlayed(flight.id)).toBe(true);
    expect(
      document
        .querySelector('.agent-sending:not(.agent-sending-flight)')
        ?.classList.contains('agent-flight-hidden'),
    ).toBe(true);
    expect(ghostY?.style.left).toBe('460px');
    expect(ghostY?.style.top).toBe('260px');
    expect(rafCallbacks).toHaveLength(0);

    const ghostYAnim = animations.find((a) => a.el === ghostY);
    const ghostXAnim = animations.find((a) => a.el === ghost);
    expect(ghostYAnim?.keyframes).toEqual([
      { transform: 'translate3d(0, 334px, 0)' },
      { transform: 'translate3d(0, 0, 0)' },
    ]);
    expect(ghostYAnim?.options).toEqual({
      duration: 520,
      easing: 'cubic-bezier(0.44, 0.06, 0.18, 1)',
      fill: 'both',
    });
    expect(ghostXAnim?.keyframes).toEqual([
      { transform: 'translate3d(-396px, 0, 0)' },
      { transform: 'translate3d(0, 0, 0)' },
    ]);
    expect(ghostXAnim?.options).toEqual({
      duration: 520,
      easing: 'cubic-bezier(0.38, 0.12, 0.2, 1)',
      fill: 'both',
    });

    // Core replies fast mid-flight: arrived turn stays hidden until flight finishes.
    bubbleTop = 280;
    const arrived = makeProjection([
      makeTurn('turn_1', 'evt_1', '上一轮', 'completed'),
      makeTurn('turn_2', 'evt_2', '你好世界', 'running'),
    ]);
    rerender(<Conversation {...baseProps} projection={arrived} />);
    const arrivedBubble = document.querySelector(
      '.agent-turn[data-turn-id="turn_2"] .agent-user-message',
    );
    expect(arrivedBubble?.classList.contains('agent-flight-hidden')).toBe(true);
    expect(hasActiveFlight('ses_1')).toBe(true);

    // Finish WAAPI animation: ghost unmounts and real message becomes visible.
    act(() => {
      ghostYAnim?.onfinish?.();
    });
    expect(hasActiveFlight('ses_1')).toBe(false);
    expect(host.querySelector('.agent-sending-flight')).toBeNull();
    expect(
      document
        .querySelector('.agent-turn[data-turn-id="turn_2"] .agent-user-message')
        ?.classList.contains('agent-flight-hidden'),
    ).toBe(false);
  } finally {
    delete (HTMLElement.prototype as { animate?: unknown }).animate;
    host.remove();
    viewport.remove();
  }
});

test('repeated identical text with afterTurnId still shows sending and flies', () => {
  const host = document.createElement('div');
  const viewport = document.createElement('div');
  document.body.appendChild(host);
  document.body.appendChild(viewport);
  try {
    startSending('ses_1', {
      text: '继续',
      files: [],
      afterTurnId: 'turn_1',
      flight: createMessageFlight({ x: 120, y: 600 }),
    });
    render(
      <Conversation
        sessionId="ses_1"
        projection={makeProjection([makeTurn('turn_1', 'evt_1', '继续', 'completed')])}
        viewportRef={{ current: viewport }}
        flightHost={host}
        onChanged={vi.fn()}
        loading={false}
        error={undefined}
        loadOlder={vi.fn()}
        loadTurnOlder={vi.fn()}
      />,
    );
    expect(screen.getByText('发送中')).toBeTruthy();
    expect(host.querySelector('.agent-sending-flight')).not.toBeNull();
  } finally {
    host.remove();
    viewport.remove();
  }
});

test('mid-flight send rejection aborts flight and unmounts ghost', () => {
  const host = document.createElement('div');
  const viewport = document.createElement('div');
  document.body.appendChild(host);
  document.body.appendChild(viewport);
  try {
    startSending('ses_1', {
      text: '会被拒绝',
      files: [],
      afterTurnId: 'turn_1',
      flight: createMessageFlight({ x: 120, y: 600 }),
    });
    render(
      <Conversation
        sessionId="ses_1"
        projection={makeProjection([makeTurn('turn_1', 'evt_1', '上一轮', 'completed')])}
        viewportRef={{ current: viewport }}
        flightHost={host}
        onChanged={vi.fn()}
        loading={false}
        error={undefined}
        loadOlder={vi.fn()}
        loadTurnOlder={vi.fn()}
      />,
    );
    expect(host.querySelector('.agent-sending-flight')).not.toBeNull();
    act(() => endSending('ses_1'));
    expect(host.querySelector('.agent-sending-flight')).toBeNull();
  } finally {
    host.remove();
    viewport.remove();
  }
});

test('already-played flight and reduced-motion skip overlay animation', () => {
  const host = document.createElement('div');
  const viewport = document.createElement('div');
  document.body.appendChild(host);
  document.body.appendChild(viewport);
  try {
    const alreadyPlayed = createMessageFlight({ x: 120, y: 600 });
    markFlightPlayed(alreadyPlayed.id);
    startSending('ses_1', { text: '首条消息', files: [], flight: alreadyPlayed });
    const { rerender } = render(
      <Conversation
        sessionId="ses_1"
        projection={undefined}
        viewportRef={{ current: viewport }}
        flightHost={host}
        onChanged={vi.fn()}
        loading={false}
        error={undefined}
        loadOlder={vi.fn()}
        loadTurnOlder={vi.fn()}
      />,
    );
    expect(host.querySelector('.agent-sending-flight')).toBeNull();

    reducedMotion = true;
    startSending('ses_1', {
      text: '减少动态',
      files: [],
      flight: createMessageFlight({ x: 120, y: 600 }),
    });
    rerender(
      <Conversation
        sessionId="ses_1"
        projection={undefined}
        viewportRef={{ current: viewport }}
        flightHost={host}
        onChanged={vi.fn()}
        loading={false}
        error={undefined}
        loadOlder={vi.fn()}
        loadTurnOlder={vi.fn()}
      />,
    );
    expect(host.querySelector('.agent-sending-flight')).toBeNull();
  } finally {
    host.remove();
    viewport.remove();
  }
});

test('queue send animates newly added InboxPanel row and 立即追加 flies PendingAddition', async () => {
  const user = userEvent.setup();
  const mutateAgentInbox = vi.fn().mockResolvedValue({ ok: true, value: {} });
  Object.defineProperty(window, 'aura', {
    configurable: true,
    value: { v1: { mutateAgentInbox } },
  });
  const animateMock = vi.fn(() => ({ cancel: vi.fn(), finished: Promise.resolve() }));
  Object.defineProperty(HTMLElement.prototype, 'animate', {
    configurable: true,
    value: animateMock,
  });

  const emptyInbox: AgentInboxProjection = {
    session_id: 'ses_1',
    revision: '1',
    paused: false,
    pause_reason: null,
    messages: [],
  } as unknown as AgentInboxProjection;
  const queuedMessage = {
    message_id: 'msg_q1',
    created_at: '2026-12-22T12:00:00Z',
    destination: { lane: 'next_turn' as const },
    text: '排队消息',
  };
  const withQueued = {
    ...emptyInbox,
    revision: '2',
    messages: [queuedMessage],
  } as unknown as AgentInboxProjection;

  const { rerender } = render(
    <InboxPanel inbox={emptyInbox} activeTurn="turn_1" onChanged={vi.fn()} />,
  );
  recordQueueFlight('ses_1', { x: 100, y: 600 });
  rerender(<InboxPanel inbox={withQueued} activeTurn="turn_1" onChanged={vi.fn()} />);
  expect(animateMock).toHaveBeenCalledTimes(2);

  // Clicking 立即追加 records an addition flight consumed by Conversation.
  await user.click(screen.getByRole('button', { name: '立即追加' }));
  expect(mutateAgentInbox).toHaveBeenCalledWith({
    session_id: 'ses_1',
    expected_revision: '2',
    action: { action: 'append', message_id: 'msg_q1', turn_task_id: 'turn_1' },
  });

  const host = document.createElement('div');
  const viewport = document.createElement('div');
  document.body.appendChild(host);
  document.body.appendChild(viewport);
  try {
    const running = makeProjection(
      [makeTurn('turn_1', 'evt_1', '正在执行', 'running')],
      [],
      'turn_1',
    );
    const view = render(
      <Conversation
        sessionId="ses_1"
        projection={running}
        viewportRef={{ current: viewport }}
        flightHost={host}
        onChanged={vi.fn()}
        loading={false}
        error={undefined}
        loadOlder={vi.fn()}
        loadTurnOlder={vi.fn()}
      />,
    );
    const appended = makeProjection(
      [makeTurn('turn_1', 'evt_1', '正在执行', 'running')],
      [
        {
          message_id: 'msg_q1',
          created_at: '2026-12-22T12:00:00Z',
          destination: { lane: 'addition', turn_task_id: 'turn_1' },
          text: '排队消息',
        } as unknown as AgentInboxProjection['messages'][number],
      ],
      'turn_1',
    );
    view.rerender(
      <Conversation
        sessionId="ses_1"
        projection={appended}
        viewportRef={{ current: viewport }}
        flightHost={host}
        onChanged={vi.fn()}
        loading={false}
        error={undefined}
        loadOlder={vi.fn()}
        loadTurnOlder={vi.fn()}
      />,
    );
    expect(host.querySelector('.agent-sending-flight .agent-message-text')?.textContent).toBe(
      '排队消息',
    );
    expect(host.querySelector('.agent-sending-flight')?.getAttribute('data-collapsed')).toBeNull();
    expect(
      document
        .querySelector('.agent-pending-addition[data-addition-id="msg_q1"]')
        ?.classList.contains('agent-flight-hidden'),
    ).toBe(true);
  } finally {
    host.remove();
    viewport.remove();
  }
});

test('long outgoing message clamps SendingMessage and ghost flight from frame 0 using composerBox origin', () => {
  const animations = installAnimateMock();
  const host = document.createElement('div');
  const viewport = document.createElement('div');
  viewport.className = 'conversation-scroll';
  document.body.appendChild(host);
  document.body.appendChild(viewport);
  try {
    Object.defineProperty(viewport, 'clientHeight', { configurable: true, value: 600 });
    Object.defineProperty(HTMLElement.prototype, 'scrollHeight', {
      configurable: true,
      get() {
        return (this as HTMLElement).classList.contains('agent-user-message-inner') ? 2000 : 0;
      },
    });
    vi.spyOn(host, 'getBoundingClientRect').mockReturnValue(rectOf(100, 60, 800, 700));
    const originalRect = HTMLElement.prototype.getBoundingClientRect;
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (
      this: HTMLElement,
    ) {
      if (
        this.classList.contains('agent-sending') &&
        !this.classList.contains('agent-sending-flight')
      ) {
        return rectOf(300, 260, 500, 280);
      }
      if (
        this.classList.contains('agent-user-message-clip') &&
        !this.closest('.agent-sending-flight')
      ) {
        return rectOf(316, 266, 468, 252);
      }
      if (this.classList.contains('agent-message-text')) {
        return rectOf(316, 266, 468, 252);
      }
      return originalRect.call(this);
    });

    // Deeply negative `from.y` simulates a long pasted draft scrolled inside the composer textarea.
    const flight = createMessageFlight(
      { x: 140, y: -1800 },
      { left: 130, top: 610, width: 620, height: 110 },
    );
    const longText = Array.from({ length: 120 }, (_, i) => `第 ${i + 1} 行长消息内容`).join('\n');
    startSending('ses_1', {
      text: longText,
      files: [],
      afterTurnId: undefined,
      flight,
    });

    render(
      <Conversation
        sessionId="ses_1"
        projection={makeProjection([])}
        viewportRef={{ current: viewport }}
        flightHost={host}
        onChanged={vi.fn()}
        loading={false}
        error={undefined}
        loadOlder={vi.fn()}
        loadTurnOlder={vi.fn()}
      />,
      { container: viewport },
    );

    const sending = document.querySelector<HTMLElement>(
      '.agent-sending:not(.agent-sending-flight)',
    );
    expect(sending?.dataset.collapsed).toBe('true');
    const sendingClip = sending?.querySelector<HTMLElement>('.agent-user-message-clip');
    expect(sendingClip?.style.height).toBe('252px');
    expect(sending?.textContent).toContain('展开全部');

    const ghostY = host.querySelector<HTMLElement>('.agent-sending-flight-y');
    const ghost = host.querySelector<HTMLElement>('.agent-sending-flight');
    expect(ghostY).not.toBeNull();
    expect(ghost).not.toBeNull();
    expect(ghost?.dataset.collapsed).toBe('true');
    const ghostClip = ghost?.querySelector<HTMLElement>('.agent-user-message-clip');
    expect(ghostClip?.dataset.collapsed).toBe('true');
    expect(ghostClip?.style.height).toBe('252px');
    // Must launch near the visible composer box (y around 552 in host coordinates), NOT -1860!
    const ghostYAnim = animations.find((a) => a.el === ghostY);
    const startTransform = String(ghostYAnim?.keyframes[0]?.transform ?? '');
    const match = startTransform.match(/translate3d\(([^,]+)(?:px)?,\s*([^,]+)px/u);
    expect(match).not.toBeNull();
    const startY = (parseFloat(ghostY!.style.top) || 0) + Number(match![2]);
    expect(startY).toBeGreaterThan(500);
    expect(startY).toBeLessThan(600);
  } finally {
    delete (HTMLElement.prototype as { animate?: unknown }).animate;
    delete (HTMLElement.prototype as { scrollHeight?: number }).scrollHeight;
    host.remove();
    viewport.remove();
  }
});

test('transient idle inbox snapshot mid-flight suppresses InboxPanel and never hijacks target to previous turn', () => {
  const animations = installAnimateMock();
  const host = document.createElement('div');
  const viewport = document.createElement('div');
  document.body.appendChild(host);
  document.body.appendChild(viewport);
  try {
    vi.spyOn(host, 'getBoundingClientRect').mockReturnValue(rectOf(100, 60, 800, 700));
    const originalRect = HTMLElement.prototype.getBoundingClientRect;
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (
      this: HTMLElement,
    ) {
      if (this.closest('.agent-turn[data-turn-id="turn_1"]')) {
        if (this.classList.contains('agent-message-text')) return rectOf(576, 86, 168, 28);
        if (this.classList.contains('agent-user-message')) return rectOf(560, 80, 200, 40);
      }
      if (
        this.classList.contains('agent-sending') &&
        !this.classList.contains('agent-sending-flight')
      ) {
        return rectOf(560, 320, 200, 40);
      }
      if (this.closest('.agent-turn[data-turn-id="turn_2"]')) {
        if (this.classList.contains('agent-message-text')) return rectOf(576, 326, 168, 28);
        if (this.classList.contains('agent-user-message')) return rectOf(560, 320, 200, 40);
      }
      if (this.classList.contains('agent-message-text')) {
        return rectOf(576, 326, 168, 28);
      }
      return originalRect.call(this);
    });

    startSending('ses_1', {
      text: '你好世界',
      files: [],
      afterTurnId: 'turn_1',
      flight: createMessageFlight({ x: 180, y: 660 }),
    });
    const baseProps = {
      sessionId: 'ses_1',
      viewportRef: { current: viewport },
      flightHost: host,
      onChanged: vi.fn(),
      loading: false,
      error: undefined,
      loadOlder: vi.fn(),
      loadTurnOlder: vi.fn(),
    };
    const renderBoth = (projection: AgentSessionProjection) => (
      <>
        <InboxPanel
          inbox={projection.inbox}
          activeTurn={projection.active?.turn.turn_task_id}
          onChanged={vi.fn()}
        />
        <Conversation {...baseProps} projection={projection} />
      </>
    );

    const initial = makeProjection([makeTurn('turn_1', 'evt_1', '上一轮', 'completed')]);
    const { rerender } = render(renderBoth(initial));

    const intermediate = makeProjection(
      [makeTurn('turn_1', 'evt_1', '上一轮', 'completed')],
      [
        {
          message_id: 'm1',
          created_at: '2026-12-24T12:00:00Z',
          destination: { lane: 'next_turn' as const },
          text: '你好世界',
        } as unknown as AgentInboxProjection['messages'][number],
      ],
    );
    rerender(renderBoth(intermediate));

    expect(screen.queryByRole('region', { name: '消息队列' })).toBeNull();
    expect(document.querySelector('.agent-sending:not(.agent-sending-flight)')).not.toBeNull();
    expect(
      document
        .querySelector('.agent-turn[data-turn-id="turn_1"] .agent-user-message')
        ?.classList.contains('agent-flight-hidden'),
    ).toBe(false);

    // Ghost landing target must aim at y=320 (host-relative 260), NOT turn_1 at y=80 (20).
    const ghostY = host.querySelector<HTMLElement>('.agent-sending-flight-y');
    expect(parseFloat(ghostY?.style.top ?? '0')).toBeGreaterThan(200);
    const ghostYAnim = animations.find((a) => a.el === ghostY);

    const arrived = makeProjection([
      makeTurn('turn_1', 'evt_1', '上一轮', 'completed'),
      makeTurn('turn_2', 'evt_2', '你好世界', 'running'),
    ]);
    rerender(renderBoth(arrived));
    act(() => {
      ghostYAnim?.onfinish?.();
    });
    expect(hasActiveFlight('ses_1')).toBe(false);
    expect(host.querySelector('.agent-sending-flight')).toBeNull();
    expect(
      document
        .querySelector('.agent-turn[data-turn-id="turn_2"] .agent-user-message')
        ?.classList.contains('agent-flight-hidden'),
    ).toBe(false);
  } finally {
    delete (HTMLElement.prototype as { animate?: unknown }).animate;
    host.remove();
    viewport.remove();
  }
});

test('paused queue during idle send still renders InboxPanel immediately', () => {
  startSending('ses_1', {
    text: '会暂停',
    files: [],
    afterTurnId: 'turn_1',
    flight: createMessageFlight({ x: 180, y: 660 }),
  });
  const pausedInbox: AgentInboxProjection = {
    session_id: 'ses_1',
    revision: '2',
    paused: true,
    pause_reason: 'agent.model_binding_required',
    messages: [
      {
        message_id: 'm_paused',
        created_at: '2026-12-24T12:00:00Z',
        destination: { lane: 'next_turn' },
        text: '会暂停',
      },
    ],
  } as unknown as AgentInboxProjection;
  render(<InboxPanel inbox={pausedInbox} activeTurn={undefined} onChanged={vi.fn()} />);
  expect(screen.getByRole('region', { name: '消息队列' })).toBeTruthy();
  expect(screen.getByRole('alert').textContent).toContain('请先选择模型');
});

test('progressive displacement animates conversation-column via GPU WAAPI without rAF loop or follow button', () => {
  const animations = installAnimateMock();
  const host = document.createElement('div');
  const viewport = document.createElement('div');
  viewport.className = 'conversation-scroll';
  const column = document.createElement('div');
  column.className = 'conversation-column';
  viewport.appendChild(column);
  document.body.appendChild(host);
  document.body.appendChild(viewport);
  try {
    let currentTop = 600;
    const totalScrollHeight = 1400;
    const clientHeight = 600;
    Object.defineProperty(viewport, 'clientHeight', { configurable: true, value: clientHeight });
    Object.defineProperty(viewport, 'scrollHeight', {
      configurable: true,
      value: totalScrollHeight,
    });
    Object.defineProperty(viewport, 'scrollTop', {
      configurable: true,
      get: () => currentTop,
      set: (value: number) => {
        currentTop = Math.max(0, Math.min(value, totalScrollHeight - clientHeight));
      },
    });
    vi.spyOn(host, 'getBoundingClientRect').mockReturnValue(rectOf(100, 60, 800, 700));
    const originalRect = HTMLElement.prototype.getBoundingClientRect;
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (
      this: HTMLElement,
    ) {
      if (
        this.classList.contains('agent-sending') &&
        !this.classList.contains('agent-sending-flight')
      ) {
        return rectOf(560, 480 + (600 - currentTop), 200, 40);
      }
      if (this.classList.contains('agent-message-text')) {
        return rectOf(576, 486 + (600 - currentTop), 168, 28);
      }
      return originalRect.call(this);
    });

    startSending('ses_1', {
      text: '渐进占位',
      files: [],
      afterTurnId: 'turn_1',
      flight: createMessageFlight({ x: 180, y: 620 }),
    });
    render(
      <Conversation
        sessionId="ses_1"
        projection={makeProjection([makeTurn('turn_1', 'evt_1', '上一轮', 'completed')])}
        viewportRef={{ current: viewport }}
        flightHost={host}
        onChanged={vi.fn()}
        loading={false}
        error={undefined}
        loadOlder={vi.fn()}
        loadTurnOlder={vi.fn()}
      />,
      { container: column },
    );

    // Viewport settles once to maxScroll=800; column animates from +200px down to 0 on GPU.
    expect(viewport.scrollTop).toBe(800);
    expect(rafCallbacks).toHaveLength(0);
    expect(viewport.querySelector('.agent-follow')).toBeNull();

    const columnAnim = animations.find((a) => a.el === column);
    expect(columnAnim?.keyframes).toEqual([
      { transform: 'translate3d(0, 200px, 0)' },
      { transform: 'translate3d(0, 0, 0)' },
    ]);
    expect(columnAnim?.options).toEqual({
      duration: 520,
      easing: 'cubic-bezier(0.44, 0.06, 0.18, 1)',
      fill: 'both',
    });

    const ghostY = host.querySelector<HTMLElement>('.agent-sending-flight-y');
    const ghostYAnim = animations.find((a) => a.el === ghostY);

    // Wheel up cancels column displacement animation immediately.
    act(() => {
      viewport.dispatchEvent(new WheelEvent('wheel', { deltaY: -100 }));
    });
    expect(columnAnim?.cancel).toHaveBeenCalled();

    // Complete flight: ghost unmounts without follow button.
    act(() => {
      ghostYAnim?.onfinish?.();
    });
    expect(hasActiveFlight('ses_1')).toBe(false);
    expect(host.querySelector('.agent-sending-flight')).toBeNull();
    expect(viewport.querySelector('.agent-follow')).toBeNull();
  } finally {
    delete (HTMLElement.prototype as { animate?: unknown }).animate;
    host.remove();
    viewport.remove();
  }
});

test('caps progressive scroll projection so a transient scrollHeight spike never throws the ghost off-screen', () => {
  const host = document.createElement('div');
  const viewport = document.createElement('div');
  viewport.className = 'conversation-scroll';
  document.body.appendChild(host);
  document.body.appendChild(viewport);
  try {
    let currentTop = 0;
    const totalScrollHeight = 3600;
    const clientHeight = 600;
    Object.defineProperty(viewport, 'clientHeight', { configurable: true, value: clientHeight });
    Object.defineProperty(viewport, 'scrollHeight', {
      configurable: true,
      value: totalScrollHeight,
    });
    Object.defineProperty(viewport, 'scrollTop', {
      configurable: true,
      get: () => currentTop,
      set: (value: number) => {
        currentTop = Math.max(0, Math.min(value, totalScrollHeight - clientHeight));
      },
    });
    vi.spyOn(host, 'getBoundingClientRect').mockReturnValue(rectOf(100, 56, 800, 700));
    vi.spyOn(viewport, 'getBoundingClientRect').mockReturnValue(rectOf(100, 56, 800, 600));
    const originalRect = HTMLElement.prototype.getBoundingClientRect;
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (
      this: HTMLElement,
    ) {
      if (
        this.classList.contains('agent-sending') &&
        !this.classList.contains('agent-sending-flight')
      ) {
        return rectOf(560, 90, 200, 40);
      }
      if (this.classList.contains('agent-message-text')) {
        return rectOf(576, 96, 168, 28);
      }
      return originalRect.call(this);
    });

    startSending('ses_1', {
      text: '长消息防飞出',
      files: [],
      afterTurnId: undefined,
      flight: createMessageFlight({ x: 180, y: 620 }),
    });
    render(
      <Conversation
        sessionId="ses_1"
        projection={makeProjection([])}
        viewportRef={{ current: viewport }}
        flightHost={host}
        onChanged={vi.fn()}
        loading={false}
        error={undefined}
        loadOlder={vi.fn()}
        loadTurnOlder={vi.fn()}
      />,
      { container: viewport },
    );

    const ghostY = host.querySelector<HTMLElement>('.agent-sending-flight-y');
    expect(parseFloat(ghostY?.style.top ?? '0')).toBeGreaterThan(0);
    expect(viewport.scrollTop).toBeLessThanOrEqual(20);
  } finally {
    host.remove();
    viewport.remove();
  }
});

test('rich attachments render above text in ghost, SendingMessage, and landed UserMessage outside clip', () => {
  const host = document.createElement('div');
  const viewport = document.createElement('div');
  document.body.append(host, viewport);
  try {
    const imgUrl = 'data:image/png;base64,iVBORw0KGgoAAAAN';
    startSending('ses_att', {
      text: '长消息'.repeat(400),
      files: ['shot.png', 'spec.pdf'],
      attachments: [
        { id: 'img-1', kind: 'image', name: 'shot.png', src: imgUrl },
        { id: 'file-1', kind: 'file', name: 'spec.pdf', bytes: 2048 },
      ],
      flight: createMessageFlight({ x: 100, y: 500 }),
    });
    const baseProps = {
      sessionId: 'ses_att',
      viewportRef: { current: viewport },
      flightHost: host,
      onChanged: vi.fn(),
      loading: false,
      error: undefined,
      loadOlder: vi.fn(),
      loadTurnOlder: vi.fn(),
    };
    const { rerender } = render(<Conversation {...baseProps} projection={makeProjection([])} />);
    const ghost = host.querySelector('.agent-sending-flight')!;
    expect(ghost.querySelector('img[alt="shot.png"]')?.getAttribute('src')).toBe(imgUrl);
    expect(ghost.querySelector('.attachment-file-card')?.textContent).toContain('spec.pdf');
    expect(ghost.firstElementChild?.classList.contains('message-attachments')).toBe(true);
    expect(ghost.querySelector('.agent-user-message-clip .message-attachments')).toBeNull();
    const sendingBubble = screen.getByText('发送中').closest('article')!;
    expect(sendingBubble.firstElementChild?.classList.contains('message-attachments')).toBe(true);
    act(() => endSending('ses_att'));
    const turn = makeTurn('turn_att', 'evt_att', '正文', 'completed');
    const landed = makeProjection([
      {
        ...turn,
        user_messages: [
          {
            ...turn.user_messages[0]!,
            attachments: [{ kind: 'file', name: 'spec.pdf', path: 'spec.pdf', byte_length: 2048 }],
          } as (typeof turn.user_messages)[number],
        ],
      },
    ]);
    rerender(<Conversation {...baseProps} projection={{ ...landed, session_id: 'ses_att' }} />);
    const userArticle = document.querySelector('.agent-user-message')!;
    expect(userArticle.firstElementChild?.classList.contains('message-attachments')).toBe(true);
    expect(userArticle.querySelector('.agent-user-message-clip .message-attachments')).toBeNull();
  } finally {
    host.remove();
    viewport.remove();
  }
});
