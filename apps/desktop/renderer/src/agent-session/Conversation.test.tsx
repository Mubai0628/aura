// eslint-disable-next-line no-restricted-imports -- a test reads its stylesheet: Vitest hands a CSS import over empty, and the rule is for the renderer's own code.
import { readFileSync } from 'node:fs';
import type { AgentSessionProjection } from '@aura/contracts/generated';
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { Conversation } from './Conversation';
import { acceptSending, resetSendingForTests, startSending } from './sending';

const related = vi.fn();
/** A controllable IntersectionObserver: the sentinel is only reached when a
 *  test says the viewport arrived at it. */
const observers: { callback: (entries: unknown[]) => void; element: Element }[] = [];
beforeEach(() => {
  related.mockReset().mockResolvedValue({ ok: true, value: {} });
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
    value: { v1: { startRelatedAgentTurn: related } },
  });
});
afterEach(() => {
  cleanup();
  resetSendingForTests();
});

function show(
  state: 'cancelled' | 'failed' | 'recovery_required' | 'completed',
  withPlan = false,
  peerInput?: AgentSessionProjection['turns'][number]['peer_input'],
) {
  const projection = {
    session_id: 'session',
    runtime_instance_id: 'runtime',
    active: null,
    turns: [
      {
        turn: {
          mode: withPlan ? 'plan' : 'normal',
          state:
            state === 'completed' ? { state: 'completed', final_report: '计划已完成' } : { state },
          session_id: 'session',
          turn_task_id: 'interrupted',
          revision: '4',
        },
        user_messages: [],
        peer_input: peerInput,
        assistant_messages: [],
        plan: withPlan
          ? {
              revision: '1',
              original_user_goal: '实现功能',
              plan: {
                current_project_state: '尚未实施',
                requirements: ['覆盖验收'],
                steps: [
                  {
                    id: 'one',
                    description: '编写实现',
                    validation: '测试通过',
                    depends_on: [],
                  },
                ],
              },
            }
          : null,
      },
    ],
  } as unknown as AgentSessionProjection;
  render(
    <Conversation
      projection={projection}
      viewportRef={{ current: null }}
      onChanged={vi.fn()}
      loading={false}
      error={undefined}
      loadOlder={vi.fn()}
      loadTurnOlder={vi.fn()}
    />,
  );
}

test('the collaboration message and sender appear before the receiving turn’s reply', () => {
  show('completed', false, {
    delivery_id: 'evt_delivery',
    source_session_id: 'ses_sender',
    source_session_title: '拟定首版验收项',
    text: '核对离线启动和重开。',
  });
  const content = screen.getByRole('article', { name: '协作消息' });
  expect(content.textContent).toContain('来自 拟定首版验收项');
  expect(content.textContent).toContain('核对离线启动和重开。');
  expect(content.compareDocumentPosition(screen.getByText('计划已完成'))).toBe(
    Node.DOCUMENT_POSITION_FOLLOWING,
  );
});

test.each(['cancelled', 'failed', 'recovery_required'] as const)(
  '%s turns have no continue entry',
  (state) => {
    show(state);
    expect(screen.queryByRole('button', { name: '核对历史并继续任务' })).toBeNull();
    expect(screen.queryByText('调整恢复后的总预算')).toBeNull();
    expect(screen.queryByText(/恢复来源/)).toBeNull();
  },
);

// The way back to the latest message took 50 px of the conversation's flow: it made the content
// taller just as the reader scrolled up from the end, which pulled them back to the end, where it
// went away again - the view flashed. It sits in a dock of no height that is always there.
test('offering the way back never changes how tall the conversation is', () => {
  show('completed');
  const conversation = screen.getByLabelText('会话消息');
  expect(conversation.querySelector(':scope > .agent-follow-dock')).not.toBeNull();
  // Vitest hands a CSS import over empty, so the stylesheet is read as a file.
  const css = readFileSync(`${__dirname}/agent-session.css`, 'utf8').replace(
    /\/\*[\s\S]*?\*\//gu,
    '',
  );
  const rule = (selector: string) =>
    css.match(new RegExp(`(?:^|\\})\\s*${selector}\\s*\\{([^}]*)\\}`, 'u'))?.[1] ?? '';
  expect(rule('\\.agent-follow-dock')).toMatch(/position: sticky;/u);
  expect(rule('\\.agent-follow-dock')).toMatch(/height: 0;/u);
  expect(rule('\\.agent-follow')).toMatch(/position: absolute;/u);
  expect(rule('\\.agent-follow')).not.toMatch(/margin/u);
});

