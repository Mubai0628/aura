import type {
  AgentInboxProjection,
  AgentSessionProjection,
  SessionModelSelectorProjection,
} from '@aura/contracts/generated';
import { act, cleanup, render, renderHook, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { useRef, useState } from 'react';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { ResizableComposer } from '../ResizableComposer';
import { useFirstMessage } from './first-message';
import {
  createMessageFlight,
  measureComposerOrigin,
  recordPendingAdditionFlight,
  resetMessageFlightsForTests,
  type MessageFlight,
} from './message-flight';
import { addQuote, quotesOf, removeQuotes } from './quote-reply/quote-store';
import { PendingAdditions } from './PendingAdditions';
import { SendingMessage } from './SendingMessage';
import { resetSendingForTests, startSending, useSending } from './sending';
import { useComposerSubmission } from './useComposerSubmission';
import { useMessageFlight } from './useMessageFlight';

function rectOf(left: number, top: number, width: number, height: number): DOMRect {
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

function makeProjection(overrides: Record<string, unknown> = {}): AgentSessionProjection {
  return {
    session_id: 'ses_payload',
    workspace_id: 'ws_1',
    title: 'Payload Test',
    turns: [],
    active: null,
    inbox: {
      session_id: 'ses_payload',
      revision: '1',
      paused: false,
      pause_reason: null,
      messages: [],
    },
    ...overrides,
  } as unknown as AgentSessionProjection;
}

const modelSelector = {
  binding_revision: '1',
  selected_model_profile_id: 'm1',
  models: [],
  endpoints: [],
  providers: [],
} as unknown as SessionModelSelectorProjection;

const origGetBCR = HTMLElement.prototype.getBoundingClientRect;
const origAnimate = HTMLElement.prototype.animate;
const submitMock = vi.fn();
const startMock = vi.fn();

function clearQuotes(sessionId: string) {
  const ids = quotesOf(sessionId).map((block) => block.id);
  if (ids.length) removeQuotes(sessionId, ids);
}

beforeEach(() => {
  resetMessageFlightsForTests();
  resetSendingForTests();
  clearQuotes('ses_quote_opt');
  clearQuotes('ses_mode_opt');
  submitMock.mockReset().mockResolvedValue({ ok: true, value: { messages: [] } });
  startMock.mockReset().mockResolvedValue({ ok: true, value: {} });
  vi.stubGlobal('matchMedia', () => ({ matches: false }));
  Object.defineProperty(window, 'aura', {
    configurable: true,
    value: {
      v1: {
        submitAgentMessage: submitMock,
        startAgent: startMock,
        listCommands: vi.fn().mockResolvedValue({
          ok: true,
          value: {
            commands: [
              {
                name: 'plan',
                title: 'Plan 模式',
                description: 'Plan 模式',
                kind: 'immediate',
                source: 'builtin',
                plugin: null,
                argument_hint: null,
                template: null,
                enabled: true,
                issue: null,
                location: null,
                revision: null,
              },
            ],
          },
        }),
        listSkills: vi.fn().mockResolvedValue({
          ok: true,
          value: {
            revision: 1,
            skills: [
              {
                id: 'sk_1',
                name: 'demo-skill',
                relative: 'demo-skill',
                description: 'demo',
                state: 'ready',
                enabled: true,
                trusted: true,
                pinned: false,
                pinned_left_out: false,
                issue: null,
              },
            ],
            roots: [],
            issue: null,
          },
        }),
        listMcpResources: vi
          .fn()
          .mockResolvedValue({ ok: true, value: { resources: [], problems: [] } }),
        listChromeTabs: vi.fn().mockResolvedValue({ ok: true, value: { tabs: [] } }),
        listPrograms: vi.fn().mockResolvedValue({ ok: true, value: { programs: [] } }),
        readSessionAgentPolicy: vi.fn().mockResolvedValue({
          ok: true,
          value: {
            session_id: 'ses_payload',
            revision: '1',
            allow_proactive_temporary_agents: false,
          },
        }),
        getComposerDraftAttachmentState: vi.fn().mockResolvedValue({ ok: true, value: null }),
        saveComposerDraftAttachmentState: vi.fn().mockResolvedValue({ ok: true, value: {} }),
        listTerminals: vi.fn().mockResolvedValue({ ok: true, value: { terminals: [] } }),
        listBrowserPages: vi.fn().mockResolvedValue({ ok: true, value: { pages: [] } }),
        mutateAgentInbox: vi.fn().mockResolvedValue({ ok: true, value: {} }),
        writeClipboard: vi.fn().mockResolvedValue({ ok: true, value: { completed: true } }),
      },
    },
  });
});

afterEach(() => {
  cleanup();
  resetMessageFlightsForTests();
  resetSendingForTests();
  clearQuotes('ses_quote_opt');
  clearQuotes('ses_mode_opt');
  HTMLElement.prototype.getBoundingClientRect = origGetBCR;
  HTMLElement.prototype.animate = origAnimate;
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

test('measureComposerOrigin follows topmost payload block priority and tags block origins', () => {
  const composer = document.createElement('section');
  const skills = document.createElement('div');
  skills.className = 'composer-skill-chips';
  const refs = document.createElement('div');
  refs.className = 'composer-reference-chips';
  const attachments = document.createElement('div');
  attachments.className = 'composer-attachments';
  const quotes = document.createElement('ul');
  quotes.className = 'composer-quotes';
  const textarea = document.createElement('textarea');
  composer.append(skills, refs, attachments, quotes, textarea);
  document.body.append(composer);

  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (
    this: HTMLElement,
  ) {
    if (this === attachments) return rectOf(100, 420, 300, 48);
    if (this === refs) return rectOf(100, 390, 260, 24);
    if (this === quotes) return rectOf(100, 476, 360, 88);
    if (this === skills) return rectOf(100, 360, 200, 24);
    if (this === textarea) return rectOf(100, 570, 400, 60);
    return rectOf(0, 0, 0, 0);
  });

  try {
    expect(
      measureComposerOrigin(composer, textarea, {
        hasAttachments: true,
        hasQuotes: true,
        hasText: true,
      }),
    ).toEqual({ x: 100, y: 420, fromBlock: true });

    expect(
      measureComposerOrigin(composer, textarea, {
        hasCapturedAttachments: true,
        hasQuotes: true,
        hasText: true,
      }),
    ).toEqual({ x: 100, y: 390, fromBlock: true });

    expect(
      measureComposerOrigin(composer, textarea, {
        hasQuotes: true,
        hasText: false,
      }),
    ).toEqual({ x: 100, y: 476, fromBlock: true });

    expect(
      measureComposerOrigin(composer, textarea, {
        hasQuotes: true,
        hasText: true,
      }),
    ).toEqual({ x: 100, y: 476, fromBlock: true });

    expect(
      measureComposerOrigin(composer, textarea, {
        hasText: true,
      }),
    ).toEqual({ x: 100, y: 570 });

    expect(
      measureComposerOrigin(composer, textarea, {
        hasReferences: true,
        hasText: false,
      }),
    ).toEqual({ x: 100, y: 390, fromBlock: true });
  } finally {
    composer.remove();
  }
});

test('quote-only send hides QuoteBlocks inside onOptimisticClear before startSending and restores on failure', async () => {
  const sessionId = 'ses_quote_opt';
  addQuote(sessionId, '原文第一段', '回复内容');
  const pending = Promise.withResolvers<unknown>();
  submitMock.mockReturnValueOnce(pending.promise);

  let quoteListVisibleWhenSending = false;
  function Harness() {
    const sending = useSending(sessionId);
    if (sending && document.querySelector('.composer-quotes')) {
      quoteListVisibleWhenSending = true;
    }
    return (
      <ResizableComposer
        sessionId={sessionId}
        queuePending={false}
        onChanged={vi.fn()}
        onStop={vi.fn()}
        demoMode={false}
        modelSelector={modelSelector}
        onSelectModel={vi.fn()}
        onOpenModelSettings={vi.fn()}
        onOpenPromptInspector={vi.fn()}
        onOpenSecuritySettings={vi.fn()}
        onSetPermissionMode={vi.fn()}
        permissionMode={undefined}
        promptInspector={undefined}
        onOpenSettings={vi.fn()}
      />
    );
  }

  render(<Harness />);
  expect(document.querySelector('.composer-quotes')).not.toBeNull();

  await act(async () => {
    screen.getByRole('button', { name: '发送消息' }).click();
    await Promise.resolve();
  });

  // QuoteBlocks must already be cleared while the IPC request is in flight.
  expect(document.querySelector('.composer-quotes')).toBeNull();
  expect(quoteListVisibleWhenSending).toBe(false);

  // When submission fails, QuoteBlocks must restore cleanly because quotes stay in the store.
  await act(async () => {
    pending.resolve({ ok: false, error: { code: 'E', message: 'failed' } });
    await Promise.resolve();
  });

  expect(document.querySelector('.composer-quotes')).not.toBeNull();
  expect(quotesOf(sessionId)).toHaveLength(1);
});

test('SendingMessage and turn flight ghost render references and skills including reference-only sends', () => {
  const host = document.createElement('div');
  const viewport = document.createElement('div');
  viewport.className = 'conversation-scroll';
  const dock = document.createElement('div');
  dock.className = 'conversation-dock';
  host.append(viewport, dock);
  document.body.append(host);

  try {
    startSending('ses_refs', {
      text: '',
      files: [],
      references: [{ kind: 'session', label: '上一段对话' }],
      skills: [{ name: 'frontend-ui' }],
      flight: createMessageFlight({ x: 120, y: 500, fromBlock: true }),
    });

    function Harness() {
      const sending = useSending('ses_refs');
      const messagesRef = useRef<HTMLDivElement>(null);
      const flight = useMessageFlight({
        sessionId: 'ses_refs',
        sending,
        projection: makeProjection({ session_id: 'ses_refs' }),
        messagesRef,
        flightHost: host,
        onFollow: vi.fn(),
      });
      return (
        <div ref={messagesRef}>
          {sending ? <SendingMessage sending={sending} hidden={flight.sendingHidden} /> : null}
          {flight.flightLayer}
        </div>
      );
    }

    render(<Harness />, { container: viewport });

    const sendingBubble = screen.getByText('发送中').closest('article')!;
    expect(sendingBubble.querySelector('.message-references-line')?.textContent).toContain(
      '会话「上一段对话」',
    );
    expect(sendingBubble.querySelector('.chosen-skills-line')?.textContent).toContain(
      'frontend-ui',
    );

    const ghost = host.querySelector('.agent-sending-flight')!;
    expect(ghost.querySelector('.message-references-line')?.textContent).toContain(
      '会话「上一段对话」',
    );
    expect(ghost.querySelector('.chosen-skills-line')?.textContent).toContain('frontend-ui');
  } finally {
    host.remove();
  }
});

test('immediate append and queue sends call onOptimisticClear and restore draft on failure', async () => {
  const clearCalls: string[] = [];

  submitMock.mockResolvedValueOnce({ ok: false, error: { code: 'E', message: 'append failed' } });
  const appendHook = renderHook(() =>
    useComposerSubmission('ses_append', 'trn_1', 'm1', false, vi.fn()),
  );
  act(() => appendHook.result.current.setDraft('追加文本'));
  await act(() =>
    appendHook.result.current.send(
      [],
      [],
      [],
      '追加文本',
      { x: 100, y: 500, fromBlock: true },
      undefined,
      () => clearCalls.push('append'),
      true,
    ),
  );
  expect(clearCalls).toEqual(['append']);
  expect(appendHook.result.current.draft).toBe('追加文本');

  submitMock.mockResolvedValueOnce({ ok: false, error: { code: 'E', message: 'queue failed' } });
  const queueHook = renderHook(() =>
    useComposerSubmission('ses_queue', 'trn_1', 'm1', false, vi.fn()),
  );
  act(() => queueHook.result.current.setDraft('排队文本'));
  await act(() =>
    queueHook.result.current.send(
      [],
      [],
      [],
      '排队文本',
      { x: 100, y: 500 },
      undefined,
      () => clearCalls.push('queue'),
      false,
    ),
  );
  expect(clearCalls).toEqual(['append', 'queue']);
  expect(queueHook.result.current.draft).toBe('排队文本');
});

test('PendingAddition and addition flight ghost share MarkdownBlocks, dots, and references', () => {
  const host = document.createElement('div');
  const viewport = document.createElement('div');
  viewport.className = 'conversation-scroll';
  host.append(viewport);
  document.body.append(host);

  try {
    const inbox = {
      session_id: 'ses_add',
      revision: '3',
      paused: false,
      pause_reason: null,
      messages: [
        {
          message_id: 'msg_add_1',
          created_at: '2026-12-30T00:00:00Z',
          destination: { lane: 'addition', turn_task_id: 'trn_1' },
          text: '> 引用原文\n\n追加 **加粗** 正文',
          references: [{ kind: 'session', label: '参考会话' }],
        },
      ],
    } as unknown as AgentInboxProjection;

    recordPendingAdditionFlight('ses_add', { x: 120, y: 520, fromBlock: true });

    function Harness() {
      const messagesRef = useRef<HTMLDivElement>(null);
      const flight = useMessageFlight({
        sessionId: 'ses_add',
        sending: undefined,
        projection: makeProjection({
          session_id: 'ses_add',
          active: { turn: { turn_task_id: 'trn_1' } } as AgentSessionProjection['active'],
          inbox,
        }),
        messagesRef,
        flightHost: host,
        onFollow: vi.fn(),
      });
      return (
        <div ref={messagesRef}>
          <PendingAdditions
            inbox={inbox}
            turnTaskId="trn_1"
            onChanged={vi.fn()}
            hiddenAdditionId={flight.hiddenAdditionId}
          />
          {flight.flightLayer}
        </div>
      );
    }

    render(<Harness />, { container: viewport });

    const landed = viewport.querySelector('.agent-pending-addition')!;
    expect(landed.querySelector('.agent-message-text.markdown-body blockquote')).not.toBeNull();
    expect(landed.querySelector('.agent-message-text.markdown-body')?.textContent).toContain(
      '加粗',
    );
    expect(landed.querySelector('.message-references-line')?.textContent).toContain('参考会话');

    const ghost = host.querySelector('.agent-sending-flight')!;
    expect(ghost.classList.contains('agent-pending-addition')).toBe(true);
    expect(ghost.querySelector('.agent-pending-dots')).not.toBeNull();
    expect(ghost.querySelector('.agent-message-text.markdown-body blockquote')).not.toBeNull();
    expect(ghost.querySelector('.agent-message-text.markdown-body')?.textContent).toContain('加粗');
    expect(ghost.querySelector('.message-references-line')?.textContent).toContain('参考会话');
  } finally {
    host.remove();
  }
});

test('ResizeObserver observes conversation-dock and updates ghostY top and left on dock shrink', () => {
  const host = document.createElement('div');
  const viewport = document.createElement('div');
  viewport.className = 'conversation-scroll';
  const column = document.createElement('div');
  column.className = 'conversation-column';
  const dock = document.createElement('div');
  dock.className = 'conversation-dock';
  viewport.append(column);
  host.append(viewport, dock);
  document.body.append(host);

  const observed: Element[] = [];
  let notifyResize: (() => void) | undefined;
  class FakeResizeObserver {
    constructor(cb: ResizeObserverCallback) {
      notifyResize = () => cb([], this as unknown as ResizeObserver);
    }
    observe(el: Element) {
      observed.push(el);
    }
    unobserve() {}
    disconnect() {}
  }
  vi.stubGlobal('ResizeObserver', FakeResizeObserver);

  let bubbleTop = 320;
  let bubbleLeft = 400;
  let bubbleWidth = 220;
  let dockHeight = 200;
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (
    this: HTMLElement,
  ) {
    if (this === host) return rectOf(0, 0, 800, 700);
    if (this === viewport) return rectOf(0, 0, 800, 700);
    if (this === column) return rectOf(0, 0, 800, 700);
    if (this === dock) return rectOf(0, 700 - dockHeight, 800, dockHeight);
    if (
      this.classList.contains('agent-sending') &&
      !this.classList.contains('agent-sending-flight')
    ) {
      return rectOf(bubbleLeft, bubbleTop, bubbleWidth, 44);
    }
    if (this.classList.contains('agent-message-text')) {
      return rectOf(bubbleLeft + 16, bubbleTop + 6, bubbleWidth - 32, 32);
    }
    return rectOf(0, 0, 0, 0);
  });

  try {
    startSending('ses_dock_ro', {
      text: '跟随 dock 变化',
      files: [],
      flight: createMessageFlight({ x: 120, y: 480, fromBlock: true }),
    });

    function Harness() {
      const sending = useSending('ses_dock_ro');
      const messagesRef = useRef<HTMLDivElement>(null);
      const flight = useMessageFlight({
        sessionId: 'ses_dock_ro',
        sending,
        projection: makeProjection({ session_id: 'ses_dock_ro' }),
        messagesRef,
        flightHost: host,
        onFollow: vi.fn(),
      });
      return (
        <div ref={messagesRef}>
          {sending ? <SendingMessage sending={sending} hidden={flight.sendingHidden} /> : null}
          {flight.flightLayer}
        </div>
      );
    }

    render(<Harness />, { container: column });
    expect(observed).toContain(dock);

    const ghostY = host.querySelector<HTMLElement>('.agent-sending-flight-y')!;
    expect(ghostY.style.top).toBe('320px');
    expect(ghostY.style.left).toBe('400px');

    dockHeight = 110;
    bubbleTop = 410;
    bubbleLeft = 420;
    bubbleWidth = 200;
    act(() => {
      notifyResize?.();
    });

    expect(viewport.style.getPropertyValue('--conversation-dock-clearance')).toBe('110px');
    expect(ghostY.style.top).toBe('410px');
    expect(ghostY.style.left).toBe('420px');
    expect(ghostY.style.width).toBe('200px');
  } finally {
    host.remove();
  }
});

test('useFirstMessage keeps block origin above textarea without clamping down', () => {
  const captured: Keyframe[][] = [];
  HTMLElement.prototype.animate = function (
    this: HTMLElement,
    keyframes: Keyframe[] | PropertyIndexedKeyframes | null,
  ) {
    captured.push((keyframes as Keyframe[]) ?? []);
    return { finished: Promise.resolve({} as Animation), cancel: vi.fn() } as unknown as Animation;
  };
  HTMLElement.prototype.getBoundingClientRect = function (this: HTMLElement) {
    if (this.classList.contains('agent-sending')) return rectOf(200, 120, 400, 120);
    if (this.classList.contains('message-attachments')) return rectOf(216, 126, 368, 60);
    return rectOf(120, 620, 600, 140);
  };

  function Harness({ flight }: { flight: MessageFlight }) {
    const { composer, place } = useFirstMessage(true, flight);
    const [mounted] = useState(true);
    return (
      <div>
        <div ref={composer}>
          <textarea defaultValue="" />
        </div>
        {mounted ? (
          <div ref={place}>
            <article className="agent-sending">
              <div className="message-attachments" />
            </article>
          </div>
        ) : null}
      </div>
    );
  }

  render(
    <Harness
      flight={{
        id: 701,
        from: { x: 140, y: 470, fromBlock: true },
        composerBox: { left: 130, top: 560, width: 580, height: 120 },
      }}
    />,
  );

  expect(captured).toHaveLength(2);
  // words.top = 126, from.y = 470 (NOT clamped to 560 + 3 = 563) => dy = 344
  expect(captured[0]![0]?.transform).toBe('translate3d(0, 344px, 0)');
  // words.left = 216, from.x = 140 => dx = -76
  expect(captured[1]![0]?.transform).toBe('translate3d(-76px, 0, 0)');
});

test('mode chip hides optimistically during send and restores on failure', async () => {
  const user = userEvent.setup();
  const sessionId = 'ses_mode_opt';
  const pending = Promise.withResolvers<unknown>();
  startMock.mockReturnValueOnce(pending.promise);

  render(
    <ResizableComposer
      sessionId={sessionId}
      queuePending={false}
      onChanged={vi.fn()}
      onStop={vi.fn()}
      demoMode={false}
      modelSelector={modelSelector}
      onSelectModel={vi.fn()}
      onOpenModelSettings={vi.fn()}
      onOpenPromptInspector={vi.fn()}
      onOpenSecuritySettings={vi.fn()}
      onSetPermissionMode={vi.fn()}
      permissionMode={undefined}
      promptInspector={undefined}
      onOpenSettings={vi.fn()}
    />,
  );

  const textarea = screen.getByRole('textbox', { name: '输入消息' }) as HTMLTextAreaElement;
  await user.type(textarea, '/plan');
  await user.keyboard('{Enter}');
  expect(document.querySelector('.composer-mode-chip')).not.toBeNull();

  await user.type(textarea, '制定计划');
  await user.click(screen.getByRole('button', { name: '发送消息' }));

  expect(document.querySelector('.composer-mode-chip')).toBeNull();

  await act(async () => {
    pending.resolve({ ok: false, error: { code: 'E', message: 'failed' } });
    await Promise.resolve();
  });
  expect(document.querySelector('.composer-mode-chip')).not.toBeNull();
});

test('skill chip hides optimistically during send and restores on failure', async () => {
  const user = userEvent.setup();
  const sessionId = 'ses_skill_opt';
  const pending = Promise.withResolvers<unknown>();
  submitMock.mockReturnValueOnce(pending.promise);

  render(
    <ResizableComposer
      sessionId={sessionId}
      queuePending={false}
      onChanged={vi.fn()}
      onStop={vi.fn()}
      demoMode={false}
      modelSelector={modelSelector}
      onSelectModel={vi.fn()}
      onOpenModelSettings={vi.fn()}
      onOpenPromptInspector={vi.fn()}
      onOpenSecuritySettings={vi.fn()}
      onSetPermissionMode={vi.fn()}
      permissionMode={undefined}
      promptInspector={undefined}
      onOpenSettings={vi.fn()}
    />,
  );

  await user.click(screen.getByRole('button', { name: '添加' }));
  await user.click(screen.getByRole('menuitem', { name: 'Skill' }));
  await user.click(await screen.findByRole('button', { name: 'demo-skill' }));
  await user.keyboard('{Escape}');
  expect(document.querySelector('.composer-skill-chips')).not.toBeNull();

  const textarea = screen.getByRole('textbox', { name: '输入消息' });
  await user.type(textarea, '用技能处理');
  await user.click(screen.getByRole('button', { name: '发送消息' }));

  expect(document.querySelector('.composer-skill-chips')).toBeNull();

  await act(async () => {
    pending.resolve({ ok: false, error: { code: 'E', message: 'failed' } });
    await Promise.resolve();
  });
  expect(document.querySelector('.composer-skill-chips')).not.toBeNull();
});