test('completed plan keeps the implement entry', async () => {
  show('completed', true);
  fireEvent.click(screen.getByRole('button', { name: '实施计划' }));
  await waitFor(() => expect(related).toHaveBeenCalledTimes(1));
  expect(related).toHaveBeenCalledWith({
    session_id: 'session',
    source_turn_task_id: 'interrupted',
    expected_revision: '4',
    kind: 'implement_plan',
    goal_budget: null,
  });
});

test('a plan that could not be implemented says why and what to do', async () => {
  related.mockResolvedValueOnce({
    ok: false,
    error: { code: 'task_lineage.revision_conflict', message: 'revision conflict' },
  });
  show('completed', true);
  fireEvent.click(screen.getByRole('button', { name: '实施计划' }));
  expect((await screen.findByRole('alert')).textContent).toBe(
    '计划刚刚有了变化，这次没有开始实施；请看最新的计划后再点“实施”。',
  );
  cleanup();
  related.mockResolvedValueOnce({
    ok: false,
    error: { code: 'agent.store_busy', message: 'agent.store_busy' },
  });
  show('completed', true);
  fireEvent.click(screen.getByRole('button', { name: '实施计划' }));
  expect((await screen.findByRole('alert')).textContent).toBe(
    '没能开始实施计划，计划保持原样；请稍后再点“实施”。',
  );
});

test('reaching the top pages earlier turns with no button and no jump', async () => {
  const loadOlder = vi.fn().mockResolvedValue(true);
  const viewport = document.createElement('div');
  let height = 1000;
  Object.defineProperty(viewport, 'scrollHeight', { configurable: true, get: () => height });
  viewport.scrollTop = 500;
  const projection = {
    session_id: 'session',
    runtime_instance_id: 'runtime',
    active: null,
    next_before_turn_task_id: 'turn-0',
    turns: [
      {
        turn: {
          session_id: 'session',
          turn_task_id: 'turn-1',
          revision: '1',
          state: { state: 'cancelled' },
        },
        user_messages: [],
        assistant_messages: [],
        plan: null,
      },
    ],
  } as unknown as AgentSessionProjection;
  render(
    <Conversation
      projection={projection}
      viewportRef={{ current: viewport }}
      onChanged={vi.fn()}
      loading={false}
      error={undefined}
      loadOlder={loadOlder}
      loadTurnOlder={vi.fn()}
    />,
  );
  // Earlier history is reached by scrolling, not by pressing anything.
  expect(screen.queryByRole('button', { name: '加载更早消息' })).toBeNull();
  const observer = observers.find(({ element }) =>
    element.matches('.agent-history-sentinel[data-history-cursor="turn-0"]'),
  );
  expect(observer).toBeDefined();
  const before = viewport.scrollTop;

  loadOlder.mockImplementation(async () => {
    // The page lands above the reader: the content grows by 400px.
    height = 1400;
    return true;
  });
  await act(async () => {
    observer!.callback([{ isIntersecting: true, target: observer!.element }]);
  });
  expect(loadOlder).toHaveBeenCalledTimes(1);
  // The reader keeps looking at the same line: the added height is compensated.
  await waitFor(() => expect(viewport.scrollTop - before).toBe(400));
});

test('a turn with earlier messages pages them from its own marker', async () => {
  const loadTurnOlder = vi.fn().mockResolvedValue(true);
  const projection = {
    session_id: 'session',
    runtime_instance_id: 'runtime',
    active: null,
    next_before_turn_task_id: null,
    turns: [
      {
        turn: {
          session_id: 'session',
          turn_task_id: 'turn-1',
          revision: '1',
          state: { state: 'cancelled' },
        },
        user_messages: [],
        assistant_messages: [],
        plan: null,
        next_messages: {
          turn_task_id: 'turn-1',
          before_user_event_id: 'user-1',
          before_model_step_id: null,
        },
      },
    ],
  } as unknown as AgentSessionProjection;
  render(
    <Conversation
      projection={projection}
      viewportRef={{ current: null }}
      onChanged={vi.fn()}
      loading={false}
      error={undefined}
      loadOlder={vi.fn()}
      loadTurnOlder={loadTurnOlder}
    />,
  );
  expect(screen.queryByRole('button', { name: '加载此任务的更早消息' })).toBeNull();
  const observer = observers.find(({ element }) =>
    element.matches('.agent-turn[data-turn-id="turn-1"] .agent-history-sentinel'),
  );
  expect(observer).toBeDefined();
  await act(async () => {
    observer!.callback([{ isIntersecting: true, target: observer!.element }]);
  });
  expect(loadTurnOlder).toHaveBeenCalledWith('turn-1', expect.any(Function));
});

// A message just sent shows at the end of its conversation, also while the conversation loads,
// and gives way to the real message once the projection has it.
test('a message being sent shows until the conversation has it', async () => {
  const viewportRef = { current: document.createElement('div') };
  const props = {
    sessionId: 'session',
    viewportRef,
    onChanged: vi.fn(),
    error: undefined,
    loadOlder: vi.fn(),
    loadTurnOlder: vi.fn(),
  };
  startSending('session', { text: '你好', files: [] });
  const { rerender } = render(<Conversation {...props} projection={undefined} loading />);
  expect(screen.getByText('发送中')).toBeTruthy();
  expect(screen.queryByText('正在加载会话…')).toBeNull();
  act(() => acceptSending('session'));
  const arrived = {
    session_id: 'session',
    runtime_instance_id: 'runtime',
    active: null,
    turns: [
      {
        turn: {
          mode: 'normal',
          state: { state: 'running' },
          session_id: 'session',
          turn_task_id: 'turn',
          revision: '1',
          root_user_event_id: 'event',
        },
        user_messages: [
          {
            event_id: 'event',
            text: '你好',
            total_bytes: 6,
            at: '2026-10-25T00:00:00Z',
            origin: 'user',
          },
        ],
        assistant_messages: [],
      },
    ],
  } as unknown as AgentSessionProjection;
  rerender(<Conversation {...props} projection={arrived} loading={false} />);
  await waitFor(() => expect(screen.queryByText('发送中')).toBeNull());
});

test("a chat's message says which plugin passed it in and who wrote it", () => {
  const projection = {
    session_id: 'session',
    runtime_instance_id: 'runtime',
    active: null,
    turns: [
      {
        turn: {
          mode: 'normal',
          state: { state: 'completed', final_report: '在的' },
          session_id: 'session',
          turn_task_id: 'turn',
          revision: '3',
          root_user_event_id: 'event',
        },
        user_messages: [
          {
            event_id: 'event',
            text: '你好，在吗？',
            total_bytes: 18,
            at: '2026-11-01T08:00:00Z',
            origin: 'user',
            sender: {
              plugin: 'chat-bot',
              from: {
                channel: 'qq-main',
                platform: 'qq',
                chat: 'private',
                user_id: 'friend',
                user_name: '老王',
              },
            },
          },
        ],
        assistant_messages: [],
      },
    ],
  } as unknown as AgentSessionProjection;
  render(
    <Conversation
      projection={projection}
      viewportRef={{ current: null }}
      onChanged={vi.fn()}
      loading={false}
      error={undefined}
      loadOlder={vi.fn()}
      loadTurnOlder={vi.fn()}
    />,
  );
  expect(screen.getByText('来自插件 chat-bot · QQ · 老王')).toBeTruthy();
});

test('pre-paint anchor compensates prepended height and preserves simultaneous upward scroll', async () => {
  const viewport = document.createElement('div');
  viewport.scrollTop = 200;
  let viewportTop = 0;
  let turn1DocTop = 250;
  Object.defineProperty(viewport, 'scrollHeight', { configurable: true, get: () => 2000 });
  Object.defineProperty(viewport, 'clientHeight', { configurable: true, get: () => 600 });
  vi.spyOn(viewport, 'getBoundingClientRect').mockImplementation(() => ({
    top: viewportTop,
    bottom: viewportTop + 600,
    left: 0,
    right: 800,
    width: 800,
    height: 600,
    x: 0,
    y: viewportTop,
    toJSON: () => ({}),
  }));

  const makeProjection = (turns: AgentSessionProjection['turns'], nextCursor: string | null) =>
    ({
      session_id: 'session-anchor',
      runtime_instance_id: 'runtime',
      active: null,
      next_before_turn_task_id: nextCursor,
      turns,
    }) as unknown as AgentSessionProjection;

  const turn1 = {
    turn: {
      session_id: 'session-anchor',
      turn_task_id: 'turn-1',
      revision: '1',
      state: { state: 'cancelled' },
    },
    user_messages: [],
    assistant_messages: [],
    plan: null,
  } as unknown as AgentSessionProjection['turns'][number];

  const turn0 = {
    turn: {
      session_id: 'session-anchor',
      turn_task_id: 'turn-0',
      revision: '1',
      state: { state: 'cancelled' },
    },
    user_messages: [],
    assistant_messages: [],
    plan: null,
  } as unknown as AgentSessionProjection['turns'][number];

  const rerenderRef: { current?: (p: AgentSessionProjection) => void } = {};
  const loadOlder = vi.fn(async (beforeCommit?: () => void) => {
    beforeCommit?.();
    // Simulate user scrolling up 60px while 400px of older history is prepended with overflow-anchor: none.
    viewport.scrollTop = 140;
    turn1DocTop = 650;
    viewportTop = 0;
    rerenderRef.current?.(makeProjection([turn0, turn1], null));
    return true;
  });

  const { rerender } = render(
    <Conversation
      projection={makeProjection([turn1], 'turn-0')}
      viewportRef={{ current: viewport }}
      onChanged={vi.fn()}
      loading={false}
      error={undefined}
      loadOlder={loadOlder}
      loadTurnOlder={vi.fn()}
    />,
  );
  rerenderRef.current = (next) =>
    rerender(
      <Conversation
        projection={next}
        viewportRef={{ current: viewport }}
        onChanged={vi.fn()}
        loading={false}
        error={undefined}
        loadOlder={loadOlder}
        loadTurnOlder={vi.fn()}
      />,
    );

  const turn1El = document.querySelector('.agent-turn[data-turn-id="turn-1"]') as HTMLElement;
  vi.spyOn(turn1El, 'getBoundingClientRect').mockImplementation(() => {
    const top = turn1DocTop - viewport.scrollTop;
    return {
      top,
      bottom: top + 400,
      left: 0,
      right: 800,
      width: 800,
      height: 400,
      x: 0,
      y: top,
      toJSON: () => ({}),
    };
  });

  const observer = observers.find(({ element }) =>
    element.matches('.agent-history-sentinel[data-history-cursor="turn-0"]'),
  );
  expect(observer).toBeDefined();
  act(() => {
    viewport.dispatchEvent(new WheelEvent('wheel', { deltaY: -100 }));
    viewport.scrollTop = 200;
    viewport.dispatchEvent(new Event('scroll'));
  });
  await act(async () => {
    observer!.callback([{ isIntersecting: true, target: observer!.element }]);
  });
  expect(loadOlder).toHaveBeenCalledTimes(1);
  // Prepend delta (400px) added on top of the preserved upward scroll (140px) => 540px.
  expect(viewport.scrollTop).toBe(540);
});

test('preloading while following bottom keeps scroll pinned to scrollHeight', async () => {
  const viewport = document.createElement('div');
  let scrollHeight = 1000;
  viewport.scrollTop = 400;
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

  const makeProjection = (turns: AgentSessionProjection['turns'], nextCursor: string | null) =>
    ({
      session_id: 'session-follow-preload',
      runtime_instance_id: 'runtime',
      active: null,
      next_before_turn_task_id: nextCursor,
      turns,
    }) as unknown as AgentSessionProjection;

  const turn1 = {
    turn: {
      session_id: 'session-follow-preload',
      turn_task_id: 'turn-1',
      revision: '1',
      state: { state: 'cancelled' },
    },
    user_messages: [],
    assistant_messages: [],
    plan: null,
  } as unknown as AgentSessionProjection['turns'][number];

  const turn0 = {
    turn: {
      session_id: 'session-follow-preload',
      turn_task_id: 'turn-0',
      revision: '1',
      state: { state: 'cancelled' },
    },
    user_messages: [],
    assistant_messages: [],
    plan: null,
  } as unknown as AgentSessionProjection['turns'][number];

  const rerenderRef: { current?: (p: AgentSessionProjection) => void } = {};
  const loadOlder = vi.fn(async (beforeCommit?: () => void) => {
    beforeCommit?.();
    scrollHeight = 1500;
    rerenderRef.current?.(makeProjection([turn0, turn1], null));
    return true;
  });

  const { rerender } = render(
    <Conversation
      projection={makeProjection([turn1], 'turn-0')}
      viewportRef={{ current: viewport }}
      onChanged={vi.fn()}
      loading={false}
      error={undefined}
      loadOlder={loadOlder}
      loadTurnOlder={vi.fn()}
    />,
  );
  rerenderRef.current = (next) =>
    rerender(
      <Conversation
        projection={next}
        viewportRef={{ current: viewport }}
        onChanged={vi.fn()}
        loading={false}
        error={undefined}
        loadOlder={loadOlder}
        loadTurnOlder={vi.fn()}
      />,
    );

  const observer = observers.find(({ element }) =>
    element.matches('.agent-history-sentinel[data-history-cursor="turn-0"]'),
  );
  expect(observer).toBeDefined();
  await act(async () => {
    observer!.callback([{ isIntersecting: true, target: observer!.element }]);
  });
  expect(loadOlder).toHaveBeenCalledTimes(1);
  expect(viewport.scrollTop).toBe(1500);
});

test('async height growth above visible anchor adjusts scrollTop while reading history', async () => {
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
  vi.stubGlobal('ResizeObserver', FakeResizeObserver);
  try {
    const viewport = document.createElement('div');
    viewport.scrollTop = 300;
    Object.defineProperty(viewport, 'scrollHeight', { configurable: true, get: () => 2000 });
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

    const projection = {
      session_id: 'session-resize-anchor',
      runtime_instance_id: 'runtime',
      active: null,
      next_before_turn_task_id: null,
      turns: [
        {
          turn: {
            session_id: 'session-resize-anchor',
            turn_task_id: 'turn-1',
            revision: '1',
            state: { state: 'cancelled' },
          },
          user_messages: [],
          assistant_messages: [],
          plan: null,
        },
      ],
    } as unknown as AgentSessionProjection;

    render(
      <Conversation
        projection={projection}
        viewportRef={{ current: viewport }}
        onChanged={vi.fn()}
        loading={false}
        error={undefined}
        loadOlder={vi.fn()}
        loadTurnOlder={vi.fn()}
      />,
    );

    const turn1El = document.querySelector('.agent-turn[data-turn-id="turn-1"]') as HTMLElement;
    let docTop = 350;
    vi.spyOn(turn1El, 'getBoundingClientRect').mockImplementation(() => {
      const top = docTop - viewport.scrollTop;
      return {
        top,
        bottom: top + 400,
        left: 0,
        right: 800,
        width: 800,
        height: 400,
        x: 0,
        y: top,
        toJSON: () => ({}),
      };
    });

    // Leave the bottom so the anchor observer is active.
    act(() => {
      viewport.dispatchEvent(new WheelEvent('wheel', { deltaY: -100 }));
      viewport.scrollTop = 300;
      viewport.dispatchEvent(new Event('scroll'));
    });

    // Async content above turn-1 grows by 120px.
    docTop = 470;
    const convResize = resizeCallbacks.find(({ target }) =>
      target.classList.contains('agent-conversation'),
    );
    expect(convResize).toBeDefined();
    act(() => {
      convResize!.callback();
    });
    expect(viewport.scrollTop).toBe(420);
  } finally {
    vi.unstubAllGlobals();
  }
});

test('collapsed process section does not mount .agent-steps until expanded', () => {
  const projection = {
    session_id: 'session-lazy-steps',
    runtime_instance_id: 'runtime',
    active: null,
    next_before_turn_task_id: null,
    turns: [
      {
        turn: {
          session_id: 'session-lazy-steps',
          turn_task_id: 'turn-lazy',
          revision: '2',
          state: { state: 'cancelled' },
        },
        user_messages: [],
        assistant_messages: [
          {
            model_step_id: 'step-a',
            text: '',
            reasoning: 'first thought',
            text_total_bytes: 0,
            reasoning_total_bytes: 13,
            partial: false,
            tool_call_ids: [],
            at: '2026-10-20T00:00:00Z',
          },
          {
            model_step_id: 'step-b',
            text: '',
            reasoning: 'second thought',
            text_total_bytes: 0,
            reasoning_total_bytes: 14,
            partial: false,
            tool_call_ids: [],
            at: '2026-10-20T00:01:00Z',
          },
        ],
        plan: null,
      },
    ],
  } as unknown as AgentSessionProjection;

  render(
    <Conversation
      projection={projection}
      viewportRef={{ current: null }}
      onChanged={vi.fn()}
      loading={false}
      error={undefined}
      loadOlder={vi.fn()}
      loadTurnOlder={vi.fn()}
    />,
  );
  expect(document.querySelector('.agent-steps')).toBeNull();
  fireEvent.click(screen.getByRole('button', { name: /已停止/u }));
  expect(document.querySelector('.agent-steps')).toBeNull();
  fireEvent.click(screen.getByRole('button', { name: /^思考/ }));
  expect(document.querySelector('.agent-steps')).not.toBeNull();
  expect(document.querySelectorAll('.agent-process-step')).toHaveLength(2);
});

test('folded completed turn defers step-only loadTurnOlder sentinel until expanded', async () => {
  const loadTurnOlder = vi.fn().mockResolvedValue(true);
  const projection = {
    session_id: 'session-folded',
    runtime_instance_id: 'runtime',
    active: null,
    next_before_turn_task_id: null,
    turns: [
      {
        turn: {
          session_id: 'session-folded',
          turn_task_id: 'turn-done',
          revision: '2',
          state: { state: 'completed', final_report: '完成' },
        },
        user_messages: [],
        assistant_messages: [
          {
            model_step_id: 'step-1',
            text: '',
            reasoning: '思考中',
            text_total_bytes: 0,
            reasoning_total_bytes: 9,
            partial: false,
            tool_call_ids: [],
            at: '2026-10-20T00:00:00Z',
          },
        ],
        plan: null,
        next_messages: {
          turn_task_id: 'turn-done',
          before_user_event_id: null,
          before_model_step_id: 'step-1',
        },
      },
    ],
  } as unknown as AgentSessionProjection;
  render(
    <Conversation
      projection={projection}
      viewportRef={{ current: null }}
      onChanged={vi.fn()}
      loading={false}
      error={undefined}
      loadOlder={vi.fn()}
      loadTurnOlder={loadTurnOlder}
    />,
  );
  expect(
    document.querySelector('.agent-turn[data-turn-id="turn-done"] .agent-history-sentinel'),
  ).toBeNull();
  fireEvent.click(screen.getByRole('button', { name: /已完成/ }));
  expect(
    document.querySelector('.agent-turn[data-turn-id="turn-done"] .agent-history-sentinel'),
  ).not.toBeNull();
});

test('task boundaries stay internal and never render archive dividers in the conversation', () => {
  const projection = {
    session_id: 'session',
    runtime_instance_id: 'runtime',
    active: null,
    task_boundaries: [
      {
        boundary_id: 'tb_1',
        action: 'archived',
        title: 'EP20 精修',
        note: null,
        after_turn_task_id: null,
      },
      {
        boundary_id: 'tb_2',
        action: 'reopened',
        title: 'EP19',
        note: null,
        after_turn_task_id: 'turn-1',
      },
    ],
    turns: [
      {
        turn: {
          mode: 'normal',
          state: { state: 'completed', final_report: '已完成交付' },
          session_id: 'session',
          turn_task_id: 'turn-1',
          revision: '1',
        },
        user_messages: [],
        assistant_messages: [],
      },
    ],
  } as unknown as AgentSessionProjection;
  render(
    <Conversation
      projection={projection}
      viewportRef={{ current: null }}
      onChanged={vi.fn()}
      loading={false}
      error={undefined}
      loadOlder={vi.fn()}
      loadTurnOlder={vi.fn()}
    />,
  );
  expect(screen.getByText('已完成交付')).toBeTruthy();
  expect(screen.queryByText(/已归档任务/)).toBeNull();
  expect(screen.queryByText(/以下为新任务段/)).toBeNull();
  expect(screen.queryByText(/已开启新任务段/)).toBeNull();
  expect(screen.queryByText(/已切回任务/)).toBeNull();
});
